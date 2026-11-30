using System.Drawing;
using System.Runtime.InteropServices;
using System.Windows.Forms;
using CodeRim.Core.Domain;

namespace CodeRim.Windows.Tray;

internal sealed class TrayIconHost : IDisposable
{
    private readonly NotifyIcon notifyIcon;
    private readonly Font menuFont = (Font)(SystemFonts.MenuFont ?? SystemFonts.DefaultFont).Clone();
    private readonly Func<bool> notchVisible;
    private readonly Func<bool> canCheckUpdates;
    private readonly ToolStripMenuItem notchItem;
    private readonly ToolStripMenuItem updateItem;
    private readonly Bitmap settingsGlyph = TrayMenuGlyph.Render(TrayMenuSymbol.Settings);
    private readonly Bitmap quitGlyph = TrayMenuGlyph.Render(TrayMenuSymbol.Quit);
    private Icon? icon;
    private WindowsTrayState state;
    internal ContextMenuStrip Menu { get; }

    public TrayIconHost(Action showUsage, Action toggleNotch, Action showSettings, Action checkUpdates,
        Action quit, Func<bool> notchVisible, Func<bool> canCheckUpdates)
    {
        this.notchVisible = notchVisible; this.canCheckUpdates = canCheckUpdates;
        Menu = new ContextMenuStrip { Font = menuFont, ShowImageMargin = true, ShowCheckMargin = false,
            AccessibleName = "CodeRim", Renderer = new TrayMenuRenderer() };
        Action[] actions = [showUsage, toggleNotch, showSettings, checkUpdates, quit];
        ToolStripMenuItem? notch = null, updates = null;
        var commands = WindowsTrayState.Commands;
        var items = new ToolStripItem[commands.Length];
        for (int i = 0; i < commands.Length; i++)
        {
            ref readonly var command = ref commands[i];
            if (command.Id == TrayCommandId.Separator)
            {
                items[i] = new ToolStripSeparator();
                continue;
            }
            var index = (int)command.Id - 1;
            var item = Item(command.Title, actions[index], (Keys)command.Shortcut, command.Display);
            if (command.Id == TrayCommandId.Settings) { item.Tag = TrayMenuSymbol.Settings; item.Image = settingsGlyph; }
            if (command.Id == TrayCommandId.Quit) { item.Tag = TrayMenuSymbol.Quit; item.Image = quitGlyph; }
            if (command.Binding == TrayStateBinding.NotchVisibility) notch = item;
            if (command.Binding == TrayStateBinding.UpdateAvailability) updates = item;
            items[i] = item;
        }
        Menu.Items.AddRange(items);
        notchItem = notch ?? throw new InvalidOperationException("Missing notch visibility command.");
        updateItem = updates ?? throw new InvalidOperationException("Missing update availability command.");
        Menu.Opening += (_, _) => RefreshState();
        // The left-click path uses the same popup as right click. Foreground activation
        // lets the framework dismiss it on an outside click, even without a dashboard.
        Menu.Opened += (_, _) => SetForegroundWindow(Menu.Handle);
        notifyIcon = new NotifyIcon { Text = "CodeRim", ContextMenuStrip = Menu };
        notifyIcon.MouseClick += (_, args) => { if (args.Button == MouseButtons.Left) ShowMenu(Cursor.Position); };
        RefreshAppearance(); RefreshState(); notifyIcon.Visible = true;
    }

    private ToolStripMenuItem Item(string title, Action action, Keys shortcut, string? display)
    {
        var item = new ToolStripMenuItem(title) { AccessibleName = title, ShortcutKeys = shortcut };
        if (display is not null) item.ShortcutKeyDisplayString = display;
        item.Click += (_, _) => { action(); RefreshState(); };
        return item;
    }
    internal void ShowMenu(Point location)
    {
        switch (state.Advance(Menu.Visible ? TrayRequest.PopupVisible : TrayRequest.PopupClosed))
        {
            case TrayEffect.Show: Menu.Show(location); break;
            case TrayEffect.Close: Menu.Close(); break;
        }
    }
    internal void RefreshState()
    {
        if (state.IsDisposed) return;
        notchItem.Checked = notchVisible(); updateItem.Enabled = canCheckUpdates();
    }
    internal void RefreshAppearance()
    {
        if (state.IsDisposed) return;
        var size = SystemInformation.SmallIconSize.Width;
        var color = TrayMark.Foreground();
        var next = state;
        if (next.Advance(TrayRequest.Appearance, size, color.ToArgb()) == TrayEffect.ReplaceIcon)
        {
            var replacement = TrayMark.Create(size, color);
            try { notifyIcon.Icon = replacement; }
            catch { replacement.Dispose(); throw; }
            var previous = icon;
            icon = replacement;
            state = next;
            previous?.Dispose();
        }
        // The native menu palette may change even while the taskbar icon stays the same.
        Menu.Invalidate();
    }
    public void Notify(string title, string message) => notifyIcon.ShowBalloonTip(6000, title, message, ToolTipIcon.Info);
    public void Dispose()
    {
        if (state.Advance(TrayRequest.Dispose) != TrayEffect.Dispose) return;
        notifyIcon.Visible = false; notifyIcon.Dispose(); Menu.Dispose(); icon?.Dispose(); menuFont.Dispose();
        settingsGlyph.Dispose(); quitGlyph.Dispose();
    }
    [DllImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetForegroundWindow(IntPtr window);
}
