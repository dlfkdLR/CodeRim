// Diagnostic comparison only. The normal application's publication algorithm stays in CompanionFile.
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json;
using CodeRim.Core.Services;
using Microsoft.Win32.SafeHandles;

if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException("The sharing matrix needs Windows.");

var destination = Path.GetFullPath(args[0]);
var root = Directory.CreateTempSubdirectory("coderim-publication-comparison-");
var rows = new List<object>();
var stagingWindows = new List<object>();
var accessWindows = new List<object>();
var failures = new List<string>();
try
{
    // A helper with DELETE access and write sharing can coexist with a write-only
    // staging handle while denying the later attempt to reopen for DELETE. Try the
    // same external request after creating the file in both orders.
    foreach (var reserveDelete in new[] { false, true })
    foreach (var share in new[] { 2, 3, 6, 7 })
    foreach (var targetExists in new[] { false, true })
    {
        var basePath = Directory.CreateDirectory(Path.Combine(root.FullName, Guid.NewGuid().ToString("N"))).FullName;
        var stage = Path.Combine(basePath, "stage.tmp");
        var path = Path.Combine(basePath, "snapshot.json");
        byte[] original = "old"u8.ToArray(), complete = "whole snapshot"u8.ToArray();
        if (targetExists) File.WriteAllBytes(path, original);
        using var writer = reserveDelete ? CompanionFile.OpenStagingWriter(stage) :
            new FileStream(stage, FileMode.CreateNew, FileAccess.Write, FileShare.Delete);
        writer.Write(complete);
        writer.Flush();
        using var competing = Native.Hold(stage, 0x10000, share);
        int holdError = competing.IsInvalid ? Marshal.GetLastPInvokeError() : 0;
        using var lease = Native.ReopenDelete(writer.SafeFileHandle);
        int leaseError = lease.IsInvalid ? Marshal.GetLastPInvokeError() : 0;
        writer.Dispose();
        int moveError, waits = 0;
        try { CompanionFile.Publish(stage, path, _ => waits++); moveError = 0; }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { moveError = ex.HResult & 0xffff; }
        competing.Dispose();
        lease.Dispose();
        bool intact = moveError == 0 ? File.ReadAllBytes(path).SequenceEqual(complete) :
            File.ReadAllBytes(stage).SequenceEqual(complete) && (targetExists ? File.ReadAllBytes(path).SequenceEqual(original) : !File.Exists(path));
        if (moveError != 0) CompanionFile.Publish(stage, path);
        if (!intact || !File.ReadAllBytes(path).SequenceEqual(complete)) failures.Add("Staging order lost complete contents");
        bool refuseDelete = (share & (int)FileShare.Delete) == 0;
        int expectedMove = refuseDelete && !reserveDelete ? 32 : 0;
        int expectedHold = refuseDelete && reserveDelete ? 32 : 0;
        if (holdError != expectedHold || leaseError != expectedMove || moveError != expectedMove || waits != (expectedMove == 0 ? 0 : 7))
            failures.Add($"Unexpected staging result for reserveDelete={reserveDelete}, share={share}, targetExists={targetExists}");
        stagingWindows.Add(new { reserveDelete, share, targetExists, holdError, leaseError, moveError, waits, intact });
    }
    foreach (var targetExists in new[] { false, true })
    foreach (var location in targetExists ? new[] { "source", "destination" } : new[] { "source" })
    foreach (var desired in new uint[] { 0, 0x80, 0x80000000, 0x40000000, 0x10000 })
    foreach (var sharing in Enumerable.Range(0, 8))
    {
        // An open handle on an existing target can survive its deletion. Restrict the
        // same-target test to handles that keep that name in place for both operations.
        if (location == "destination" && (sharing & 4) != 0) continue;
        var directory = Directory.CreateDirectory(Path.Combine(root.FullName, Guid.NewGuid().ToString("N")));
        var path = Path.Combine(directory.FullName, "new Ω.json");
        var stage = Path.Combine(directory.FullName, "staged.tmp");
        byte[] old = "previous"u8.ToArray(), next = "published"u8.ToArray();
        if (targetExists) File.WriteAllBytes(path, old);
        int move, native, attempts = 0, restore = 0;
        bool sameObject, leaseValid;
        int lockError;
        long moveUs;
        using (var lease = CompanionFile.Stage(stage, next))
        {
            leaseValid = lease is { IsInvalid:false };
            if (!leaseValid) { failures.Add("Production Stage did not acquire its DELETE lease"); continue; }
            using var held = Native.Hold(location == "source" ? stage : path, desired, sharing);
            lockError = held.IsInvalid ? Marshal.GetLastPInvokeError() : 0;
            if (held.IsInvalid)
            {
                rows.Add(new { targetExists, location, desired, sharing, leaseValid, lockError });
                continue;
            }
            var start = Stopwatch.GetTimestamp();
            try { CompanionFile.Publish(stage, path, _ => attempts++); move = 0; }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { move = ex.HResult & 0xffff; }
            moveUs = (long)Stopwatch.GetElapsedTime(start).TotalMicroseconds;
            sameObject = true;
            if (move == 0)
            {
                // Put the identical staging file back under its initial name while the
                // same external handle is still open. Recreate initial destination bytes.
                restore = Native.Rename(lease!, stage);
                if (restore == 0 && targetExists) File.WriteAllBytes(path, old);
                sameObject = restore == 0 && location == "source";
            }
            native = sameObject ? Native.Rename(lease!, path) : -1;
        }
        bool intact = native == 0 ? File.ReadAllBytes(path).SequenceEqual(next) :
            !sameObject || (File.ReadAllBytes(stage).SequenceEqual(next)
            && (targetExists ? File.ReadAllBytes(path).SequenceEqual(old) : !File.Exists(path)));
        if (!intact) failures.Add("Observed mixed bytes or lost staging contents");
        rows.Add(new {targetExists, location, desired, sharing, leaseValid, lockError, sameObject, move, attempts, moveUs, restore, native, intact});
    }
    foreach (var allowParentDelete in new[] { false, true })
    foreach (var targetExists in new[] { false, true })
    {
        try { accessWindows.Add(AccessComparison.Run(root, allowParentDelete, targetExists, failures)); }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or System.Security.SecurityException)
        {
            accessWindows.Add(new { allowParentDelete, targetExists, error = error.ToString() });
            failures.Add($"ACL fixture failed for parentDelete={allowParentDelete}, targetExists={targetExists}");
        }
    }
}
finally
{
    File.WriteAllText(destination, JsonSerializer.Serialize(new { arch = RuntimeInformation.ProcessArchitecture.ToString(),
        os = Environment.OSVersion.VersionString, rows, stagingWindows, accessWindows, failures }, new JsonSerializerOptions { WriteIndented = true }));
    root.Delete(recursive:true);
}
if (failures.Count != 0) throw new InvalidDataException(string.Join(", ", failures));

internal static class Native
{
    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("kernel32.dll", EntryPoint="CreateFileW", CharSet=CharSet.Unicode, ExactSpelling=true, SetLastError=true)]
    private static extern SafeFileHandle CreateFile(string file, uint access, uint share, nint security, uint creation, uint flags, nint template);
    internal static SafeFileHandle Hold(string path, uint access, int sharing) =>
        CreateFile(path, access, (uint)sharing, 0, 3, 0x80, 0);


    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("kernel32.dll", ExactSpelling=true, SetLastError=true)]
    private static extern SafeFileHandle ReOpenFile(SafeFileHandle writer, uint access, uint share, uint flags);
    internal static SafeFileHandle ReopenDelete(SafeFileHandle writer) => ReOpenFile(writer, 0x10000, 7, 0);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("kernel32.dll", ExactSpelling=true, SetLastError=true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetFileInformationByHandle(SafeFileHandle handle, int informationClass, byte[] information, uint length);

    [StructLayout(LayoutKind.Sequential)]
    private struct RenameInfo { public uint Replace; public nint Root; public uint NameLength; public ushort Name; }

    internal static int Rename(SafeFileHandle lease, string path)
    {
        var name = Encoding.Unicode.GetBytes(path);
        int lengthField = (int)Marshal.OffsetOf<RenameInfo>(nameof(RenameInfo.NameLength));
        int nameField = (int)Marshal.OffsetOf<RenameInfo>(nameof(RenameInfo.Name));
        var information = new byte[Math.Max(Marshal.SizeOf<RenameInfo>(), nameField + name.Length + 2)];
        information[0] = 1;
        System.Buffers.Binary.BinaryPrimitives.WriteUInt32LittleEndian(information.AsSpan(lengthField), (uint)name.Length);
        name.CopyTo(information, nameField);
        return SetFileInformationByHandle(lease, 3, information, (uint)information.Length) ? 0 : Marshal.GetLastPInvokeError();
    }
}
