using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Security.Cryptography;
using CodeRim.Core.Services;

[SupportedOSPlatform("windows")]
internal static class AccessComparison
{
    internal static object Run(DirectoryInfo root, bool allowParentDelete, bool targetExists, List<string> failures)
    {
        var directory = root.CreateSubdirectory(Guid.NewGuid().ToString("N"));
        var stage = new FileInfo(Path.Combine(directory.FullName, "stage.tmp"));
        var target = new FileInfo(Path.Combine(directory.FullName, "snapshot.json"));
        byte[] previous = "previous snapshot"u8.ToArray(), complete = "complete next snapshot"u8.ToArray();
        File.WriteAllText(stage.FullName, "unpublished");
        if (targetExists) File.WriteAllBytes(target.FullName, previous);
        using var identity = WindowsIdentity.GetCurrent();
        var user = identity.User ?? throw new InvalidOperationException("This local fixture requires a Windows user SID.");
        // Windows can convert a newly inherited DACL to its current inheritance
        // model on the first SetAccessControl. Observe this transition separately,
        // before comparing the exact descriptor across a change/restore cycle.
        var createdDirectory = Read(directory);
        var createdFile = Read(stage);
        var createdTarget = targetExists ? Read(target) : null;
        Restore(directory, createdDirectory);
        Restore(stage, createdFile);
        if (createdTarget is not null) Restore(target, createdTarget);
        var expectedDirectory = Read(directory);
        var expectedFile = Read(stage);
        var expectedTarget = targetExists ? Read(target) : expectedFile;

        int originalOpen, reservedOpen, moveError, waits = 0;
        bool leaseGranted, intact;
        try
        {
            var changedDirectory = directory.GetAccessControl(AccessControlSections.Access);
            changedDirectory.AddAccessRule(new FileSystemAccessRule(user, FileSystemRights.DeleteSubdirectoriesAndFiles,
                allowParentDelete ? AccessControlType.Allow : AccessControlType.Deny));
            directory.SetAccessControl(changedDirectory);
            var changedFile = stage.GetAccessControl(AccessControlSections.Access);
            changedFile.AddAccessRule(new FileSystemAccessRule(user, FileSystemRights.Delete, AccessControlType.Deny));
            stage.SetAccessControl(changedFile);

            // OPEN_EXISTING tests both desired masks on the very same established DACL.
            originalOpen = OpenError(stage.FullName, 0x40000000);
            reservedOpen = OpenError(stage.FullName, 0x40010000);
            using (var lease = CompanionFile.Stage(stage.FullName, complete))
            {
                leaseGranted = lease is { IsInvalid: false };
                try { CompanionFile.Publish(stage.FullName, target.FullName, _ => waits++); moveError = 0; }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException) { moveError = error.HResult & 0xffff; }
            }
            intact = moveError == 0
                ? File.ReadAllBytes(target.FullName).SequenceEqual(complete) && !File.Exists(stage.FullName)
                : File.ReadAllBytes(stage.FullName).SequenceEqual(complete) &&
                  (targetExists ? File.ReadAllBytes(target.FullName).SequenceEqual(previous) : !File.Exists(target.FullName));
            if (originalOpen != 0 || !intact ||
                (!allowParentDelete && (reservedOpen != 5 || leaseGranted || moveError != 5 || waits != 7)) ||
                (allowParentDelete && (moveError != 0 || waits != 0)))
                failures.Add($"Unexpected ACL result for parentDelete={allowParentDelete}, targetExists={targetExists}");
        }
        finally
        {
            // Renamed files retain their own security descriptor. Restore every fixture
            // name still present before the outer temporary directory is removed.
            // A descriptor read by GetAccessControl is initially clean. Mark the
            // DACL as modified so that SetAccessControl persists the saved rules.
            Restore(directory, expectedDirectory);
            if (File.Exists(stage.FullName)) Restore(stage, expectedFile);
            if (File.Exists(target.FullName)) Restore(target, expectedTarget);
        }

        var restoredDirectory = Read(directory);
        var restoredFile = File.Exists(stage.FullName) ? Read(stage) : null;
        var restoredTarget = File.Exists(target.FullName) ? Read(target) : null;
        var aclStates = new {
            directory = new { created = Describe(createdDirectory), baseline = Describe(expectedDirectory), restored = Describe(restoredDirectory) },
            stage = new { created = Describe(createdFile), baseline = Describe(expectedFile), restored = Describe(restoredFile) },
            target = new { created = Describe(createdTarget), baseline = Describe(expectedTarget), restored = Describe(restoredTarget) }
        };
        bool aclRestored = restoredDirectory == expectedDirectory
            && (restoredFile is null || restoredFile == expectedFile)
            && (restoredTarget is null || restoredTarget == expectedTarget);
        if (!aclRestored) failures.Add("Disposable fixture failed to restore its original DACL");
        int recoveryError = 0;
        if (moveError != 0)
        {
            try { CompanionFile.Publish(stage.FullName, target.FullName); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            { recoveryError = error.HResult & 0xffff; }
        }
        bool recovered = recoveryError == 0 && File.Exists(target.FullName) && File.ReadAllBytes(target.FullName).SequenceEqual(complete);
        if (!recovered) failures.Add("Complete staged bytes could not be published after restoring the fixture DACL");
        return new { allowParentDelete, targetExists, originalOpen, reservedOpen, leaseGranted, moveError, waits, intact, aclRestored, aclStates, recoveryError, recovered };
    }

    private static string Read(FileSystemInfo file) => (file is DirectoryInfo directory
        ? (FileSystemSecurity)directory.GetAccessControl(AccessControlSections.Access)
        : ((FileInfo)file).GetAccessControl(AccessControlSections.Access)).GetSecurityDescriptorSddlForm(AccessControlSections.Access);

    private static void Restore(FileSystemInfo file, string original)
    {
        if (file is DirectoryInfo directory)
        {
            var descriptor = new DirectorySecurity();
            descriptor.SetSecurityDescriptorSddlForm(original, AccessControlSections.Access);
            directory.SetAccessControl(descriptor);
        }
        else
        {
            var descriptor = new FileSecurity();
            descriptor.SetSecurityDescriptorSddlForm(original, AccessControlSections.Access);
            ((FileInfo)file).SetAccessControl(descriptor);
        }
    }

    private static object? Describe(string? sddl)
    {
        if (sddl is null) return null;
        var descriptor = new RawSecurityDescriptor(sddl);
        var rules = descriptor.DiscretionaryAcl ?? throw new InvalidDataException("The synthetic fixture requires a DACL.");
        var data = new byte[rules.BinaryLength];
        rules.GetBinaryForm(data, 0);
        return new { control = descriptor.ControlFlags.ToString(), count = rules.Count, orderedRulesSha256 = Convert.ToHexString(SHA256.HashData(data)) };
    }

    private static int OpenError(string path, uint access)
    {
        using var handle = Native.Hold(path, access, (int)FileShare.Delete);
        return handle.IsInvalid ? System.Runtime.InteropServices.Marshal.GetLastPInvokeError() : 0;
    }
}
