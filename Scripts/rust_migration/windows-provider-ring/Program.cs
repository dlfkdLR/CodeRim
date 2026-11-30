using System.Diagnostics;
using System.Globalization;
using System.Reflection;
using System.Security.Cryptography;
using System.Text.Json;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;
using System.Windows.Media.Imaging;
using CodeRim.Core.Domain;
using CodeRim.Windows.Services;

internal static class Program
{
    private static readonly Type Ring = typeof(CodeRim.Windows.App).Assembly.GetType("CodeRim.Windows.Views.ProviderRing", true)!;
    private static readonly PropertyInfo Reading = Ring.GetProperty("Reading")!, Settings = Ring.GetProperty("Settings")!;
    private static readonly PropertyInfo Active = Ring.GetProperty("Active")!, Waiting = Ring.GetProperty("Waiting")!;
    private static readonly MethodInfo Accessible = Ring.GetMethod("AccessibleReading", BindingFlags.Instance | BindingFlags.NonPublic)!;
    private static readonly DependencyProperty Rotation = (DependencyProperty)Ring.GetField("RotationProperty", BindingFlags.NonPublic | BindingFlags.Static)!.GetValue(null)!;
    private static readonly MethodInfo Render = Ring.GetMethod("OnRender", BindingFlags.Instance | BindingFlags.NonPublic)!;

    [STAThread]
    private static void Main(string[] args)
    {
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        _ = new Application();
        var sourceGlyph = Application.GetResourceStream(new Uri("pack://application:,,,/Assets/ProviderLogos/OpenAI.svg"));
        if (sourceGlyph is null) throw new InvalidOperationException("Missing reference provider glyph in the probe resources.");
        sourceGlyph.Stream.Dispose();
        var ring = (FrameworkElement)Activator.CreateInstance(Ring)!;
        Settings.SetValue(ring, AppSettings.Default with { ReduceMotion = true });
        using var window = new HwndSource(new HwndSourceParameters("CodeRim ring comparison")
            { Width = 44, Height = 76, WindowStyle = unchecked((int)0x80000000) });
        window.RootVisual = ring;
        ring.Measure(new Size(44, 76)); ring.Arrange(new Rect(0, 0, 44, 76));
        Dispatcher.CurrentDispatcher.Invoke(() => { }, DispatcherPriority.ApplicationIdle);
        if (PresentationSource.FromVisual(ring) is null) throw new InvalidOperationException("Ring is not mounted.");
        var results = new List<object>();
        foreach (var theme in new[] { "Usage", "Fixed", "Ocean", "Sunset", "Spectrum", "unrecognized" })
        foreach (var used in new double?[] { null, 0, 0.25, 12.5, 50, 99.99, 100, 150 })
        foreach (var state in new[] { 0, 1, 2, 3 })
        {
            var mode = theme switch { "Usage" => RingColorMode.Usage, "Fixed" => RingColorMode.Fixed, _ => RingColorMode.Gradient };
            Settings.SetValue(ring, AppSettings.Default with { RingColor = mode, Gradient = theme,
                ShowRemaining = state == 3, ReduceMotion = true, AnimateGradient = true });
            Reading.SetValue(ring, new ProviderReading("codex", state == 1 ? ReadingState.Stale : ReadingState.Ready,
                [new("weekly", "Weekly", used, UsedCount: used.HasValue ? null : 73)], DateTimeOffset.UtcNow));
            Waiting.SetValue(ring, state == 2); Active.SetValue(ring, state > 0);
            ring.SetCurrentValue(Rotation, state * 33d);
            ring.Measure(new Size(44, 76)); ring.Arrange(new Rect(0, 0, 44, 76));
            ring.UpdateLayout();
            var label = (string)Accessible.Invoke(ring, null)!;
            foreach (var scale in new[] { 1d, 1.5, 2d })
            {
                var width = (int)(44 * scale); var height = (int)(76 * scale);
                var bitmap = new RenderTargetBitmap(width, height, 96 * scale, 96 * scale, PixelFormats.Pbgra32);
                bitmap.Render(ring);
                var pixels = new byte[width * height * 4];
                bitmap.CopyPixels(pixels, width * 4, 0);
                results.Add(new { theme, used, state, scale, label, rgba = Convert.ToHexString(SHA256.HashData(pixels)) });
                var mismatch = args.Length == 2 && int.Parse(args[1], CultureInfo.InvariantCulture) == results.Count - 1;
                if (mismatch || args.Length == 1 && scale == 2 && (theme, used, state) is ("Fixed", 12.5, 2) or ("Ocean", 99.99, 1) or ("Spectrum", 50, 3))
                {
                    var png = new PngBitmapEncoder(); png.Frames.Add(BitmapFrame.Create(bitmap));
                    using var target = System.IO.File.Create(System.IO.Path.Combine(args[0], mismatch ? "mismatch.png" : theme + ".png"));
                    png.Save(target);
                    if (mismatch)
                    {
                        System.IO.File.WriteAllBytes(System.IO.Path.Combine(args[0], "mismatch.pbgra"), pixels);
                        return;
                    }
                }
            }
        }
        var samples = new Dictionary<string, object>();
        foreach (var mode in new[] { RingColorMode.Fixed, RingColorMode.Gradient })
        foreach (var percent in new[] { 5d, 55d, 100d })
        {
            Settings.SetValue(ring, AppSettings.Default with { RingColor = mode, Gradient = "Spectrum", ReduceMotion = true, ShowRemaining = false });
            Reading.SetValue(ring, new ProviderReading("codex", ReadingState.Ready, [new("weekly", "Weekly", percent)], DateTimeOffset.UtcNow));
            var draw = Render.CreateDelegate<Action<DrawingContext>>(ring);
            var visual = new DrawingVisual();
            for (var i = 0; i < 10; i++) { using var dc = visual.RenderOpen(); draw(dc); }
            var allocated = GC.GetAllocatedBytesForCurrentThread();
            long start = Stopwatch.GetTimestamp();
            for (var i = 0; i < 100; i++) { using var dc = visual.RenderOpen(); draw(dc); }
            var elapsed = Stopwatch.GetElapsedTime(start);
            samples.Add($"{mode}/{percent}", new { ns = elapsed.TotalNanoseconds / 100,
                bytes = (GC.GetAllocatedBytesForCurrentThread() - allocated) / 100 });
        }
        Console.WriteLine(JsonSerializer.Serialize(new { results, samples }));
    }
}
