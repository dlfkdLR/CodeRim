using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using Windows.Graphics.Capture;
using Windows.Graphics.DirectX;
using Windows.Graphics.Imaging;
using Windows.Storage.Streams;

namespace CodeRim.WindowCapture;

internal static class Program
{
    private static async Task<int> Main(string[] args)
    {
        if (Environment.GetEnvironmentVariable("GITHUB_ACTIONS") != "true" || args.Length is not (2 or 3 or 4) ||
            !int.TryParse(args[0], out int pid)) return 2;
        NativeCapture.SetProcessDpiAwarenessContext(-4); // PER_MONITOR_AWARE_V2, before reading geometry.
        string directory = Path.GetFullPath(args[1]), prefix = Path.Combine(directory, "account-compositor");
        using var process = Process.GetProcessById(pid);
        _ = process.SafeHandle; // Keep the installed fixture's process identity alive for the entire rendezvous.
        string installed = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Programs", "CodeRim", "CodeRim.exe");
        bool held = args.Length == 4;
        if (held && (args[3], Path.GetFileName(directory)) is not
            (("--hold-session-list", "windows-analytics-session-list-end") or ("--hold-session-detail", "session-detail-dense"))) return 2;
        if (args.Length >= 3)
        {
            if (args[2] is not ("release" or "candidate")) return 2;
            installed = Path.Combine(Environment.GetEnvironmentVariable("RUNNER_TEMP") ?? throw new InvalidOperationException(),
                "coderim-controlled-source", args[2], "app", "CodeRim.exe");
        }
        if (!string.Equals(process.MainModule?.FileName, installed, StringComparison.OrdinalIgnoreCase)) return 3;
        object result;
        try
        {
            var limit = Stopwatch.StartNew();
            while (!File.Exists(prefix + ".ready") && !process.HasExited && limit.Elapsed < TimeSpan.FromSeconds(155))
                await Task.Delay(50);
            if (!File.Exists(prefix + ".ready"))
                result = new { status = "fixture-not-reached", processExited = process.HasExited };
            else
            {
                using var offer = JsonDocument.Parse(File.ReadAllBytes(prefix + ".ready"));
                nint hwnd = (nint)offer.RootElement.GetProperty("hwnd").GetInt64();
                if (offer.RootElement.GetProperty("pid").GetInt32() != pid || !NativeCapture.Owned(hwnd, pid)) return 4;
                bool raised = offer.RootElement.TryGetProperty("raised", out var value) && value.GetBoolean();
                result = await Probe(hwnd, process, directory, prefix, args.Length >= 3, raised);
            }
        }
        catch (Exception ex) when (ex is COMException or UnauthorizedAccessException or NotSupportedException or TimeoutException)
        {
            result = new { status = "compositor-unavailable", error = ex.GetType().Name, hr = ex.HResult };
        }
        finally { if (!held) File.WriteAllText(prefix + ".done", ""); }
        File.WriteAllText(prefix + ".json", JsonSerializer.Serialize(result));
        return 0;
    }

    private static async Task<object> Probe(nint hwnd, Process process, string directory, string prefix, bool sourceComparison, bool raised)
    {
        if (!GraphicsCaptureSession.IsSupported()) return new { status = "compositor-unsupported" };
        var geometry = NativeCapture.Bounds(hwnd);
        var item = NativeCapture.Item(hwnd);
        using var device = NativeCapture.Device();
        using var pool = Direct3D11CaptureFramePool.CreateFreeThreaded(device, DirectXPixelFormat.B8G8R8A8UIntNormalized, 1, item.Size);
        using var session = pool.CreateCaptureSession(item);
        session.IsCursorCaptureEnabled = false;
        var available = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        pool.FrameArrived += (_, _) => available.TrySetResult();
        session.StartCapture();
        await available.Task.WaitAsync(TimeSpan.FromSeconds(4));
        using var frame = pool.TryGetNextFrame();
        var frameReceivedAt = DateTimeOffset.UtcNow;
        if (frame is null) return new { status = "compositor-no-frame" };
        using var bitmap = await SoftwareBitmap.CreateCopyFromSurfaceAsync(frame.Surface, BitmapAlphaMode.Premultiplied);
        if (process.HasExited || !NativeCapture.Owned(hwnd, process.Id) || NativeCapture.Bounds(hwnd) != geometry ||
            !File.Exists(prefix + ".ready")) return new { status = "compositor-window-changed" };
        int width = frame.ContentSize.Width, height = frame.ContentSize.Height;
        if (bitmap.PixelWidth != width || bitmap.PixelHeight != height || bitmap.BitmapPixelFormat != BitmapPixelFormat.Bgra8)
            return new { status = "compositor-surface-size-or-format-changed", width, height };
        var candidates = new[] { geometry.Window, geometry.Extended }.Distinct()
            .Where(r => r.Width == width && r.Height == height).ToArray();
        var client = Rectangle.Intersect(geometry.Client, System.Windows.Forms.SystemInformation.VirtualScreen);
        if (candidates.Length != 1 || !candidates[0].Contains(client) || client.Width <= 0 || client.Height <= 0)
            return new { status = "compositor-unmapped-frame", width, height, client, geometry.Window, geometry.Extended };
        var data = new byte[checked(width * height * 4)];
        var buffer = new global::Windows.Storage.Streams.Buffer((uint)data.Length);
        bitmap.CopyToBuffer(buffer);
        using (var reader = DataReader.FromBuffer(buffer)) reader.ReadBytes(data);
        int left = client.Left - candidates[0].Left, top = client.Top - candidates[0].Top;
        var pixels = new byte[checked(client.Width * client.Height * 4)];
        for (int y = 0; y < client.Height; y++)
            Array.Copy(data, ((y + top) * width + left) * 4, pixels, y * client.Width * 4, client.Width * 4);
        string ownedPath = Path.Combine(directory, "windows-account-history-overview.screen.hwnd.png");
        var independent = Compare(pixels, client.Size, ownedPath, width, height);
        // A source comparison uses only pixels supplied by the validated HWND's WGC item.
        // Keep this temporary surface outside the artifacts, never the physical screen copy.
        if (sourceComparison)
            File.WriteAllBytes(Path.Combine(directory, "owned-frame.bgra"), pixels);
        // Finish WGC before reading the controlled desktop so its highlight cannot change the fixture.
        session.Dispose();
        object backing = bitmap.BitmapAlphaMode == BitmapAlphaMode.Ignore
            ? new { status = "compositor-alpha-unavailable" }
            : OwnedBackdrop.Compare(hwnd, process.Id, client, pixels, bitmap.BitmapAlphaMode == BitmapAlphaMode.Straight,
                sourceComparison && Path.GetFileName(directory) is ("session-detail-dense" or "windows-analytics-session-list-end"));
        // Sample the verified app PID while it still holds the captured window.
        object fixtureProcess;
        try
        {
            process.Refresh();
            fixtureProcess = new { pid = process.Id, cpuTicks100ns = process.TotalProcessorTime.Ticks,
                workingSetBytes = process.WorkingSet64, peakWorkingSetBytes = process.PeakWorkingSet64 };
        }
        catch (Exception ex) when (ex is System.ComponentModel.Win32Exception or InvalidOperationException or NotSupportedException)
        {
            fixtureProcess = new { pid = process.Id, error = ex.GetType().Name };
        }
        return new { status = "compositor-owned-frame", client.X, client.Y, client.Width, client.Height,
            fullClient = client == geometry.Client, fixtureRaised = raised, frameReceivedAt, independent, backing, fixtureProcess };
    }

    private static object Compare(byte[] pixels, Size size, string ownedPath, int frameWidth, int frameHeight)
    {
        int nonOpaque = 0;
        bool varied = false;
        for (int i = 0; i < pixels.Length; i += 4)
        {
            if (pixels[i + 3] != 255) nonOpaque++;
            if (!pixels.AsSpan(i, 3).SequenceEqual(pixels.AsSpan(0, 3))) varied = true;
        }
        int? mismatches = null;
        if (File.Exists(ownedPath))
        {
            using var png = new Bitmap(ownedPath);
            if (png.Size == size)
            {
                var area = new Rectangle(Point.Empty, size);
                var locked = png.LockBits(area, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
                try
                {
                    var row = new byte[size.Width * 4];
                    int different = 0;
                    for (int y = 0; y < size.Height; y++)
                    {
                        Marshal.Copy(locked.Scan0 + y * locked.Stride, row, 0, row.Length);
                        for (int i = 0; i < row.Length; i += 4)
                            if (!row.AsSpan(i, 3).SequenceEqual(pixels.AsSpan(y * row.Length + i, 3))) different++;
                    }
                    mismatches = different;
                }
                finally { png.UnlockBits(locked); }
            }
        }
        return new { status = "compositor-owned-frame", method = "GraphicsCaptureItem.CreateForWindow",
            frameWidth, frameHeight, width = size.Width, height = size.Height, nonOpaque, varied, differentFromOwnedPrintWindow = mismatches,
            exactOpaqueOwnedMatch = mismatches == 0 && varied && nonOpaque == 0,
            bgraSha256 = Convert.ToHexStringLower(SHA256.HashData(pixels)) };
    }
}
