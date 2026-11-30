using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Security.Principal;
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
        var directoryAcl = directory.GetAccessControl(AccessControlSections.Access);
        var fileAcl = stage.GetAccessControl(AccessControlSections.Access);
        var expectedDirectory = directoryAcl.GetSecurityDescriptorSddlForm(AccessControlSections.Access);
        var expectedFile = fileAcl.GetSecurityDescriptorSddlForm(AccessControlSections.Access);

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
            directory.SetAccessControl(directoryAcl);
            foreach (var file in new[] { stage, target })
                if (File.Exists(file.FullName)) file.SetAccessControl(fileAcl);
        }

        bool aclRestored = directory.GetAccessControl(AccessControlSections.Access)
            .GetSecurityDescriptorSddlForm(AccessControlSections.Access) == expectedDirectory &&
            new[] { stage, target }.Where(file => File.Exists(file.FullName)).All(file =>
                file.GetAccessControl(AccessControlSections.Access).GetSecurityDescriptorSddlForm(AccessControlSections.Access) == expectedFile);
        if (!aclRestored) failures.Add("Disposable fixture failed to restore its original DACL");
        if (moveError != 0) CompanionFile.Publish(stage.FullName, target.FullName);
        bool recovered = File.ReadAllBytes(target.FullName).SequenceEqual(complete);
        if (!recovered) failures.Add("Complete staged bytes could not be published after restoring the fixture DACL");
        return new { allowParentDelete, targetExists, originalOpen, reservedOpen, leaseGranted, moveError, waits, intact, aclRestored, recovered };
    }

    private static int OpenError(string path, uint access)
    {
        using var handle = Native.Hold(path, access, (int)FileShare.Delete);
        return handle.IsInvalid ? System.Runtime.InteropServices.Marshal.GetLastPInvokeError() : 0;
    }
}
