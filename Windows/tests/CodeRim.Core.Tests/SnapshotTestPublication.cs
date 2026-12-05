using CodeRim.Core.Services;

namespace CodeRim.Core.Tests;

internal static class SnapshotTestPublication
{
    internal static void Write(CompanionSnapshot snapshot, string path)
    {
        try { CompanionFile.Write(snapshot, path); }
        catch (Exception error) when (error.Data[CompanionFile.PublicationState] is string state)
        {
            TestContext.Current.TestOutputHelper?.WriteLine($"Snapshot publication HRESULT {error.HResult:X8}, {state}, cleanup HRESULT {error.Data["CodeRim.Snapshot.CleanupHResult"] ?? "none"}");
            throw;
        }
    }
}
