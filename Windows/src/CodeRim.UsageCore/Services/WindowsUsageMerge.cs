#if CODERIM_RUST_ACCOUNTING
using System.Runtime.InteropServices;
using CodeRim.Core.Domain;
using RawUsage = CodeRim.Core.Domain.RustAccountingLibrary.RawUsage;

namespace CodeRim.Core.Services;

internal static class WindowsUsageMerge
{
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct ClaudeRevision(RawUsage Usage, int NextOwner, int NextTime, int Repaired);

    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct CodexRevision(int NextUsage, int AcceptPrice, int Repaired);

    static WindowsUsageMerge() => RustAccountingLibrary.EnsureResolverInstalled();

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_claude_revision_v1",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    [SuppressGCTransition]
    private static extern ClaudeRevision MergeClaude(RawUsage first, RawUsage next, long firstTime, long nextTime,
        int firstHasParent, int nextParentMatchesFirst, int firstRepaired, int nextRepaired);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_codex_revision_v1",
        CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
    [SuppressGCTransition]
    private static extern CodexRevision MergeCodex(RawUsage first, RawUsage next, int firstRepaired, int nextRepaired);

    internal static UsageEvent Claude(UsageEvent first, UsageEvent next, bool reuseUnchangedOwner = false)
    {
        var revision = MergeClaude(RawUsage.From(first.Usage), RawUsage.From(next.Usage),
            first.OccurredAt.UtcTicks, next.OccurredAt.UtcTicks, first.ImportParentSessionId is null ? 0 : 1,
            next.ImportParentSessionId == first.SessionId ? 1 : 0, first.Repaired ? 1 : 0, next.Repaired ? 1 : 0);
        var owner = revision.NextOwner != 0 ? next : first;
        var usage = revision.Usage.ToUsage();
        var occurredAt = revision.NextTime != 0 ? next.OccurredAt : first.OccurredAt;
        if (reuseUnchangedOwner && owner.Usage == usage && owner.OccurredAt.EqualsExact(occurredAt)
            && owner.Repaired == (revision.Repaired != 0)) return owner;
        return owner with {
            Usage = usage,
            OccurredAt = occurredAt,
            Repaired = revision.Repaired != 0 };
    }

    internal static UsageEvent Codex(UsageEvent first, UsageEvent next)
    {
        var revision = MergeCodex(RawUsage.From(first.Usage), RawUsage.From(next.Usage),
            first.Repaired ? 1 : 0, next.Repaired ? 1 : 0);
        var price = revision.AcceptPrice != 0 ? next.PricingContext ?? first.PricingContext : first.PricingContext;
        if (revision.NextUsage == 0 && first.PricingContext == price && first.Repaired == (revision.Repaired != 0))
            return first;
        return first with {
            Usage = revision.NextUsage != 0 ? next.Usage : first.Usage,
            PricingContext = price,
            Repaired = revision.Repaired != 0 };
    }
}
#endif
