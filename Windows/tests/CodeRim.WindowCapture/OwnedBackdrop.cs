using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Security.Cryptography;

[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.System32)]

namespace CodeRim.WindowCapture;

// Only for hosted or explicitly isolated fixtures. Never retain physical pixels. All source pixels are composed on the
// test's own opaque background and every sampled screen point must belong to one of these two windows.
internal static class OwnedBackdrop
{
    private static readonly Color BackColor = Color.FromArgb(31, 101, 179);
    private static readonly WindowProc Procedure = DefWindowProcW;

    internal static bool InputActive(nint source, Process process) =>
        Environment.UserInteractive && !System.Windows.Forms.SystemInformation.TerminalServerSession &&
        WTSGetActiveConsoleSessionId() == process.SessionId &&
        NativeCapture.Owned(source, process.Id) && DesktopReceivesInput(source) == true &&
        IsWindowVisible(source) && !IsIconic(source) && (GetWindowLongW(source, -20) & 8 /* WS_EX_TOPMOST */) == 0;

    internal static object Compare(nint source, int pid, Rectangle client, byte[] frame, bool straightAlpha,
        bool traceOverlap, Func<bool>? valid)
    {
        int localOwner = valid == null ? 0 : pid;
        var top = Samples(source, 0, client, localOwner);
        if (top != 9)
        {
            // Distinguish foreground occlusion on this runner from tray diagnostics
            // collected on another machine. Never read a pixel on this failure path.
            var foreground = GetForegroundWindow();
            int? foregroundSamples = valid == null && foreground != 0 && foreground != source ? Samples(foreground, 0, client) : null;
            return new { status = "fixture-not-visible", initiallyOwned = top,
                fixtureVisible = IsWindowVisible(source), fixtureMinimized = IsIconic(source),
                fixtureForeground = foreground == source, foregroundPresent = foreground != 0,
                otherForegroundSamples = foreground == GetForegroundWindow() ? foregroundSamples : null,
                fixtureDesktopReceivesInput = DesktopReceivesInput(source), interactive = Environment.UserInteractive,
                remoteSession = System.Windows.Forms.SystemInformation.TerminalServerSession };
        }
        nint instance = GetModuleHandleW(null);
        nint brush = CreateSolidBrush((uint)(BackColor.R | BackColor.G << 8 | BackColor.B << 16));
        if (brush == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
        var windowClass = new WindowClass
        {
            procedure = Marshal.GetFunctionPointerForDelegate(Procedure), instance = instance, brush = brush,
            name = "CodeRim.CompositorFixtureBackdrop"
        };
        ushort atom = RegisterClassW(ref windowClass);
        nint backing = 0;
        try
        {
            if (atom == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
            var area = Rectangle.Inflate(client, 16, 16);
            backing = CreateWindowExW(0x08000080 /* NOACTIVATE | TOOLWINDOW */, windowClass.name, "", 0x80000000 /* POPUP */,
                area.X, area.Y, area.Width, area.Height, 0, 0, instance, 0);
            if (backing == 0 || !NativeCapture.Owned(backing, Environment.ProcessId))
                throw new InvalidOperationException("Unable to own the fixture background.");
            if (valid != null && !valid()) return new { status = "controlled-fixture-changed" };
            if (!SetWindowPos(backing, source, area.X, area.Y, area.Width, area.Height, 0x50 /* SHOWWINDOW | NOACTIVATE */))
                throw new Win32Exception(Marshal.GetLastWin32Error());
            UpdateWindow(backing);
            Marshal.ThrowExceptionForHR(DwmFlush());
            bool StableDesktop() => valid == null ||
                (NativeCapture.Owned(backing, Environment.ProcessId) && DesktopReceivesInput(backing) == true &&
                 NativeCapture.Bounds(source).Client == client && Unobstructed(source, backing, client) && valid());
            var before = Ownership(source, backing, client, localOwner);
            if (!before.Complete || !NativeCapture.Owned(source, pid) || (valid != null && before.Target == 0))
                return new { status = "controlled-ownership-incomplete-before", before };
            using var physical = new Bitmap(client.Width, client.Height, PixelFormat.Format32bppArgb);
            using (var g = Graphics.FromImage(physical))
            {
                if (!StableDesktop()) return new { status = "controlled-ownership-incomplete-before", before };
                g.CopyFromScreen(client.Location, Point.Empty, client.Size, CopyPixelOperation.SourceCopy);
            }
            var screenReadAt = DateTimeOffset.UtcNow;
            bool sameDesktop = StableDesktop();
            var after = Ownership(source, backing, client, localOwner);
            if (!after.Complete || !NativeCapture.Owned(source, pid) || !sameDesktop ||
                (valid != null && (after.Target == 0 || !valid())))
                return new { status = "controlled-ownership-incomplete-after", before, after };
            int different = 0, transparent = 0, partial = 0;
            int left = client.Width, topRow = client.Height, right = -1, bottom = -1;
            using var digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            var surface = physical.LockBits(new Rectangle(Point.Empty, client.Size), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            try
            {
                var row = new byte[client.Width * 4];
                var bgr = new byte[client.Width * 3];
                for (int y = 0; y < client.Height; y++)
                {
                    Marshal.Copy(surface.Scan0 + y * surface.Stride, row, 0, row.Length);
                    for (int i = 0; i < row.Length; i += 4)
                    {
                        int k = y * row.Length + i, alpha = frame[k + 3];
                        int dest = i / 4 * 3;
                        bgr[dest] = row[i]; bgr[dest + 1] = row[i + 1]; bgr[dest + 2] = row[i + 2];
                        if (alpha == 0) transparent++;
                        else if (alpha < 255) partial++;
                        if (Blend(frame[k], BackColor.B, alpha, straightAlpha) != row[i] ||
                            Blend(frame[k + 1], BackColor.G, alpha, straightAlpha) != row[i + 1] ||
                            Blend(frame[k + 2], BackColor.R, alpha, straightAlpha) != row[i + 2])
                        {
                            different++;
                            left = Math.Min(left, i / 4);
                            right = Math.Max(right, i / 4);
                            topRow = Math.Min(topRow, y);
                            bottom = y;
                        }
                    }
                    digest.AppendData(bgr);
                }
            }
            finally { physical.UnlockBits(surface); }
            var differentBounds = different == 0 ? null : new { x = left, y = topRow, width = right - left + 1, height = bottom - topRow + 1 };
            var overlap = traceOverlap && different != 0
                ? DescribeOverlap(source, pid, client, Rectangle.FromLTRB(left, topRow, right + 1, bottom + 1))
                : null;
            return new { status = "controlled-frame-compared", before, after, screenReadAt, different, differentBounds, overlap, transparent, partial,
                total = frame.Length / 4, backingRgb = new[] { BackColor.R, BackColor.G, BackColor.B }.Select(v => (int)v),
                exact = different == 0, straightAlpha,
                physicalBgrSha256 = Convert.ToHexStringLower(digest.GetHashAndReset()) };
        }
        finally
        {
            if (backing != 0) DestroyWindow(backing);
            if (atom != 0) UnregisterClassW(windowClass.name, instance);
            DeleteObject(brush);
        }
    }

    // A transparent overlay may be skipped by WindowFromPoint. For a physical machine
    // also reject an unknown or overlapping visible window above our backdrop.
    private static bool Unobstructed(nint source, nint backing, Rectangle client)
    {
        bool found = false;
        var above = GetWindow(backing, 3 /* GW_HWNDPREV */);
        for (int count = 0; above != 0 && count < 128; count++, above = GetWindow(above, 3))
        {
            if (above == source) found = true;
            else if (IsWindowVisible(above) && !IsIconic(above) &&
                     (NativeCapture.FrameBounds(above) is not { } bounds || bounds.IntersectsWith(client)))
                return false;
        }
        return found && above == 0;
    }

    // Hit testing ignores some transparent windows. Record geometry immediately after
    // a dense mismatch. A rectangle alone does not establish which window drew a pixel.
    private static object DescribeOverlap(nint source, int pid, Rectangle client, Rectangle difference)
    {
        var area = difference;
        area.Offset(client.Location);
        var windows = new List<object>();
        var visited = new HashSet<nint>();
        var above = GetWindow(source, 3 /* GW_HWNDPREV */);
        while (above != 0 && above != source && visited.Count < 128 && visited.Add(above))
        {
            if (IsWindowVisible(above) && !IsIconic(above) && NativeCapture.FrameBounds(above) is { Width: > 0, Height: > 0 } bounds &&
                bounds.IntersectsWith(area))
            {
                var clipped = Rectangle.Intersect(bounds, client);
                var thread = GetWindowThreadProcessId(above, out var owner);
                var ownerRole = thread == 0 ? "unknown" : owner == pid ? "fixture" : owner == Environment.ProcessId ? "probe" : "other";
                int style = GetWindowLongW(above, -20 /* GWL_EXSTYLE */);
                bool? cloaked = ReadCloaked(above, 14 /* DWMWA_CLOAKED */, out int value, sizeof(int)) >= 0 ? value != 0 : null;
                windows.Add(new { ownerRole,
                    x = clipped.X - client.X, y = clipped.Y - client.Y, width = clipped.Width, height = clipped.Height,
                    topmost = (style & 0x8) != 0, layered = (style & 0x80000) != 0,
                    transparentStyle = (style & 0x20) != 0, cloaked });
            }
            above = GetWindow(above, 3);
        }
        bool? pointerInDifference = GetCursorPos(out var pointer) ? area.Contains(pointer) : null;
        return new { observedAt = DateTimeOffset.UtcNow, sourceStillOwned = NativeCapture.Owned(source, pid),
            reachedTop = above == 0, pointerInDifference, windows };
    }

    private static int Blend(int foreground, int background, int alpha, bool straight) => straight
        ? (foreground * alpha + background * (255 - alpha) + 127) / 255
        : Math.Min(255, foreground + (background * (255 - alpha) + 127) / 255);

    private static bool? DesktopReceivesInput(nint fixture)
    {
        var thread = GetWindowThreadProcessId(fixture, out _);
        var desktop = thread == 0 ? 0 : GetThreadDesktop(thread);
        return desktop != 0 && GetUserObjectInformationW(desktop, 6 /* UOI_IO */, out int input, sizeof(int), out _)
            ? input != 0 : null;
    }

    private static int Samples(nint target, nint backing, Rectangle area, int localOwner = 0)
    {
        int count = 0;
        for (int i = 1; i <= 5; i += 2)
        for (int j = 1; j <= 5; j += 2)
            if (OwnerAt(target, backing, new(area.X + area.Width * i / 6, area.Y + area.Height * j / 6), localOwner) != 0) count++;
        return count;
    }

    private readonly record struct Coverage(int Target, int Backing, bool Complete);
    private static Coverage Ownership(nint source, nint backing, Rectangle area, int localOwner)
    {
        int targetCount = 0, backingCount = 0;
        for (int y = area.Top; y < area.Bottom; y++)
        for (int x = area.Left; x < area.Right; x++)
        {
            int owner = OwnerAt(source, backing, new(x, y), localOwner);
            if (owner == 0) return new(targetCount, backingCount, false);
            if (owner == 1) targetCount++; else backingCount++;
        }
        return new(targetCount, backingCount, true);
    }

    private static int OwnerAt(nint source, nint backing, Point point, int localOwner)
    {
        nint hwnd = WindowFromPoint(point);
        if (hwnd == 0) return 0;
        if (hwnd != source && hwnd != backing)
        {
            if (localOwner != 0 && !NativeCapture.Owned(hwnd, localOwner)) return 0;
            hwnd = GetAncestor(hwnd, 2);
        }
        return hwnd == source ? 1 : hwnd != 0 && hwnd == backing ? 2 : 0;
    }

    [UnmanagedFunctionPointer(CallingConvention.Winapi)]
    private delegate nint WindowProc(nint hwnd, uint msg, nint wParam, nint lParam);
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    private struct WindowClass
    {
        internal uint style;
        internal nint procedure;
        internal int classExtra, windowExtra;
        internal nint instance, icon, cursor, brush;
        internal string? menu;
        internal string name;
    }

    [DllImport("kernel32.dll", ExactSpelling = true)] private static extern uint WTSGetActiveConsoleSessionId();
    [DllImport("user32.dll", ExactSpelling = true)] private static extern nint DefWindowProcW(nint w, uint msg, nint wp, nint lp);
    [DllImport("user32.dll", ExactSpelling = true, SetLastError = true)] private static extern ushort RegisterClassW(ref WindowClass cls);
    [DllImport("user32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)] private static extern bool UnregisterClassW(string name, nint instance);
    [DllImport("user32.dll", ExactSpelling = true, CharSet = CharSet.Unicode, SetLastError = true)] private static extern nint CreateWindowExW(uint ex, string cls, string name, uint style, int x, int y, int width, int height, nint parent, nint menu, nint instance, nint data);
    [DllImport("user32.dll", SetLastError = true)] private static extern bool SetWindowPos(nint target, nint after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] private static extern bool DestroyWindow(nint hwnd);
    [DllImport("user32.dll")] private static extern bool UpdateWindow(nint hwnd);
    [DllImport("user32.dll", ExactSpelling = true)] private static extern nint GetWindow(nint hwnd, uint command);
    [DllImport("user32.dll", ExactSpelling = true)] private static extern int GetWindowLongW(nint hwnd, int index);
    [DllImport("user32.dll", ExactSpelling = true)] private static extern bool GetCursorPos(out Point point);
    [DllImport("dwmapi.dll", EntryPoint = "DwmGetWindowAttribute", ExactSpelling = true)]
    private static extern int ReadCloaked(nint hwnd, uint attribute, out int value, int size);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(nint hwnd);
    [DllImport("user32.dll")] private static extern bool IsIconic(nint hwnd);
    [DllImport("user32.dll")] private static extern nint GetForegroundWindow();
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(nint hwnd, out uint process);
    [DllImport("user32.dll")] private static extern nint GetThreadDesktop(uint thread);
    [DllImport("user32.dll", ExactSpelling = true)] private static extern bool GetUserObjectInformationW(
        nint handle, int index, out int value, int length, out int requiredLength);
    [DllImport("user32.dll")] private static extern nint WindowFromPoint(Point point);
    [DllImport("user32.dll")] private static extern nint GetAncestor(nint hwnd, uint flag);
    [DllImport("dwmapi.dll")] private static extern int DwmFlush();
    [DllImport("gdi32.dll")] private static extern nint CreateSolidBrush(uint color);
    [DllImport("gdi32.dll")] private static extern bool DeleteObject(nint obj);
    [DllImport("kernel32.dll", ExactSpelling = true, CharSet = CharSet.Unicode)] private static extern nint GetModuleHandleW(string? name);
}
