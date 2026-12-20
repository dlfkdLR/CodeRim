using System.Buffers.Binary;
using System.Runtime.InteropServices;
using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using CodeRim.Core.Domain;
using Microsoft.Win32.SafeHandles;

namespace CodeRim.Core.Services;

public sealed record CompanionSnapshot(int SchemaVersion, DateTimeOffset GeneratedAt, IReadOnlyList<CompanionProvider> Providers);
public sealed record CompanionProvider(string Id, string Name, bool Enabled, LocalUsage? LocalUsage, ProviderReading Limits, string? AccountScope = null,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] ProviderReading? CachedLimits = null)
{
    // Older snapshots stored raw quotas in Limits. Only the desktop restart path
    // reads this cache; public CLI output continues to use the display Limits.
    [JsonIgnore] public ProviderReading RestartLimits => CachedLimits ?? Limits;
}
public sealed record LocalUsage(string Scope, string State, DateTimeOffset? UpdatedAt, DateTimeOffset PeriodsAsOf,
    string TimeZoneIdentifier, Dictionary<string, TokenUsage> Totals)
{
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingDefault)] public bool Stale { get; init; }

    // Snapshot-only evidence. Older v1 files omit it and keep their original state.
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] public bool? HistoryComplete { get; init; }

    public LocalUsage ForPeriod(string period)
    {
        if (HistoryComplete is null) return this;
        var partial = period == "all-time" && HistoryComplete == false && Totals.ContainsKey(period)
            && State is "ready" or "partial" or "stale";
        return this with
        {
            State = partial ? "partial" : State,
            Stale = Stale || (partial && State == "stale"),
            HistoryComplete = null
        };
    }

    public LocalUsage Evaluated(DateTimeOffset now) => State is "ready" or "partial" or "stale"
        && (Stale || now - PeriodsAsOf > TimeSpan.FromMinutes(5) || PeriodsAsOf > now.AddMinutes(1)
            || PeriodsAsOf.LocalDateTime.Date != now.LocalDateTime.Date || TimeZoneIdentifier != TimeZoneInfo.Local.Id)
        ? this with { State = State == "partial" ? "partial" : "stale", Stale = true } : this;
}
public static class CompanionFile
{
    private const int MaximumBytes = 8 * 1024 * 1024;
    internal const string PublicationState = "CodeRim.Snapshot.PublicationState";
    public static JsonSerializerOptions JsonOptions { get; } = new() { PropertyNamingPolicy = JsonNamingPolicy.CamelCase,
        WriteIndented = true, Converters = { new JsonStringEnumConverter(JsonNamingPolicy.CamelCase) } };

    public static JsonSerializerOptions ExportJsonOptions => RoundTripDoubleConverter.Export;
    private static JsonSerializerOptions SnapshotWriteOptions => RoundTripDoubleConverter.Disk;

    private sealed class RoundTripDoubleConverter(bool compact) : JsonConverter<double>
    {
        private static readonly bool RepairAt25 = LosesPrecision(Math.ScaleB(1, -25));
        private static readonly bool RepairAt958 = LosesPrecision(Math.ScaleB(1, -958));
        internal static readonly JsonSerializerOptions Export = Options(compact: false);
        internal static readonly JsonSerializerOptions Disk = Options(compact: true);
        internal static readonly JsonSerializerOptions CompactDisk = new(Disk) { WriteIndented = false };

        private static bool LosesPrecision(double magnitude) =>
            JsonSerializer.Deserialize<double>(JsonSerializer.SerializeToUtf8Bytes(magnitude)) != magnitude;

        // The published Windows 2.1.41 runtime writes both boundaries exactly.
        // Older source-build runtimes need a converter for any boundary they round away.
        private static JsonSerializerOptions Options(bool compact) =>
            RepairAt25 || RepairAt958
                ? new(JsonOptions) { Converters = { new RoundTripDoubleConverter(compact) } }
                : JsonOptions;

        public override double Read(ref Utf8JsonReader reader, Type typeToConvert, JsonSerializerOptions options)
            => reader.GetDouble();

        public override void Write(Utf8JsonWriter writer, double value, JsonSerializerOptions options)
        {
            var magnitude = BitConverter.DoubleToUInt64Bits(Math.Abs(value));
            var text = magnitude switch
            {
                0x3e60_0000_0000_0000 when RepairAt25 => compact ? "29802322387695312E-24" : "2.9802322387695312E-08",
                0x0410_0000_0000_0000 when RepairAt958 => compact ? "41045368012983762E-305" : "4.1045368012983762E-289",
                _ => null
            };
            // Integral coefficients keep snapshot bytes the same length as the
            // older runtime spelling, including at the 8 MiB atomic-write limit.
            if (text is null)
                writer.WriteNumberValue(value);
            else
                writer.WriteRawValue(value < 0 ? "-" + text : text);
        }
    }

    public static string DataDirectory => Environment.GetEnvironmentVariable("CODERIM_DATA_DIR")
        ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "CodeRim");
    public static string SnapshotPath => Path.Combine(DataDirectory, "snapshot.json");
    public static CompanionSnapshot Read(string? path = null) => ReadCore(path, forCli: false);
    public static CompanionSnapshot ReadForCli(string? path = null) => ReadCore(path, forCli: true);

    private static CompanionSnapshot ReadCore(string? path, bool forCli)
    {
        path ??= SnapshotPath;
        // Delete sharing lets an atomic replacement publish while this reader
        // finishes the previous immutable snapshot. Size checks bind to this handle.
        using var input = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
        return ReadCore(input, forCli, input.Length);
    }

    public static CompanionSnapshot ReadCliSnapshotStream(Stream input) => ReadCore(input, forCli: true, length: 0);

    private static CompanionSnapshot ReadCore(Stream input, bool forCli, long length)
    {
        if (length > MaximumBytes) throw new InvalidDataException("Snapshot is too large.");
#if CODERIM_RUST_ACCOUNTING
        var capacity = forCli ? checked((int)length) : 0;
        using var bytes = new MemoryStream(capacity);
        var buffer = new byte[forCli ? Math.Clamp(capacity, 4096, 65536) : 65536];
#else
        using var bytes = new MemoryStream();
        var buffer = new byte[65536];
#endif
        int read;
        while ((read = input.Read(buffer, 0, buffer.Length)) != 0)
        {
            if (bytes.Length + read > MaximumBytes) throw new InvalidDataException("Snapshot is too large.");
            bytes.Write(buffer, 0, read);
        }
        CompanionSnapshot? result = null;
#if CODERIM_RUST_ACCOUNTING
        if (forCli)
        {
            Span<byte> bufferContents = bytes.GetBuffer().AsSpan(0, checked((int)bytes.Length));
            ReadOnlySpan<byte> payload = bufferContents;
            if (payload is [0xfe, 0xff, ..] && payload.Length % 2 == 0)
            {
                // This buffer belongs to this read. Swap complete UTF-16 code units in
                // place so the normal JSON reader can consume a native-order character span.
                Span<ushort> units = MemoryMarshal.Cast<byte, ushort>(bufferContents[2..]);
                if (BitConverter.IsLittleEndian)
                    BinaryPrimitives.ReverseEndianness(units, units);
                ReadOnlySpan<char> chars = MemoryMarshal.Cast<ushort, char>(units);
                // System.Text.Json rejects lone UTF-16 surrogates. StreamReader instead
                // replaces them, so keep the framework's decoder for these uncommon inputs.
                if (chars.IndexOfAnyInRange('\ud800', '\udfff') >= 0)
                    chars = (BitConverter.IsLittleEndian ? Encoding.Unicode : Encoding.BigEndianUnicode).GetString(payload[2..]);
                result = JsonSerializer.Deserialize<CompanionSnapshot>(chars, JsonOptions)
                    ?? throw new InvalidDataException("Snapshot is empty.");
            }
            // Other BOMs and unusual documents retain the original StreamReader path.
            else if (payload.TrimStart(" \t\r\n"u8).StartsWith("{"u8))
                result = RustCompanionSnapshot.TryRead(payload);
        }
#endif
        if (result is null)
        {
            bytes.Position = 0;
            // Preserve ReadAllText's UTF BOM detection and the typed Windows error contract.
            using var text = new StreamReader(bytes, System.Text.Encoding.UTF8, detectEncodingFromByteOrderMarks: true);
            result = JsonSerializer.Deserialize<CompanionSnapshot>(text.ReadToEnd(), JsonOptions)
                ?? throw new InvalidDataException("Snapshot is empty.");
        }
        Validate(result);
        var now = DateTimeOffset.Now;
        return result with { Providers = result.Providers.Select(p => p with
            { Limits = p.Limits.Evaluated(now), LocalUsage = p.LocalUsage?.Evaluated(now) }).ToArray() };
    }
    // Only large identifiers can dominate a snapshot. This threshold selects a size
    // check, never a rejection. A name can occur in the ID, label, headline and cache.
    public static bool RequiresQuotaSizeCheck(ProviderReading reading)
    {
        if (reading.Id is not ("copilot" or "ollama") || reading.State is not (ReadingState.Ready or ReadingState.Stale)) return false;
        var remaining = MaximumBytes / 128;
        for (var i = 0; i < reading.Windows.Count; i++)
            if ((remaining -= reading.Windows[i].Id.Length) < 0) return true;
        return false;
    }

    internal static void CheckQuotaSize(ProviderReading reading)
    {
        if (!RequiresQuotaSizeCheck(reading)) return;
        // Headline repeats the first window. When account metadata is present
        // the dashboard also keeps the original reading for a same-owner restart.
        long textBytes = 0;
        var copies = reading.Account is null ? 1L : 2L;
        for (var i = 0; i < reading.Windows.Count; i++)
        {
            var window = reading.Windows[i];
            var bytes = JsonEncodedText.Encode(window.Id, SnapshotWriteOptions.Encoder).EncodedUtf8Bytes.Length
                + JsonEncodedText.Encode(window.Name, SnapshotWriteOptions.Encoder).EncodedUtf8Bytes.Length;
            textBytes += copies * (i == 0 ? 2 : 1) * bytes;
            if (textBytes > MaximumBytes) throw new InvalidDataException("Snapshot is too large.");
        }
        var provider = new CompanionProvider(reading.Id, ProviderCatalog.Find(reading.Id)!.Name, true, null,
            reading with { Account = null }, CachedLimits: reading.Account is null ? null : reading);
        var minimum = new CompanionSnapshot(1, reading.UpdatedAt!.Value, [provider]);
        if (Encode(minimum).Length > MaximumBytes) throw new InvalidDataException("Snapshot is too large.");
    }

    public static void Write(CompanionSnapshot snapshot, string? path = null) => WritePayload(Encode(snapshot), path);

    // Only a live dashboard can turn a failed refresh into a provider error.
    // Backup, import and explicit writes still reject the entire oversized document.
    public static CompanionSnapshot WriteDashboard(CompanionSnapshot snapshot, string? path = null)
    {
        var payload = Encode(snapshot);
        if (payload.Length > MaximumBytes)
        {
            foreach (var provider in snapshot.Providers)
            {
                if (!RequiresQuotaSizeCheck(provider.Limits)) continue;
                var error = new ProviderReading(provider.Id, ReadingState.Error, [],
                    Message: provider.Id == "ollama" ? "Unable to refresh provider usage. Check the connection."
                        : "Unable to refresh. Check the provider connection.");
                var isolated = snapshot with
                {
                    Providers = snapshot.Providers.Select(p => p.Id == provider.Id
                        ? p with { Limits = error, CachedLimits = null } : p).ToArray()
                };
                var smaller = Encode(isolated);
                // Preserve the previous file if no single quota dominates the
                // overflow or if removing that quota would still exceed the cap.
                if (smaller.Length > MaximumBytes || smaller.Length >= payload.Length - smaller.Length) continue;
                snapshot = isolated;
                payload = smaller;
                break;
            }
        }
        WritePayload(payload, path);
        return snapshot;
    }

    private static byte[] Encode(CompanionSnapshot snapshot)
    {
        Validate(snapshot);
        var payload = JsonSerializer.SerializeToUtf8Bytes(snapshot, SnapshotWriteOptions);
        // At most one historyComplete member per provider (under 64 bytes including
        // indentation and CRLF). Only retry documents the original writer could fit.
        if (payload.Length > MaximumBytes && payload.Length - MaximumBytes <= 64 * snapshot.Providers.Count
            && snapshot.Providers.Any(p => p.LocalUsage?.HistoryComplete is not null))
        {
            var previous = snapshot with
            {
                Providers = snapshot.Providers.Select(p => p.LocalUsage is { HistoryComplete: not null } local
                    ? p with { LocalUsage = local with { HistoryComplete = null } } : p).ToArray()
            };
            if (JsonSerializer.SerializeToUtf8Bytes(previous, SnapshotWriteOptions).Length <= MaximumBytes)
                payload = JsonSerializer.SerializeToUtf8Bytes(snapshot, RoundTripDoubleConverter.CompactDisk);
        }
        return payload;
    }

    private static void WritePayload(byte[] payload, string? path)
    {
        if (payload.Length > MaximumBytes) throw new InvalidDataException("Snapshot is too large.");
        path ??= SnapshotPath;
        Directory.CreateDirectory(Path.GetDirectoryName(Path.GetFullPath(path))!);
        var temporary = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            using var lease = Stage(temporary, payload);
            try { Publish(temporary, path); }
            catch (Exception error) when (OperatingSystem.IsWindows() && IsBlockedRename(error))
            {
                // A directory reader can block File.Move from reopening the parent even
                // after all retries. The staged handle can still rename within that parent.
                // The native operation refuses replacement even if a new file races us.
                if (error is IOException && (error.HResult & 0xffff) == 32
                    && lease is { IsInvalid: false } && !File.Exists(path))
                {
                    try { WindowsFileRename.InSameDirectory(lease, Path.GetFileName(path)); return; }
                    catch (Exception retry) when (retry is IOException or EncoderFallbackException)
                    {
                        // Keep the original sharing violation and its cleanup diagnostics.
                    }
                }
                // Observe only our two paths before cleanup; no user data or file names.
                error.Data[PublicationState] = $"deleteLease={lease is { IsInvalid: false }}, stagedFileVisible={File.Exists(temporary)}, destinationFileVisible={File.Exists(path)}";
                throw;
            }
        }
        catch (Exception error)
        {
            // A sharing violation can also prevent cleanup. Preserve the original error.
            try { File.Delete(temporary); }
            catch (Exception cleanup) when (cleanup is IOException or UnauthorizedAccessException)
            {
                error.Data["CodeRim.Snapshot.CleanupHResult"] = cleanup.HResult;
            }
            throw;
        }
    }

    internal static SafeFileHandle? Stage(string temporary, byte[] payload)
    {
        if (!OperatingSystem.IsWindows())
        {
            File.WriteAllBytes(temporary, payload);
            return null;
        }
        using var writer = OpenStagingWriter(temporary);
        writer.Write(payload);
        writer.Flush();
        const uint deleteAccess = 0x0001_0000;
        // Keep only DELETE access after closing the writer. Published snapshots can
        // immediately be opened for read with the existing read/delete sharing mode.
        // If a filesystem cannot grant the lease, Publish still uses its bounded retries.
        return ReOpenFile(writer.SafeFileHandle, deleteAccess, FileShare.ReadWrite | FileShare.Delete, 0);
    }

    [SupportedOSPlatform("windows")]
    internal static FileStream OpenStagingWriter(string temporary)
    {
        try
        {
            // Reserve DELETE while creating the writer, before another handle can deny
            // the delete-only lease acquired after flushing. Inherit the usual file ACL.
            const FileSystemRights genericWrite = FileSystemRights.Write | FileSystemRights.ReadPermissions | FileSystemRights.Synchronize;
            return new FileInfo(temporary).Create(FileMode.Create, genericWrite | FileSystemRights.Delete,
                FileShare.Delete, 4096, FileOptions.None, fileSecurity: null);
        }
        catch (UnauthorizedAccessException)
        {
            // Some directories permit writing the file and deleting children through
            // the parent. Preserve the previous writer and bounded publication there.
            return new FileStream(temporary, FileMode.Create, FileAccess.Write, FileShare.Delete);
        }
    }

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern SafeFileHandle ReOpenFile(SafeFileHandle file, uint desiredAccess, FileShare shareMode, uint flags);

    // A blocked Windows rename can report sharing (32), lock (33) or access denied (5).
    // The latter can also be permanent permission denial: never alter permissions
    // or bypass it. Keep complete snapshots and stop after seven 50 ms waits.
    internal static void Publish(string temporary, string path, Action<Exception>? publicationBlocked = null)
    {
        for (var attempt = 0; ; attempt++)
        {
            try { File.Move(temporary, path, true); return; }
            catch (Exception error) when (OperatingSystem.IsWindows() && attempt < 7 && IsBlockedRename(error))
            {
                publicationBlocked?.Invoke(error);
                Thread.Sleep(50); // at most seven waits (350 ms); never an unbounded retry
            }
        }
    }
    private static bool IsBlockedRename(Exception error) =>
        error is IOException && (error.HResult & 0xffff) is 32 or 33
        || error is UnauthorizedAccessException && (error.HResult & 0xffff) == 5;
    private static void Validate(CompanionSnapshot snapshot)
    {
        if (snapshot.SchemaVersion != 1 || snapshot.GeneratedAt == default || snapshot.Providers is null || snapshot.Providers.Count > 70)
            throw new InvalidDataException("Invalid snapshot structure or schema.");
        var ids = new HashSet<string>(StringComparer.Ordinal);
        foreach (var provider in snapshot.Providers)
        {
            if (provider is null || ProviderCatalog.Find(provider.Id) is null || !ids.Add(provider.Id) || string.IsNullOrWhiteSpace(provider.Name)
                || provider.AccountScope?.Length > 128
                || provider.Limits is null || provider.Limits.Id != provider.Id || !Enum.IsDefined(provider.Limits.State)
                || provider.Limits.Windows is null || provider.Limits.Windows.Count > ProviderReading.MaximumWindows)
                throw new InvalidDataException("Invalid provider reading.");
            provider.Limits.Validate(provider.Id);
            provider.CachedLimits?.Validate(provider.Id);
            if (provider.LocalUsage is { } local && (local.Scope != "this-pc" || local.Totals is null || local.Totals.Count > 4
                || local.Totals.Any(x => x.Key is not ("today" or "week" or "month" or "all-time") || !x.Value.IsValid)))
                throw new InvalidDataException("Invalid local usage.");
        }
    }
    public static LocalUsage Local(UsageSnapshot snapshot, DateTimeOffset now) => new("this-pc", snapshot.Quality == DataQuality.Exact ? "ready" : (snapshot.Quality == DataQuality.Partial || snapshot.RetainsPartialHistory) ? "partial" : snapshot.Quality == DataQuality.Stale ? "stale" : "unavailable", snapshot.UpdatedAt,
        snapshot.Through ?? snapshot.UpdatedAt ?? now, snapshot.TimeZoneIdentifier ?? "", new Dictionary<string, TokenUsage>(StringComparer.Ordinal) { ["today"] = snapshot.Today, ["week"] = snapshot.Week, ["month"] = snapshot.Month, ["all-time"] = snapshot.AllTime })
        {
            Stale = snapshot.Quality == DataQuality.Stale,
            HistoryComplete = snapshot.HistoryRepaired && !snapshot.RetainsPartialHistory
                && snapshot.Quality is DataQuality.Exact or DataQuality.Stale ? false : null
        };
}
