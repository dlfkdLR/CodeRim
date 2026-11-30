using System.Diagnostics;
using System.Reflection;
using System.Text.Json;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Automation.Peers;
using System.Windows.Automation.Provider;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;

internal static class ActivityTimelineProbe
{
    private const BindingFlags Instance = BindingFlags.Instance | BindingFlags.NonPublic;

    internal static void Run(FrameworkElement pane, Grid panel, nint window, string? imageDirectory)
    {
        var type = pane.GetType();
        var timeline = type.GetMethod("Timeline", Instance)!;
        var period = type.GetField("period", Instance)!;
        var selection = type.GetField("selectedBucket", Instance)!;
        var readings = (StackPanel)type.GetField("readings", Instance)!.GetValue(pane)!;
        var frames = new List<object>(); var selections = new List<object>(); var keyboard = new List<object>(); var bench = new List<object>();
        foreach (var (scenario, range, hour, minute) in new[] {
            ("midnight","today",0,0), ("half-hour","today",0,30), ("hours","today",19,45),
            ("seven","7d",12,37), ("thirty","30d",3,12), ("sparse","all",14,15)})
        {
            var local = new DateTime(2026,3,8,hour,minute,0,DateTimeKind.Unspecified);
            var through = new DateTimeOffset(local,TimeZoneInfo.Local.GetUtcOffset(local));
            var events = Enumerable.Range(0,36).Select(i => new UsageEvent("e"+i,
                range == "today" ? through.AddMinutes(-i*11) : through.AddDays(-i*(range=="all"?2:1)),
                new TokenUsage(10+i*900,4+i,18+i*4), i%8==0 ? "unknown-model" : "gpt-5")).ToArray();
            period.SetValue(pane,range);
            selection.SetValue(pane,null);
            readings.Children.Clear();
            timeline.Invoke(pane,[events,new CostSummary(1.25m,1,["unknown-model"]),through,DataQuality.Exact]);
            var charts=readings.Children.OfType<Grid>().Where(x => x.Children.OfType<Button>().Any()).ToArray();
            if (charts.Length != 2) throw new InvalidOperationException($"Expected token and cost charts in {scenario}, got {charts.Length}.");
            foreach (var chart in charts)
            {
                var buttons=chart.Children.OfType<Button>().ToArray();
                var mode = AutomationProperties.GetAutomationId(buttons[0]).Contains(".cost.") ? "cost" : "token";
                readings.Children.Remove(chart);
                chart.HorizontalAlignment=HorizontalAlignment.Left; chart.VerticalAlignment=VerticalAlignment.Top;
                panel.Children.Add(chart); Keyboard.Focus(panel);
                void Resize(double width)
                {
                    chart.Width=width;
                    panel.Measure(new Size(960,320)); panel.Arrange(new Rect(0,0,960,320)); panel.UpdateLayout();
                }
                Resize(600);
                Dispatcher.CurrentDispatcher.Invoke(() => {},DispatcherPriority.ApplicationIdle);
                var lines=chart.Children.OfType<Canvas>().SelectMany(c => c.Children.OfType<Line>()).ToArray();
                var labels=chart.Children.OfType<Grid>().SelectMany(g => g.Children.OfType<Canvas>()).SelectMany(c => c.Children.OfType<TextBlock>()).ToArray();
                if (lines.Length!=labels.Length || (scenario=="midnight")!=(lines.Length==0))
                    throw new InvalidOperationException($"Unexpected {scenario} axis cardinality {lines.Length}/{labels.Length}.");
                foreach(var width in new[]{600d,318.5,47d,777.25})
                {
                    Resize(width);
                    foreach(var dpi in new[]{96d,144d})
                    {
                        var name = imageDirectory!=null && (scenario=="hours" || scenario=="thirty") && width==318.5 && dpi==144 ? System.IO.Path.Combine(imageDirectory,scenario+"-"+mode+".png") : null;
                        var controls=buttons.Select(b => new { id=AutomationProperties.GetAutomationId(b),name=AutomationProperties.GetName(b),date=((DateTimeOffset)b.Tag).UtcTicks,b.Width,left=b.Margin.Left,fill=((Border)((Grid)b.Content).Children[0]).Margin.Left }).ToArray();
                        var ticks=labels.Select((t,i)=>new {line=lines[i].X1,x=Canvas.GetLeft(t),t.Width,t.Text,trim=t.TextTrimming.ToString()}).ToArray();
                        frames.Add(new {scenario,mode,width,dpi,pixels=Program.Capture(chart,dpi,name),controls,ticks});
                    }
                }
                var usable=buttons.Where(b=>b.ActualWidth>1).ToArray();
                var target=usable[usable.Length/2];
                var point=target.TranslatePoint(new Point(target.ActualWidth/2,target.ActualHeight/2),chart);
                var hit=chart.InputHitTest(point)as DependencyObject;
                while(hit!=null && hit is not Button)hit=VisualTreeHelper.GetParent(hit);
                if(!ReferenceEquals(hit,target) || !target.Focus())throw new InvalidOperationException($"Hit or focus failed for {scenario}/{mode}.");
                Resize(613.25);
                var retained=target.IsKeyboardFocused; if(!retained)throw new InvalidOperationException("Resize lost the selected interval's focus.");
                var item=new ButtonAutomationPeer(target);
                ((IInvokeProvider)item.GetPattern(PatternInterface.Invoke)!).Invoke();
                Dispatcher.CurrentDispatcher.Invoke(()=>{},DispatcherPriority.ApplicationIdle);
                var actual=(DateTimeOffset?)selection.GetValue(pane); var wanted=(DateTimeOffset)target.Tag;
                if(actual!=wanted)throw new InvalidOperationException("UI Automation did not select its interval.");
                selections.Add(new {scenario,mode,focused=true,retainedFocus=retained,selected=actual!.Value.UtcTicks,day=wanted.UtcTicks});
                var traversed = buttons.Length > 1 && buttons[1].ActualWidth > 1;
                if(traversed)
                {
                    if(!buttons[0].Focus())throw new InvalidOperationException("Could not start Tab traversal.");
                    Program.PressKey(window,0x09,()=>buttons[1].IsKeyboardFocused,"Tab to next timeline bucket");
                    target=buttons[1];
                }
                else if(!target.Focus())throw new InvalidOperationException("Could not focus the single visible interval.");
                selection.SetValue(pane,null); wanted=(DateTimeOffset)target.Tag;
                Program.PressKey(window,0x20,()=>(DateTimeOffset?)selection.GetValue(pane)==wanted,"Space to select timeline bucket");
                keyboard.Add(new {scenario,mode,traversed,retained=target.IsKeyboardFocused, before=(long?)null, selected=wanted.UtcTicks});
                var allocated=GC.GetAllocatedBytesForCurrentThread();var timer=Stopwatch.GetTimestamp();
                for(int i=0;i<60;i++) Resize(312.5+i%9*34.25);
                bench.Add(new {mode=scenario+"/"+mode,count=buttons.Length,ns=Stopwatch.GetElapsedTime(timer).TotalNanoseconds/60,bytes=(GC.GetAllocatedBytesForCurrentThread()-allocated)/60});
                panel.Children.Remove(chart);
            }
        }
        Console.WriteLine(JsonSerializer.Serialize(new {frames,selections,keyboard,bench}));
    }
}
