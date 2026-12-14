using System.Globalization;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Media;
using System.Windows.Shapes;
using CodeRim.Core.Domain;
using CodeRim.Core.Services;
using CodeRim.Windows.Services;

namespace CodeRim.Windows.Views;

internal sealed partial class UsagePane
{
    private static readonly string[] SettingsSeriesColors = ["#FF9F0A", "#30D158", "#FF375F", "#64D2FF", "#FFD60A"];
    private Brush SettingsSeriesColor(int index) => index == 0 ? (Brush)FindResource("AccentBrush")
        : Ui.Brush(SettingsSeriesColors[(index - 1) % SettingsSeriesColors.Length]);

    // Like categorical chart symbols on Mac, the range-stable series order
    // keeps each model's shape consistent even on days when its usage is zero.
    private static readonly Geometry[] SettingsModelSymbolPaths =
    [
        FrozenSettingsSymbol("M0,4 L2,0 L4,4 Z"),
        FrozenSettingsSymbol("M0,2 L2,0 L4,2 L2,4 Z"),
        FrozenSettingsSymbol("M1.5,0 L2.5,0 L2.5,1.5 L4,1.5 L4,2.5 L2.5,2.5 L2.5,4 L1.5,4 L1.5,2.5 L0,2.5 L0,1.5 L1.5,1.5 Z"),
        FrozenSettingsSymbol("M0,1 L1,0 L2,1 L3,0 L4,1 L3,2 L4,3 L3,4 L2,3 L1,4 L0,3 L1,2 Z")
    ];
    private static Geometry FrozenSettingsSymbol(string data)
    {
        var geometry = Geometry.Parse(data); geometry.Freeze(); return geometry;
    }
    private static Shape SettingsSeriesSymbol(int index, Brush color)
    {
        var kind = index % 6;
        Shape symbol = kind switch
        {
            0 => new Ellipse(),
            1 => new Rectangle(),
            _ => new System.Windows.Shapes.Path { Data = SettingsModelSymbolPaths[kind - 2], Stretch = Stretch.Fill }
        };
        symbol.Width = symbol.Height = 4; symbol.Fill = color; symbol.IsHitTestVisible = false;
        return symbol;
    }

    private Grid SettingsUsageChart(SettingsUsageSnapshot snapshot, SettingsUsageGrouping grouping, bool line)
    {
        var project = SettingsUsageAnalytics.CreateSeriesProjection(snapshot, grouping, settings.Current.ShowCachedInput);
        var dayCount = snapshot.Days.Count;
        // The range determines the columns even when the first day has no usage.
        // Project each day once and keep the projection out of the resize callbacks.
        var first = project(dayCount == 0 ? null : snapshot.Days[0]);
        var seriesCount = first.Count;
        var cellCount = checked(dayCount * seriesCount);
        // The chart owns a snapshot for subsequent WPF resizes. Bound the temporary input to 2 KiB of stack.
        Span<long> tokens = cellCount <= 256 ? stackalloc long[cellCount] : new long[cellCount];
        var cell = 0;
        var chart = new Grid { Height = line ? 160 : 190, Margin = new Thickness(0, 18, 0, 0) };
        chart.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(48) }); chart.ColumnDefinitions.Add(new ColumnDefinition());
        chart.RowDefinitions.Add(new RowDefinition()); chart.RowDefinitions.Add(new RowDefinition { Height = new GridLength(18) });
        AutomationProperties.SetName(chart, line ? "Daily tokens by model" : "Daily token usage");
        var plot = new Canvas { ClipToBounds = true, IsHitTestVisible = false }; Grid.SetColumn(plot, 1); chart.Children.Add(plot);
        var yAxis = new Canvas { IsHitTestVisible = false }; chart.Children.Add(yAxis);
        var xAxis = new Canvas { IsHitTestVisible = false, ClipToBounds = true }; Grid.SetColumn(xAxis, 1); Grid.SetRow(xAxis, 1); chart.Children.Add(xAxis);
        var dayLabels = dayCount > 1
            ? AnalyticsDateText.FormatDates(snapshot.Days, AnalyticsDateStyle.Day, static day => day.Start) : null;
        var marks = new List<(Button Button, StackPanel? Stack, DateTimeOffset Start)>(dayCount);
        for (var i = 0; i < dayCount; i++)
        {
            var day = snapshot.Days[i];
            var start = day.Start;
            var values = i == 0 ? first : project(day);
            var columns = values.Count;
            for (var column = 0; column < columns; column++)
                tokens[cell++] = values[column].Tokens;
            var label = (dayLabels?[i] ?? AnalyticsDateText.Format(start, AnalyticsDateStyle.Day)) + ": "
                + day.Usage.TotalTokens.ToString("N0", CultureInfo.CurrentCulture) + " tokens, "
                + string.Join(", ", values.Select(value => value.Title + ": " + value.Tokens.ToString("N0", CultureInfo.CurrentCulture) + " tokens"));
            var button = Ui.Button("", () => { settingsSelectedDate = start; Update(); });
            button.Template = ChartBarTemplate(); Motion.SetFeedback(button, false);
            button.Background = Brushes.Transparent; button.BorderThickness = new Thickness(0); button.Margin = new Thickness(0); button.Padding = new Thickness(0);
            button.MinWidth = button.MinHeight = 0; button.HorizontalAlignment = HorizontalAlignment.Left; button.VerticalAlignment = VerticalAlignment.Stretch;
            button.HorizontalContentAlignment = HorizontalAlignment.Stretch; button.VerticalContentAlignment = VerticalAlignment.Stretch;
            button.Cursor = System.Windows.Input.Cursors.Arrow; button.Tag = start;
            var content = new Grid(); StackPanel? stack = null;
            if (!line)
            {
                stack = new StackPanel { VerticalAlignment = VerticalAlignment.Bottom, HorizontalAlignment = HorizontalAlignment.Center, IsHitTestVisible = false };
                for (var index = values.Count - 1; index >= 0; index--)
                    stack.Children.Add(new Border { Background = SettingsSeriesColor(index), CornerRadius = new CornerRadius(2), Tag = (double)values[index].Tokens });
                content.Children.Add(stack);
            }
            button.Content = content; button.ToolTip = label; AutomationProperties.SetName(button, label);
            AutomationProperties.SetAutomationId(button, (line ? "settings.usage.modelBucket." : "settings.usage.bucket.") + start.ToUnixTimeSeconds());
            timelineButtons[AutomationProperties.GetAutomationId(button)] = button;
            Grid.SetColumn(button, 1); chart.Children.Add(button); marks.Add((button, stack, start));
        }
        var layout = new WindowsSettingsChart(tokens[..cell], dayCount, seriesCount, line);
        var axes = new List<(Line Gridline, TextBlock Label)>();
        var dates = new List<(int Day, TextBlock Label)>();
        var polylines = new List<Polyline>();
        var symbols = new List<Shape>();
        var interval = snapshot.Range == AnalyticsRange.SevenDays ? 3 : 10;
        var initialized = false;

        void CreateVisuals()
        {
            foreach (var _ in layout.Ticks)
            {
                var gridline = new Line { StrokeThickness = 1, Opacity = .25 };
                gridline.SetResourceReference(Shape.StrokeProperty, "DividerBrush");
                plot.Children.Add(gridline);
                var text = Ui.Text("", 11, "#A6A6AA");
                text.Margin = new Thickness(0); text.Width = 42; text.TextWrapping = TextWrapping.NoWrap;
                text.TextTrimming = TextTrimming.CharacterEllipsis; yAxis.Children.Add(text);
                axes.Add((gridline, text));
            }
            for (var i = 0; i < marks.Count; i += interval)
            {
                var date = Ui.Text("", 11, "#A6A6AA");
                date.Margin = new Thickness(0); date.TextWrapping = TextWrapping.NoWrap;
                date.TextTrimming = TextTrimming.CharacterEllipsis; xAxis.Children.Add(date);
                dates.Add((i, date));
            }
            if (line)
            {
                for (var index = 0; index < seriesCount; index++)
                {
                    var color = SettingsSeriesColor(index);
                    var path = new Polyline { Stroke = color, StrokeThickness = 2 };
                    if (index == 0) path.SetResourceReference(Shape.StrokeProperty, "AccentBrush");
                    for (var i = 0; i < dayCount; i++)
                    {
                        path.Points.Add(new Point());
                        var symbol = SettingsSeriesSymbol(index, color);
                        if (index == 0) symbol.SetResourceReference(Shape.FillProperty, "AccentBrush");
                        symbols.Add(symbol); plot.Children.Add(symbol);
                    }
                    polylines.Add(path); plot.Children.Add(path);
                }
            }
            initialized = true;
        }

        void Draw()
        {
            var width = Math.Max(0, plot.ActualWidth);
            layout.Resize(width, Math.Max(0, plot.ActualHeight));
            if (!initialized) CreateVisuals();
            for (var i = 0; i < axes.Count; i++)
            {
                var tick = layout.Ticks[i]; var (gridline, label) = axes[i];
                gridline.X2 = width; gridline.Y1 = gridline.Y2 = tick.Y;
                var count = tick.Value >= long.MaxValue ? long.MaxValue : (long)Math.Max(0, tick.Value);
                label.Text = TokenFormatter.Format(count, settings.Current.NumberStyle);
                Canvas.SetTop(label, tick.LabelTop);
            }
            for (var i = 0; i < marks.Count; i++)
            {
                marks[i].Button.Width = layout.Measurement.Slot;
                marks[i].Button.Margin = new Thickness(layout.Days[i].Left, 0, 0, 0);
                if (marks[i].Stack is not { } stack) continue;
                stack.Width = layout.Measurement.BarWidth;
                for (var j = 0; j < stack.Children.Count; j++)
                    ((Border)stack.Children[j]).Height = layout.Cell(i, stack.Children.Count - j - 1);
            }
            // Re-read the culture and time zone on every draw, including after a resize.
            var axisLabels = dates.Count > 1
                ? AnalyticsDateText.FormatDates(dates, AnalyticsDateStyle.AxisDay, item => marks[item.Day].Start) : null;
            for (var i = 0; i < dates.Count; i++)
            {
                var (day, label) = dates[i];
                label.Text = axisLabels?[i] ?? AnalyticsDateText.Format(marks[day].Start, AnalyticsDateStyle.AxisDay);
                label.MaxWidth = double.PositiveInfinity;
                label.Measure(new Size(double.PositiveInfinity, double.PositiveInfinity));
                label.MaxWidth = width;
                var labelWidth = Math.Min(width, label.DesiredSize.Width);
                Canvas.SetLeft(label, Math.Clamp(layout.Days[day].Center - labelWidth / 2, 0, Math.Max(0, width - labelWidth)));
            }
            for (var index = 0; index < polylines.Count; index++)
            {
                for (var i = 0; i < dayCount; i++)
                {
                    var x = layout.Days[i].Center; var y = layout.Cell(i, index);
                    polylines[index].Points[i] = new Point(x, y);
                    var symbol = symbols[index * dayCount + i];
                    Canvas.SetLeft(symbol, x - 2); Canvas.SetTop(symbol, y - 2);
                }
            }
        }
        plot.SizeChanged += (_, _) => Draw(); chart.Loaded += (_, _) => Draw();
        return chart;
    }
}
