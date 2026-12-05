using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Windows.Forms;
using System.Windows.Forms.Integration;
using System.Windows.Threading;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

internal static class Program
{
    private const BindingFlags Members = BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic;
    private static readonly Type Host = typeof(CodeRim.Windows.App).Assembly.GetType("CodeRim.Windows.Tray.TrayIconHost", true)!;

    [DllImport("user32.dll", ExactSpelling = true, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PostMessageW(nint window, uint message, nint key, nint data);

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern uint GetGuiResources(nint process, uint flags);

    [StructLayout(LayoutKind.Sequential)]
    private struct ShellIconId
    {
        internal uint Size;
        internal nint Window;
        internal uint Id;
        internal Guid Guid;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct NotifyData
    {
        internal uint Size;
        internal nint Window;
        internal uint Id, Flags, CallbackMessage;
        internal nint Icon;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 128)] internal string? Tip;
        internal uint State, StateMask;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 256)] internal string? Info;
        internal uint Timeout;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 64)] internal string? InfoTitle;
        internal uint InfoFlags;
        internal Guid Item;
        internal nint BalloonIcon;
    }

    [DllImport("shell32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool Shell_NotifyIconW(uint message, ref NotifyData icon);

    private static bool HasRegistration(ShellIconId id, string tooltip)
    {
        // NIM_MODIFY the existing tooltip. Explorer can accept this for an overflow icon
        // even when it cannot expose a rectangle in the taskbar's current layout.
        var data = new NotifyData { Size = (uint)Marshal.SizeOf<NotifyData>(), Window = id.Window, Id = id.Id, Flags = 4, Tip = tooltip };
        return Shell_NotifyIconW(1, ref data);
    }

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern uint GetWindowThreadProcessId(nint window, out uint pid);

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern nint GetShellWindow();

    private static object WindowOwner(nint window)
    {
        var thread = GetWindowThreadProcessId(window, out uint pid);
        if (thread == 0) return new { present = false };
        using var owner = Process.GetProcessById((int)pid);
        return new { present = true, process = owner.ProcessName, session = owner.SessionId };
    }

    private static object ShellControl(ShellIconId id, bool callbacks = false)
    {
        // This independent Win32 icon uses its own ID on this probe's HWND; it can never
        // repair or remove the application's registration.
        const string tooltip = "Synthetic CodeRim shell probe";
        var data = new NotifyData { Size = (uint)Marshal.SizeOf<NotifyData>(), Window = id.Window,
            Id = id.Id, Flags = callbacks ? 1u | 2u | 4u : 2u | 4u, CallbackMessage = callbacks ? 0x8001u : 0u,
            Icon = SystemIcons.Application.Handle, Tip = tooltip };
        bool absentBefore = !HasRegistration(id, tooltip);
        bool added = Shell_NotifyIconW(0, ref data);
        bool modified;
        int bounds;
        bool removed = false;
        try
        {
            modified = HasRegistration(id, tooltip);
            bounds = Shell_NotifyIconGetRect(in id, out _);
        }
        finally
        {
            if (added) removed = Shell_NotifyIconW(2, ref data);
        }
        return new { absentBefore, added, modified, bounds, removed, absentAfter = !HasRegistration(id, tooltip) };
    }

    [DllImport("user32.dll", ExactSpelling = true, CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern nint CreateWindowExW(uint extendedStyle, string windowClass, string title, uint style,
        int x, int y, int width, int height, nint parent, nint menu, nint instance, nint parameter);

    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool DestroyWindow(nint window);

    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool UpdateWindow(nint window);

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern nint GetForegroundWindow();

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern int GetSystemMetrics(int index);

    [DllImport("shell32.dll", ExactSpelling = true)]
    private static extern int SHQueryUserNotificationState(out int state);

    [DllImport("user32.dll", ExactSpelling = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool SetForegroundWindow(nint window);

    [DllImport("user32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
    private static extern int GetClassNameW(nint window, System.Text.StringBuilder name, int capacity);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("kernel32.dll", ExactSpelling = true)]
    private static extern Microsoft.Win32.SafeHandles.SafeProcessHandle OpenProcess(uint access, int inherit, uint id);

    [DefaultDllImportSearchPaths(DllImportSearchPath.System32)]
    [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
    private static extern int GetApplicationUserModelId(Microsoft.Win32.SafeHandles.SafeProcessHandle process,
        ref uint capacity, System.Text.StringBuilder identifier);

    private static object ForegroundOwner()
    {
        var window = GetForegroundWindow();
        if (GetWindowThreadProcessId(window, out var pid) == 0) return new { present = false };
        var windowClass = new System.Text.StringBuilder(256);
        GetClassNameW(window, windowClass, windowClass.Capacity);
        using var process = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        var app = new System.Text.StringBuilder(512);
        uint count = (uint)app.Capacity;
        int result = process.IsInvalid ? -1 : GetApplicationUserModelId(process, ref count, app);
        return new { owner = WindowOwner(window), windowClass = windowClass.ToString(),
            application = result == 0 ? app.ToString() : null, applicationResult = result };
    }

    private static object TopLevelShellControl()
    {
        // Use a real, visible top-level Win32 window and its own low icon ID. The
        // previous control used a separate ID on the framework-owned NotifyIcon HWND.
        var window = CreateWindowExW(0, "STATIC", "CodeRim notification area probe",
            0x10CF0000, 60, 60, 240, 100, 0, 0, 0, 0);
        if (window == 0) throw new Win32Exception(Marshal.GetLastPInvokeError());
        try
        {
            UpdateWindow(window);
            Application.DoEvents();
            var beforeActivation = ForegroundOwner();
            bool activated = SetForegroundWindow(window);
            Application.DoEvents();
            var afterActivation = ForegroundOwner();
            var result = SHQueryUserNotificationState(out int state);
            var iconId = new ShellIconId { Size = (uint)Marshal.SizeOf<ShellIconId>(), Window = window, Id = 1 };
            return new { registration = ShellControl(iconId, callbacks: true), notificationResult = result,
                notificationState = state, remoteSession = GetSystemMetrics(0x1000) != 0,
                foreground = WindowOwner(GetForegroundWindow()), ownForeground = GetForegroundWindow() == window,
                beforeActivation, activated, afterActivation };
        }
        finally { DestroyWindow(window); }
    }

    [DllImport("shell32.dll", ExactSpelling = true)]
    private static extern int Shell_NotifyIconGetRect(in ShellIconId icon, out Rectangle location);

    [DllImport("user32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)]
    private static extern nint FindWindowW(string className, string? title);

    private static void Require(bool test, string message)
    {
        if (!test) throw new InvalidOperationException(message);
    }

    private static void PumpUntil(Func<bool> done, string description)
    {
        var timer = Stopwatch.StartNew();
        do
        {
            var frame = new DispatcherFrame();
            var tick = new DispatcherTimer(DispatcherPriority.Background) { Interval = TimeSpan.FromMilliseconds(12) };
            tick.Tick += (_, _) => { tick.Stop(); frame.Continue = false; };
            tick.Start();
            Dispatcher.PushFrame(frame);
        } while (!done() && timer.Elapsed < TimeSpan.FromSeconds(3));
        Require(done(), description);
    }

    private static void Key(ContextMenuStrip menu, Keys key, Func<bool> done)
    {
        if (!PostMessageW(menu.Handle, 0x100, (nint)key, 0) || !PostMessageW(menu.Handle, 0x101, (nint)key, unchecked((nint)(int)0xc0000001)))
            throw new Win32Exception(Marshal.GetLastWin32Error());
        PumpUntil(done, $"Tray key {key} failed. Visible {menu.Visible}, selected {menu.Items.Cast<ToolStripItem>().FirstOrDefault(i => i.Selected)?.Text}");
    }

    private static string Capture(Bitmap bitmap, string? path)
    {
        var rectangle = new Rectangle(Point.Empty, bitmap.Size);
        var data = bitmap.LockBits(rectangle, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
        byte[] pixels = new byte[rectangle.Width * rectangle.Height * 4];
        try
        {
            for (int y = 0; y < rectangle.Height; y++)
                Marshal.Copy(data.Scan0 + y * data.Stride, pixels, y * rectangle.Width * 4, rectangle.Width * 4);
        }
        finally { bitmap.UnlockBits(data); }
        if (path is not null) bitmap.Save(path, ImageFormat.Png);
        return Convert.ToHexString(SHA256.HashData(pixels));
    }

#if CODERIM_TRAY_POLICY
    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    private static int CommandCount() => WindowsTrayState.Commands.Length;

    [System.Runtime.CompilerServices.MethodImpl(System.Runtime.CompilerServices.MethodImplOptions.NoInlining)]
    private static TrayEffect FirstIcon(ref WindowsTrayState state) => state.Advance(TrayRequest.Appearance, 16, -1);
#endif

    [STAThread]
    private static void Main(string[] args)
    {
        WindowsFormsHost.EnableWindowsFormsInterop();
        _ = new System.Windows.Application { ShutdownMode = System.Windows.ShutdownMode.OnExplicitShutdown };
        bool afterHistory = args.Contains("--after-history");
        if (afterHistory)
        {
            // DashboardStore aggregates retained events before App constructs TrayIconHost.
            var through = new DateTimeOffset(2026, 1, 12, 12, 0, 0, TimeSpan.Zero);
            UsageAggregation.Aggregate([new UsageEvent("synthetic", through, new TokenUsage(12, 1, 7))],
                through, WeekStart.Monday, false, TimeZoneInfo.Utc);
        }
        const string bridgeState = "CodeRim.UsageCore.RustAccountingLibrary.Loaded";
        bool bridgeBefore = AppContext.GetData(bridgeState) is true;
        if (args.Contains("--policy-cost"))
        {
#if CODERIM_TRAY_POLICY
            var begin = Stopwatch.GetTimestamp();
            var initialBytes = GC.GetAllocatedBytesForCurrentThread();
            int count = CommandCount();
            var commandEnd = Stopwatch.GetTimestamp();
            var commandTotal = GC.GetAllocatedBytesForCurrentThread();
            var initialState = new WindowsTrayState();
            var effect = FirstIcon(ref initialState);
            var end = Stopwatch.GetTimestamp();
            var stateTotal = GC.GetAllocatedBytesForCurrentThread();
            Require(count == 7 && effect == TrayEffect.ReplaceIcon, "Missing startup menu/appearance decisions");
            Console.WriteLine(JsonSerializer.Serialize(new { commandUs = Stopwatch.GetElapsedTime(begin, commandEnd).TotalMicroseconds,
                commandBytes = commandTotal - initialBytes, stateUs = Stopwatch.GetElapsedTime(commandEnd, end).TotalMicroseconds,
                stateBytes = stateTotal - commandTotal, bridgeBefore, bridgeAfter = AppContext.GetData(bridgeState) is true }));
            return;
#else
            throw new InvalidOperationException("The release has no separate tray policy entry point.");
#endif
        }
        var records = new List<string>();
        bool visible = false, updates = false;
        using var process = Process.GetCurrentProcess();
        var allocation = GC.GetAllocatedBytesForCurrentThread();
        var initial = Stopwatch.GetTimestamp();
        IDisposable? owned = null;
        using var tray = (IDisposable)Host.GetConstructors(Members).Single().Invoke([
            (Action)(() => records.Add("usage")), (Action)(() => { visible = !visible; records.Add("notch"); }),
            (Action)(() => records.Add("settings")), (Action)(() => records.Add("updates")),
            (Action)(() => { records.Add("quit"); owned!.Dispose(); }),
            (Func<bool>)(() => visible), (Func<bool>)(() => updates)
        ]);
        owned = tray;
        var createUs = Stopwatch.GetElapsedTime(initial).TotalMicroseconds;
        var createBytes = GC.GetAllocatedBytesForCurrentThread() - allocation;
        bool bridgeAfter = AppContext.GetData(bridgeState) is true;
        if (args.Contains("--first-popup"))
        {
            var popup = (ContextMenuStrip)Host.GetProperty("Menu", Members)!.GetValue(tray)!;
            var showPopup = Host.GetMethod("ShowMenu", Members)!.CreateDelegate<Action<Point>>(tray);
            var popupArea = Screen.PrimaryScreen!.WorkingArea;
            var popupPosition = new Point(popupArea.Left + popupArea.Width / 2, popupArea.Top + popupArea.Height / 2);
            bool opened = false, painted = false;
            popup.Opened += (_, _) => opened = true;
            popup.Paint += (_, _) => painted = true;
            var beforeOpen = GC.GetAllocatedBytesForCurrentThread();
            var openStart = Stopwatch.GetTimestamp();
            showPopup(popupPosition);
            popup.Update();
            PumpUntil(() => opened && painted && popup.Visible, "The first native popup was not painted");
            var openEnd = Stopwatch.GetTimestamp();
            var openTotal = GC.GetAllocatedBytesForCurrentThread();
            Require(popup.Items.Count == 7 && popup.Items[0].AccessibleName == "Token Usage…", "The first painted menu omitted its commands");
            popup.Close();
            Console.WriteLine(JsonSerializer.Serialize(new { createUs, createBytes, bridgeBefore, bridgeAfter, opened, painted,
                popupUs = Stopwatch.GetElapsedTime(openStart, openEnd).TotalMicroseconds, popupBytes = openTotal - beforeOpen,
                elapsedToPaintUs = Stopwatch.GetElapsedTime(initial, openEnd).TotalMicroseconds }));
            return;
        }
        if (afterHistory)
        {
            Console.WriteLine(JsonSerializer.Serialize(new {createUs, createBytes, bridgeBefore, bridgeAfter}));
            return;
        }
        var menu = (ContextMenuStrip)Host.GetProperty("Menu", Members)!.GetValue(tray)!;
        var notify = (NotifyIcon)Host.GetField("notifyIcon", Members)!.GetValue(tray)!;
        Require(notify.Visible && ReferenceEquals(notify.ContextMenuStrip, menu) && notify.Text == "CodeRim", "Missing native shell icon/menu");
        // WinForms registers this HWND/uID pair with the shell. Exercise only this process's icon.
        var iconWindow = (NativeWindow)typeof(NotifyIcon).GetField("_window", Members)!.GetValue(notify)!;
        var shellId = new ShellIconId
        {
            Size = (uint)Marshal.SizeOf<ShellIconId>(), Window = iconWindow.Handle,
            Id = (uint)typeof(NotifyIcon).GetField("_id", Members)!.GetValue(notify)!
        };
        var taskbar = FindWindowW("Shell_TrayWnd", null);
        var hasTaskbar = taskbar != 0;
        var environment = new { shell = WindowOwner(GetShellWindow()), taskbar = WindowOwner(taskbar),
            iconOwner = WindowOwner(shellId.Window), ownSession = process.SessionId,
            os = Environment.OSVersion.VersionString, interactive = Environment.UserInteractive,
            notifyBytes = Marshal.SizeOf<NotifyData>(), identifierBytes = Marshal.SizeOf<ShellIconId>() };
        var controlId = shellId;
        controlId.Id ^= 0x40000000;
        var control = ShellControl(controlId);
        var unusedId = shellId; unusedId.Id ^= 0x80000000;
        bool unknownIdAccepted = HasRegistration(unusedId, notify.Text);
        int shellResult = Shell_NotifyIconGetRect(in shellId, out _);
        bool modified = HasRegistration(shellId, notify.Text);
        if (hasTaskbar && shellResult != 0 && !modified)
        {
            var timeout = Stopwatch.StartNew();
            PumpUntil(() => (shellResult = Shell_NotifyIconGetRect(in shellId, out _)) == 0
                || (modified = HasRegistration(shellId, notify.Text)) || timeout.ElapsedMilliseconds >= 2500,
                "Shell registration checks did not finish.");
        }
        bool registered = shellResult == 0 || modified;
        uint callback = (uint)(int)typeof(NotifyIcon).GetField("WM_TRAYMOUSEMESSAGE", BindingFlags.NonPublic | BindingFlags.Static)!.GetRawConstantValue()!;
        var refresh = Host.GetMethod("RefreshAppearance", Members)!.CreateDelegate<Action>(tray);
        var state = Host.GetMethod("RefreshState", Members)!.CreateDelegate<Action>(tray);
        var show = Host.GetMethod("ShowMenu", Members)!.CreateDelegate<Action<Point>>(tray);
        var area = Screen.PrimaryScreen!.WorkingArea;
        var position = new Point(area.Left + area.Width / 2, area.Top + area.Height / 2);
        var items = menu.Items.OfType<ToolStripMenuItem>().ToArray();
        var commands = items.Select(item => new { item.Text, item.AccessibleName, role=item.AccessibilityObject.Role.ToString(), shortcut=(int)item.ShortcutKeys, display=item.ShortcutKeyDisplayString }).ToArray();
        Require(items.Length == 5 && menu.Items.Count == 7 && menu.Items[1] is ToolStripSeparator && menu.Items[5] is ToolStripSeparator, "Unexpected tray groups");
        string[] labels = ["Token Usage…", "Show Notch", "Settings…", "Check for Updates…", "Quit CodeRim"];
        Require(commands.Select(i => i.Text).SequenceEqual(labels) && items.All(x => x.AccessibilityObject.Name == x.Text), "Accessible command name mismatch");
        string? ImagePath(string name) => args.Length == 0 ? null : Path.Combine(args[0], name + ".png");
        using var smallIcon = notify.Icon!.ToBitmap();
        var iconPixels = Capture(smallIcon, ImagePath("icon"));
        var frames = new List<object>();
        foreach (var check in new[] { false, true })
        foreach (var enabled in new[] { false, true })
        {
            visible = check; updates = enabled;
            show(position); PumpUntil(() => menu.Visible, "Popup missing");
            Require(area.Contains(menu.Bounds) && items[1].Checked == check && items[3].Enabled == enabled, "Opened menu state incorrect");
            items[0].Select(); menu.Refresh();
            using var frame = new Bitmap(menu.Width, menu.Height);
            menu.DrawToBitmap(frame, new Rectangle(Point.Empty, frame.Size));
            var key = $"notch-{check}-updates-{enabled}";
            var pixels = Capture(frame, ImagePath(key));
            frames.Add(new {check, enabled, pixels, frame.Width, frame.Height, rows=items.Select(x => new{x.Bounds.X,x.Bounds.Y,x.Bounds.Width,x.Bounds.Height}).ToArray()});
            show(position); PumpUntil(() => !menu.Visible, "Second click did not close tray");
        }
        void ClickIcon(int buttonUp, bool opens)
        {
            if (!PostMessageW(shellId.Window, callback, (nint)shellId.Id, (nint)buttonUp))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            PumpUntil(() => menu.Visible == opens, $"Icon mouse message {buttonUp:X} missed its popup");
        }
        ClickIcon(0x202, true);  // WM_LBUTTONUP reaches the product's left-click callback.
        ClickIcon(0x202, false);
        ClickIcon(0x205, true);  // WM_RBUTTONUP opens the WinForms-owned context menu.
        Key(menu, Keys.Escape, () => !menu.Visible);
        var changeCount = 0;
        refresh();
        var priorGdi = GetGuiResources(process.Handle, 0);
        allocation = GC.GetAllocatedBytesForCurrentThread();
        var timer = Stopwatch.GetTimestamp();
        for (var i = 0; i < 128; i++)
        {
            var old = notify.Icon;
            refresh();
            if (!ReferenceEquals(old, notify.Icon)) changeCount++;
        }
        var refreshUs = Stopwatch.GetElapsedTime(timer).TotalMicroseconds / 128;
        var refreshBytes = (GC.GetAllocatedBytesForCurrentThread() - allocation) / 128;
        var afterGdi = GetGuiResources(process.Handle, 0);
        using var refreshed = notify.Icon!.ToBitmap();
        Require(iconPixels == Capture(refreshed, null), "Equal appearance changed icon pixels");
        visible = false; updates = false; state();
        items[3].PerformClick(); Require(records.Count == 0, "Disabled update executed");
        show(position); PumpUntil(() => menu.Visible, "Escape setup failed");
        ToolStripDropDownCloseReason? closed = null;
        menu.Closed += (_, e) => closed = e.CloseReason;
        Key(menu, Keys.Escape, () => !menu.Visible);
        Require(closed == ToolStripDropDownCloseReason.Keyboard, "Popup did not dismiss via keyboard");
        updates = true; state();
        // The native menu skips separators and tracks the selected accessible item.
        for (var target = 0; target < items.Length; target++)
        {
            show(position); PumpUntil(() => menu.Visible, "Keyboard setup failed");
            items[0].Select();
            for (var next = 1; next <= target; next++)
            {
                var item = items[next];
                Key(menu, Keys.Down, () => item.Selected);
            }
            var count = records.Count;
            Key(menu, Keys.Enter, () => records.Count == count + 1);
            PumpUntil(() => !menu.Visible, "Enter did not close the popup");
        }
        Require(records.SequenceEqual(new[] {"usage","notch","settings","updates","quit"}), "Wrong command order");
        Require(!notify.Visible && menu.IsDisposed, "Quit did not unregister/dispose the tray");
        tray.Dispose(); state(); refresh(); show(position);
        int removed = Shell_NotifyIconGetRect(in shellId, out _);
        bool modifiedAfterDispose = HasRegistration(shellId, "CodeRim");
        if (hasTaskbar && (removed == 0 || modifiedAfterDispose))
        {
            var timeout = Stopwatch.StartNew();
            PumpUntil(() => (removed = Shell_NotifyIconGetRect(in shellId, out _)) != 0
                && !(modifiedAfterDispose = HasRegistration(shellId, "CodeRim")) || timeout.ElapsedMilliseconds >= 2500,
                "Shell removal checks did not finish.");
        }
        var visibleControl = TopLevelShellControl();
        Console.WriteLine(JsonSerializer.Serialize(new {commands, frames, iconPixels, records, closedByKeyboard=true,
            disposed=menu.IsDisposed, iconClicks=3, hasTaskbar, shellRegistered=registered, shellRemoved=registered && removed != 0 && !modifiedAfterDispose,
            shellResult, removed, modified, modifiedAfterDispose, unknownIdAccepted, control, visibleControl, environment, bridgeBefore, bridgeAfter, changeCount, createUs, createBytes, refreshUs, refreshBytes, priorGdi, afterGdi}));
    }
}
