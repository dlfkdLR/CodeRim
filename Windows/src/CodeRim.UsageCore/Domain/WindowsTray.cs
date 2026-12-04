using System.Runtime.CompilerServices;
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

    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public TrayEffect Advance(TrayRequest request, int size = 0, int color = 0)
    {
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
    }

    public static ReadOnlySpan<WindowsTrayCommand> Commands => Menu.Items;

    // WinForms owns these labels, Windows shortcuts and bindings for the lifetime of the menu.
    private static class Menu
    {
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
    }
}
