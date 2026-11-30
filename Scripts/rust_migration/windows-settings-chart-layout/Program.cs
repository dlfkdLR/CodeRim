using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;
using System.Windows.Threading;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;

internal static class Program
{
    private const BindingFlags Instance = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Instance;
    private static readonly Assembly Product = typeof(CodeRim.Windows.App).Assembly;
    private static Type TypeOf(string name) => Product.GetType("CodeRim.Windows." + name, true)!;

    [DllImport("user32.dll", ExactSpelling = true, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool PostMessageW(nint window, uint message, nint wParam, nint lParam);

    [DllImport("user32.dll", ExactSpelling = true)]
    private static extern uint MapVirtualKeyW(uint code, uint mapType);

    // Dispatch a normal Win32 key pair only to this test's WPF window.
    internal static void PressKey(nint window, uint key, Func<bool> observed, string action)
    {
        uint keyDown = 1 | (MapVirtualKeyW(key, 0) << 16);
        if (!PostMessageW(window, 0x100, (nint)key, (nint)keyDown) ||
            !PostMessageW(window, 0x101, (nint)key, unchecked((nint)(int)(keyDown | 0xc0000000))))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());

        var dispatcher = Dispatcher.CurrentDispatcher;
        var timeout = Stopwatch.StartNew();
        while (!observed() && timeout.Elapsed < TimeSpan.FromSeconds(3))
        {
            var frame = new DispatcherFrame();
            var timer = new DispatcherTimer(DispatcherPriority.Background, dispatcher)
            {
                Interval = TimeSpan.FromMilliseconds(10)
            };
            timer.Tick += (_, _) => { timer.Stop(); frame.Continue = false; };
            timer.Start();
            Dispatcher.PushFrame(frame);
        }
        if (!observed())
            throw new InvalidOperationException($"{action} failed, focused control {Keyboard.FocusedElement}, modifiers {Keyboard.Modifiers}");
    }

    private static object Create(Type type, params object?[] inputs)
    {
        var constructor = type.GetConstructors(Instance).Single(c => c.GetParameters().Length >= inputs.Length);
        var args = constructor.GetParameters().Select((p, i) => i < inputs.Length ? inputs[i] : p.DefaultValue).ToArray();
        return constructor.Invoke(args);
    }

    private static SettingsUsageSnapshot Snapshot(int count)
    {
        var start = new DateTimeOffset(2026, 1, 3, 0, 0, 0, TimeSpan.Zero);
        TokenUsage Usage(int day, int model) => new((day * 93L + model * 11) * (model + 1), day * 17L, model * 9L + day * 3L);
        var days = Enumerable.Range(0, count).Select(i => new SettingsUsageDay(start.AddDays(i), start.AddDays(i + 1),
            Usage(i, 4), Enumerable.Range(0, 7).Select(m => new SettingsUsageModel("m" + m, "Model " + m, Usage(i,m))).ToArray())).ToArray();
        var models = Enumerable.Range(0, 7).Select(m => new SettingsUsageModel("m" + m, "Model " + m, Usage(count,m))).ToArray();
        return new(count == 7 ? AnalyticsRange.SevenDays : AnalyticsRange.ThirtyDays, start.AddDays(count),
            Usage(count, 5), DataQuality.Exact, days, models, []);
    }

    internal static string Capture(Grid chart, double dpi, string? filename)
    {
        var width = Math.Max(1, (int)Math.Ceiling(chart.ActualWidth * dpi / 96));
        var height = Math.Max(1, (int)Math.Ceiling(chart.ActualHeight * dpi / 96));
        var bitmap = new RenderTargetBitmap(width, height, dpi, dpi, PixelFormats.Pbgra32);
        bitmap.Render(chart);
        var pixels = new byte[width * height * 4]; bitmap.CopyPixels(pixels, width * 4, 0);
        if (filename != null)
        {
            var png = new PngBitmapEncoder(); png.Frames.Add(BitmapFrame.Create(bitmap));
            using var file = File.Create(filename); png.Save(file);
        }
        return Convert.ToHexString(SHA256.HashData(pixels));
    }

    [STAThread]
    private static void Main(string[] args)
    {
        CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;
        Environment.SetEnvironmentVariable("CODERIM_DATA_DIR", args[0]);
        var application = new CodeRim.Windows.ChartProbeApplication(); application.InitializeComponent();
        var apply = TypeOf("Views.SettingsTheme").GetMethod("Apply", BindingFlags.NonPublic | BindingFlags.Static)!;
        apply.Invoke(null, [true, false]);
        var timeline = args.Contains("--timeline");
        var settings = new AppSettingsStore();
        settings.Save(settings.Current with { ReduceMotion = true });
        if (timeline) settings.Save(settings.Current with { CostEstimatesEnabled = true });
        var vault = Create(TypeOf("Services.CredentialVault"));
        using var store = (IDisposable)Create(TypeOf("ViewModels.DashboardStore"), settings, vault, true);
        var paneType = TypeOf("Views.UsagePane");
        var pane = (FrameworkElement)Create(paneType, store, settings, "codex", (Action<string?>)(_ => {}));
        var build = paneType.GetMethod("SettingsUsageChart", Instance)!;
        var selectedDate = paneType.GetField("settingsSelectedDate", Instance)!;
        var panel = new Grid { Focusable = true };
        var window = new Window
        {
            Title = "Synthetic Settings chart", Content = panel,
            Width = 960, Height = 320, WindowStyle = WindowStyle.None,
            ShowInTaskbar = false, ShowActivated = true
        };
        window.Show();
        window.Activate();
        var handle = new WindowInteropHelper(window).Handle;
        if (timeline)
        {
            ActivityTimelineProbe.Run(pane, panel, handle, args.Skip(1).FirstOrDefault(a => a != "--timeline"));
            return;
        }
        var frames = new List<object>(); var selections = new List<object>(); var bench = new List<object>();
        var keyboard = new List<object>();
        int image = 0;
        foreach (var count in new[] {7,30})
        foreach (var mode in new[] {"stack-token","stack-model","line-model"})
        {
            Keyboard.Focus(panel);
            var snapshot = Snapshot(count);
            var chart = (Grid)build.Invoke(pane,[snapshot, mode == "stack-token" ? SettingsUsageGrouping.TokenType : SettingsUsageGrouping.Model, mode == "line-model"])!;
            chart.HorizontalAlignment = HorizontalAlignment.Left; chart.VerticalAlignment = VerticalAlignment.Top;
            panel.Children.Add(chart);
            void Resize(double w)
            {
                chart.Width = w;
                panel.Measure(new Size(960,320)); panel.Arrange(new Rect(0,0,960,320));
                panel.UpdateLayout(); chart.UpdateLayout();
            }
            Resize(600);
            Dispatcher.CurrentDispatcher.Invoke(() => {}, DispatcherPriority.ApplicationIdle);
            var buttons = chart.Children.OfType<Button>().ToArray();
            if (buttons.Length != count) throw new InvalidOperationException("Missing day buttons.");
            foreach (var width in new[] {600d, 318.5, 47d, 777.25, 600d})
            {
                Resize(width);
                foreach (var dpi in new[] {96d,144d})
                {
                    var file = args.Length > 1 && count==30 && width==318.5 && dpi==144 ? Path.Combine(args[1],mode+".png") : null;
                    var pixels = Capture(chart,dpi,file);
                    var controls = buttons.Select(b => new {id=AutomationProperties.GetAutomationId(b),name=AutomationProperties.GetName(b),hint=b.ToolTip?.ToString(),b.Width, left=b.Margin.Left}).ToArray();
                    frames.Add(new {mode,count,width,dpi,pixels,name=AutomationProperties.GetName(chart),controls}); image++;
                }
            }
            foreach (var i in new[] {0,count/2,count-1})
            {
                var button = buttons[i];
                var location = button.TranslatePoint(new Point(button.ActualWidth / 2, button.ActualHeight / 2), chart);
                var hit = chart.InputHitTest(location) as DependencyObject;
                while(hit != null && hit is not Button) hit=VisualTreeHelper.GetParent(hit);
                if (!ReferenceEquals(hit,button)) throw new InvalidOperationException("Day hit target differs: "+i);
                var focused = button.Focus(); Resize(612.5);
                var retainedFocus = button.IsKeyboardFocused; Resize(600);
                if (!focused || !retainedFocus || !ReferenceEquals(button, Keyboard.FocusedElement))
                    throw new InvalidOperationException($"Day {i} focus failed for {mode}/{count}, active {window.IsActive}, focusable {button.Focusable}, tab stop {button.IsTabStop}, actual {Keyboard.FocusedElement}");
                var peer = new ButtonAutomationPeer(button);
                ((IInvokeProvider)peer.GetPattern(PatternInterface.Invoke)!).Invoke();
                Dispatcher.CurrentDispatcher.Invoke(() => {}, DispatcherPriority.ApplicationIdle);
                selections.Add(new {mode,count,i,focused,retainedFocus,hit=ReferenceEquals(hit,button),selected=((DateTimeOffset?)selectedDate.GetValue(pane))?.UtcTicks,day=snapshot.Days[i].Start.UtcTicks});
            }
            var firstDay = buttons[0];
            var nextDay = buttons[1];
            if (!firstDay.IsTabStop || !nextDay.IsTabStop || !firstDay.Focus() || !firstDay.IsKeyboardFocused)
                throw new InvalidOperationException($"Could not begin Tab navigation for {mode}/{count}.");
            PressKey(handle, 0x09, () => nextDay.IsKeyboardFocused, $"Tab to second day in {mode}/{count}");
            Resize(612.5);
            var retained = nextDay.IsKeyboardFocused && ReferenceEquals(Keyboard.FocusedElement, nextDay);
            if (!retained) throw new InvalidOperationException($"Resizing lost keyboard focus in {mode}/{count}.");
            var before = (DateTimeOffset?)selectedDate.GetValue(pane);
            var target = snapshot.Days[1].Start;
            if (before == target) throw new InvalidOperationException("Expected a different date before keyboard activation.");
            PressKey(handle, 0x20, () => (DateTimeOffset?)selectedDate.GetValue(pane) == target, $"Space to select second day in {mode}/{count}");
            keyboard.Add(new {mode, count, focus=AutomationProperties.GetAutomationId(nextDay), retained, selected=target.UtcTicks, before=before?.UtcTicks});
            Resize(600);
            var plot = chart.Children.OfType<Canvas>().First();
            var first = plot.Children[0];
            var allocated = GC.GetAllocatedBytesForCurrentThread(); var timer=Stopwatch.GetTimestamp();
            for(var i=0;i<60;i++) Resize(370 + i % 7 * 19.25);
            var ns=Stopwatch.GetElapsedTime(timer).TotalNanoseconds/60;
            bench.Add(new {mode,count,ns,bytes=(GC.GetAllocatedBytesForCurrentThread()-allocated)/60,retained=ReferenceEquals(first,plot.Children[0])});
            panel.Children.Clear();
        }
        Console.WriteLine(JsonSerializer.Serialize(new{frames,selections,keyboard,bench,image}));
    }
}
