using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using Microsoft.Data.Sqlite;
using SQLitePCL;

internal static class SessionWriteContract
{
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct Text(nint Units, nuint Length);

    internal static unsafe object Identity(string library)
    {
        using var connection = new SqliteConnection("Data Source=:memory:");
        connection.Open();
        var bridge = NativeLibrary.Load(library);
        try
        {
            var open = (delegate* unmanaged[Cdecl]<byte*, byte*, Text, nint>)
                NativeLibrary.GetExport(bridge, "cr_open_windows_session_writer");
            var close = (delegate* unmanaged[Cdecl]<nint, void>)
                NativeLibrary.GetExport(bridge, "cr_close_windows_session_writer");
            var version = raw.sqlite3_libversion();
            var source = raw.sqlite3_sourceid();
            const string provider = "codex";
            fixed (byte* first = version, second = source)
            fixed (char* name = provider)
            {
                var text = new Text((nint)name, (nuint)provider.Length);
                nint verified = open(first, second, text);
                nint shiftedVersion = open(first + 1, second, text);
                nint shiftedSource = open(first, second + 1, text);
                nint missingSource = open(first, null, text);
                close(verified);
                close(shiftedVersion);
                close(shiftedSource);
                close(missingSource);
                if (verified == 0 || shiftedVersion != 0 || shiftedSource != 0 || missingSource != 0)
                    throw new InvalidOperationException("Active SQLite module identity check failed.");
                return new { verified = true, sqlite = Marshal.PtrToStringUTF8((nint)first),
                    providerLibrary = raw.GetNativeLibraryName(), mismatchesRejected = 3 };
            }
        }
        finally { NativeLibrary.Free(bridge); }
    }

    internal static object Run(string[] args)
    {
        var history = new UsageRepository(args[0]);
        string provider = args[2], mode = args[3];
        var time = DateTimeOffset.UnixEpoch;
        if (args[1] == "session-cost")
        {
            int count = int.Parse(mode), images = int.Parse(args[4]);
            string Key(string value) => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(value)));
            var sessions = Enumerable.Range(0, count).Select(i => new SessionDetails(Key($"link-{i}"),
                i % 3 == 0 ? null : Key($"link-{i / 3}"), Enumerable.Range(0, images).Select(j =>
                    new AttachmentObservation(Key($"image-{i}-{j}"), time.AddTicks(i + j), j + 1)).ToArray())
                { StartedAt = time.AddHours(i), ProjectName = "프로젝트", ProjectObservedAt = time.AddMinutes(i) }).ToArray();
            var samples = new List<object>();
            for (int sample = 0; sample < 6; sample++)
            {
                var start = Stopwatch.GetTimestamp();
                long before = GC.GetAllocatedBytesForCurrentThread();
                var result = history.Merge(provider, [], sessions);
                long bytes = GC.GetAllocatedBytesForCurrentThread() - before;
                double elapsedUs = Stopwatch.GetElapsedTime(start).TotalMicroseconds;
                if (sample > 0) samples.Add(new { elapsedUs, bytes });
                if (result.Count != 0) throw new InvalidDataException("Unexpected usage events.");
            }
            return samples;
        }

        var visited = new List<string>();
        string[] ids = ["id", "", "한글", "same\0tail", "é", "e\u0301", "😀", "A\ud800Z"];
        IEnumerable<SessionDetails> Rows()
        {
            try
            {
                for (int i = 0; i < ids.Length; i++)
                {
                    visited.Add(ids[i]);
                    if (mode == "enumerator" && i == 4) throw new FormatException("fixture exhausted");
                    var instant = i % 2 == 0 ? time.AddTicks(i - 3) : DateTimeOffset.MaxValue.AddTicks(-i);
                    string image = mode == "null-image" && i == 3 ? null! : ids[i];
                    var row = new SessionDetails(ids[i], i % 3 == 0 ? null : ids[0],
                        [new(image, instant, i + 1), new("skip", time, 0)])
                        { StartedAt = i == 0 ? null : instant, ProjectName = i == 1 ? "" : ids[i], ProjectObservedAt = instant };
                    yield return row;
                    if (i % 2 == 0) yield return row with { ParentId = "updated" };
                }
            }
            finally { visited.Add("disposed"); }
        }
        try
        {
            var input = new UsageEvent("fixture-event", time.AddSeconds(4), new TokenUsage(11, 2, 3),
                "model", "project", "id", provider, "known") { Repaired = true, ImportParentSessionId = "root" };
            var events = mode == "rebuild" ? history.Rebuild(provider, [input], Rows()) : history.Merge(provider, [input], Rows());
            return new { events = events.Count, repairs = history.LastWriteRepairedEvents, visited };
        }
        catch (Exception error) when (error is SqliteException or FormatException or InvalidOperationException or InvalidDataException)
        {
            var sqlite = error as SqliteException;
            return new { error = error.GetType().Name, error.Message, code = sqlite?.SqliteErrorCode,
                extended = sqlite?.SqliteExtendedErrorCode, repairs = history.LastWriteRepairedEvents, visited };
        }
    }
}
