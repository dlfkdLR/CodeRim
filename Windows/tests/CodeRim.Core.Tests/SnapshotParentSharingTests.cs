using System.Runtime.InteropServices;
using CodeRim.Core.Services;
using Microsoft.Win32.SafeHandles;

namespace CodeRim.Core.Tests;

public sealed class SnapshotParentSharingTests
{
    public static bool IsWindows => OperatingSystem.IsWindows();

    [Fact(Skip = "Requires Windows directory sharing semantics", SkipUnless = nameof(IsWindows))]
    public void FirstWriteSurvivesAParentLeaseThatBlocksPathMoves()
    {
        var directory = Directory.CreateTempSubdirectory("coderim-snapshot-parent-");
        try
        {
            var path = Path.Combine(directory.FullName, "기록-😀.json");
            var temporary = Path.Combine(directory.FullName, "control.tmp");
            var snapshot = new CompanionSnapshot(1, DateTimeOffset.UtcNow, []);
            // Pin only the private fixture directory, leaving the system temp folder alone.
            using var parent = CreateFileW(directory.FullName, 0x81, FileShare.Read, 0, 3, 0x02200000, 0);
            Assert.False(parent.IsInvalid);
            using (var lease = CompanionFile.Stage(temporary, "control"u8.ToArray()))
            {
                Assert.NotNull(lease);
                Assert.False(lease.IsInvalid);
                var error = Assert.Throws<IOException>(() => File.Move(temporary, path, overwrite: true));
                Assert.Equal(32, error.HResult & 0xffff);
                Assert.False(File.Exists(path));

                CompanionFile.Write(snapshot, path);
                Assert.Equal(snapshot.GeneratedAt, CompanionFile.Read(path).GeneratedAt);
                // A second, already staged file must not displace the first writer.
                Assert.ThrowsAny<IOException>(() =>
                {
                    if (!OperatingSystem.IsWindows()) throw new PlatformNotSupportedException();
                    WindowsFileRename.InSameDirectory(lease, Path.GetFileName(path));
                });
                Assert.Equal(snapshot.GeneratedAt, CompanionFile.Read(path).GeneratedAt);
            }
            // A normal reader does not share DELETE. Close the staging lease first.
            Assert.Equal("control", File.ReadAllText(temporary));
            File.Delete(temporary);
            Assert.Empty(Directory.EnumerateFiles(directory.FullName, "*.tmp"));
        }
        finally { directory.Delete(recursive: true); }
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
    private static extern SafeFileHandle CreateFileW(string path, uint access, FileShare share,
        nint security, uint disposition, uint flags, nint template);
}
