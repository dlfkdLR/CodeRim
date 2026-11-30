using System.Runtime.InteropServices;

namespace CodeRim.Core.Domain;

public enum TrayCommandId : uint { Separator, Usage, Notch, Settings, Updates, Quit }
public enum TrayStateBinding : uint { Fixed, NotchVisibility, UpdateAvailability }
public enum TrayRequest : uint { PopupClosed, PopupVisible, Appearance, Dispose }
public enum TrayEffect : uint { None, Show, Close, ReplaceIcon, Dispose }
public readonly record struct WindowsTrayCommand(TrayCommandId Id, string Title, uint Shortcut, string? Display, TrayStateBinding Binding);

[StructLayout(LayoutKind.Sequential)]
public struct WindowsTrayState
{
    private int iconSize;
    private int argb;
    private int disposed;

    public readonly bool IsDisposed => disposed != 0;

    public TrayEffect Advance(TrayRequest request, int size = 0, int color = 0)
    {
#if CODERIM_RUST_ACCOUNTING
        return Native.Advance(ref this, request, size, color);
#else
        if (IsDisposed) return TrayEffect.None;
        switch (request)
        {
            case TrayRequest.PopupClosed: return TrayEffect.Show;
            case TrayRequest.PopupVisible: return TrayEffect.Close;
            case TrayRequest.Appearance:
                size = Math.Clamp(size, 16, 256);
                if (iconSize == size && argb == color) return TrayEffect.None;
                iconSize = size;
                argb = color;
                return TrayEffect.ReplaceIcon;
            case TrayRequest.Dispose:
                disposed = 1;
                return TrayEffect.Dispose;
            default: return TrayEffect.None;
        }
#endif
    }

    public static ReadOnlySpan<WindowsTrayCommand> Commands => Menu.Items;

    private static class Menu
    {
#if CODERIM_RUST_ACCOUNTING
        internal static readonly WindowsTrayCommand[] Items = Load();

        private static unsafe WindowsTrayCommand[] Load()
        {
            var source = Native.Commands(out var count);
            var entries = new WindowsTrayCommand[checked((int)count)];
            for (int i = 0; i < entries.Length; i++)
            {
                ref readonly var command = ref source[i];
                entries[i] = new(command.Id, Marshal.PtrToStringUTF8(command.Title)!, command.Shortcut,
                    Marshal.PtrToStringUTF8(command.Display), command.Binding);
            }
            return entries;
        }
#else
        internal static readonly WindowsTrayCommand[] Items =
        [
            new(TrayCommandId.Usage, "Token Usage…", 0x20055, null, TrayStateBinding.Fixed),
            new(TrayCommandId.Separator, "", 0, null, TrayStateBinding.Fixed),
            new(TrayCommandId.Notch, "Show Notch", 0, null, TrayStateBinding.NotchVisibility),
            new(TrayCommandId.Settings, "Settings…", 0x200bc, "Ctrl+,", TrayStateBinding.Fixed),
            new(TrayCommandId.Updates, "Check for Updates…", 0, null, TrayStateBinding.UpdateAvailability),
            new(TrayCommandId.Separator, "", 0, null, TrayStateBinding.Fixed),
            new(TrayCommandId.Quit, "Quit CodeRim", 0x20051, null, TrayStateBinding.Fixed)
        ];
#endif
    }

#if CODERIM_RUST_ACCOUNTING
    [StructLayout(LayoutKind.Sequential)]
    private readonly record struct NativeCommand(nint Title, nint Display, TrayCommandId Id, uint Shortcut, TrayStateBinding Binding);

    private static class Native
    {
        static Native() => RustAccountingLibrary.EnsureResolverInstalled();

        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_tray_commands", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        [SuppressGCTransition]
        internal static extern unsafe NativeCommand* Commands(out nuint count);

        [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
        [DllImport(RustAccountingLibrary.BridgeName, EntryPoint = "cr_windows_tray_advance", CallingConvention = CallingConvention.Cdecl, ExactSpelling = true)]
        [SuppressGCTransition]
        internal static extern TrayEffect Advance(ref WindowsTrayState state, TrayRequest request, int size, int color);
    }
#endif
}
