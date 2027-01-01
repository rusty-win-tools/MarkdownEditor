using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.UI.Text;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly TextBox headingFilter = new() { PlaceholderText = "Filter headings", MaxLength = 256 };
    private readonly Border outlineTable = new() { Style = StyleFor("Card") };
    private readonly Border outlineEmpty = new();
    private readonly List<(string Name, int Level, int Line, int Start)> headings = [];
    private string? outlineError;

    private FrameworkElement OutlinePage()
    {
        AutomationProperties.SetName(headingFilter, "Filter headings");
        headingFilter.TextChanged += (_, _) => ShowOutline();
        headingFilter.KeyDown += (_, e) =>
        {
            if (e.Key != Windows.System.VirtualKey.Escape) return;
            headingFilter.Text = "";
            e.Handled = true;
        };
        outline.ItemContainerStyle = StyleFor("ResultItem");
        outlineInfo.VerticalAlignment = VerticalAlignment.Center;
        var header = RustyUi.Inset(OutlineRow("Level", "Heading", "Line"));
        header.Padding = new Thickness(12, 7, 14, 7);
        outlineTable.Child = Layout(1, header, outline);
        return Layout(1, RustyUi.Pair(headingFilter, outlineInfo, 540, .8),
            new Grid { Children = { outlineTable, outlineEmpty } });
    }

    private static Grid OutlineRow(string level, string name, string line, int depth = 0)
    {
        var heading = RustyUi.Cell(name, muted: depth == 0);
        if (depth is 1 or 2) heading.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
        heading.Margin = new Thickness(Math.Max(0, depth - 1) * 14, 0, 0, 0);
        return RustyUi.Cells((RustyUi.Cell(level, muted: true), .75), (heading, 5),
            (RustyUi.Cell(line, numeric: true, muted: true), .8));
    }

    private void ShowOutline()
    {
        if (hostIndex != 1) return;
        outline.Items.Clear();
        string filter = headingFilter.Text.Trim();
        foreach (var heading in headings)
        {
            if (!heading.Name.Contains(filter, StringComparison.CurrentCultureIgnoreCase)) continue;
            var item = new ListViewItem
            {
                Tag = heading.Start,
                Content = OutlineRow($"H{heading.Level}", heading.Name, $"{heading.Line:N0}", heading.Level)
            };
            AutomationProperties.SetName(item, $"Heading {heading.Level}, {heading.Name}, line {heading.Line}");
            outline.Items.Add(item);
        }
        int shown = outline.Items.Count;
        headingFilter.IsEnabled = headings.Count > 0;
        outlineTable.Visibility = ShowIf(shown != 0);
        outlineEmpty.Visibility = ShowIf(shown == 0);
        outlineInfo.Text = shown == 0 ? FileName : $"{shown:N0} of {headings.Count:N0}  ·  Choose a heading to jump to its source.";
        ToolTipService.SetToolTip(outlineInfo, path ?? FileName);
        if (shown != 0) return;
        outlineEmpty.Child = outlineError != null
            ? RustyUi.Empty("\uE7BA", "Outline unavailable", outlineError)
            : headings.Count == 0
                ? RustyUi.Empty("\uE8FD", "No headings yet", "Use Format in the editor or start a line with # followed by a space.")
                : RustyUi.Empty("\uE721", "No matching headings", "Clear the filter with Esc or try a different phrase.");
    }

    private void EmptyPreview()
    {
        reader.Children.Clear();
        var prompt = RustyUi.Empty("\uE70F", "Start with a heading",
            "Type # and a space or use Format. This preview shows images as alt text and never loads links automatically.");
        prompt.Style = StyleFor("Inset");
        reader.Children.Add(prompt);
        words.Text = "0 words";
        ShowOutline();
    }

    private async Task RefreshAsync()
    {
        debounce.Stop();
        long version = revision;
        var page = await CallAsync(new { op = "render", text = SourceText });
        if (version != revision) return;
        headings.Clear();
        outlineError = null;
        reader.Children.Clear();
        if (page.TryGetProperty("unavailable", out var reason))
        {
            outlineError = reason.ToString();
            words.Text = "Source only";
            reader.Children.Add(RustyUi.Empty("\uE7BA", "Preview unavailable", outlineError));
            ShowOutline();
            return;
        }
        var blocks = page.GetProperty("blocks");
        if (blocks.GetArrayLength() == 0) { EmptyPreview(); return; }
        foreach (var heading in page.GetProperty("headings").EnumerateArray())
        {
            headings.Add((heading.GetProperty("name").ToString(), heading.GetProperty("level").GetInt32(),
                heading.GetProperty("line").GetInt32(), heading.GetProperty("start").GetInt32()));
        }
        int count = page.GetProperty("words").GetInt32();
        words.Text = $"{count:N0} {(count == 1 ? "word" : "words")}  ·  {headings.Count:N0} {(headings.Count == 1 ? "heading" : "headings")}";
        ShowOutline();
        var links = page.GetProperty("links");
        int next = 0;
        var more = new Button();
        void Append()
        {
            int end = Math.Min(next + 200, blocks.GetArrayLength());
            while (next < end) reader.Children.Add(BlockView(blocks[next++], links));
            if (next < blocks.GetArrayLength())
            {
                more.Content = $"Show more  ·  {blocks.GetArrayLength() - next:N0} blocks left";
                reader.Children.Add(more);
            }
        }
        more.Click += (_, _) => { reader.Children.Remove(more); Append(); };
        Append();
    }

    private FrameworkElement BlockView(JsonElement block, JsonElement links)
    {
        FrameworkElement child;
        if (block.TryGetProperty("rule", out _))
            child = new Border
            {
                Style = StyleFor("Card"), Padding = new Thickness(0), CornerRadius = new CornerRadius(0),
                BorderThickness = new Thickness(0, 1, 0, 0)
            };
        else if (block.TryGetProperty("rows", out var rows))
            child = Table(rows, block.GetProperty("align"), links);
        else
        {
            var text = SpanText(block.GetProperty("spans"), links);
            string marker = block.GetProperty("marker").ToString();
            if (marker != "") text.Inlines.Insert(0, new Run { Text = marker + "  " });
            if (block.TryGetProperty("heading", out var heading))
            {
                text.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
                text.FontSize = heading.GetInt32() switch { 1 => 24, 2 => 21, 3 => 19, _ => 17 };
                text.Margin = new Thickness(0, 8, 0, 2);
            }
            if (block.TryGetProperty("code", out var code))
            {
                text.FontFamily = new FontFamily("Consolas");
                text.FontSize = 14;
                var copy = IconButton("\uE8C8", "Copy code");
                copy.Click += async (_, _) => await GuardAsync(() =>
                {
                    var data = new DataPackage();
                    data.SetText(string.Concat(block.GetProperty("spans").EnumerateArray().Select(s => s.GetProperty("text").ToString())));
                    Clipboard.SetContent(data);
                    Notify("Code copied.", InfoBarSeverity.Success);
                    return Task.CompletedTask;
                });
                var language = RustyUi.Cell(code.ToString().Length == 0 ? "Code" : code.ToString(), muted: true);
                child = RustyUi.Inset(new StackPanel { Spacing = 4, Children =
                {
                    Row(new FontIcon { Glyph = "\uE943", FontSize = 14 }, language, copy), text
                } });
            }
            else child = text;
        }
        int depth = Math.Clamp(block.GetProperty("depth").GetInt32() - 1, 0, 5);
        bool quote = block.GetProperty("quote").GetBoolean();
        if (depth == 0 && !quote) return child;
        return new Border
        {
            Style = StyleFor("Card"), Background = null, CornerRadius = new CornerRadius(0),
            Child = child, Margin = new Thickness(depth * 14, 0, 0, 0), Padding = new Thickness(quote ? 10 : 0, 0, 0, 0),
            BorderThickness = new Thickness(quote ? 3 : 0, 0, 0, 0)
        };
    }

    private TextBlock SpanText(JsonElement spans, JsonElement links)
    {
        var text = new TextBlock { IsTextSelectionEnabled = true, TextWrapping = TextWrapping.Wrap, FontSize = 16 };
        foreach (var span in spans.EnumerateArray())
        {
            var run = new Run { Text = span.GetProperty("text").ToString() };
            if (span.GetProperty("bold").GetBoolean()) run.FontWeight = Microsoft.UI.Text.FontWeights.Bold;
            if (span.GetProperty("italic").GetBoolean()) run.FontStyle = FontStyle.Italic;
            if (span.GetProperty("strike").GetBoolean()) run.TextDecorations = TextDecorations.Strikethrough;
            if (span.GetProperty("code").GetBoolean()) run.FontFamily = new FontFamily("Consolas");
            if (span.GetProperty("link").ValueKind == JsonValueKind.Number)
            {
                string url = links[span.GetProperty("link").GetInt32()].ToString();
                var link = new Hyperlink();
                link.Inlines.Add(run);
                link.Click += async (_, _) => await GuardAsync(() => ReviewLinkAsync(url));
                text.Inlines.Add(link);
            }
            else text.Inlines.Add(run);
        }
        return text;
    }

    private async Task ReviewLinkAsync(string address)
    {
        if (busy || hostDialog || hostCheckingClose) return;
        if (!Uri.TryCreate(address, UriKind.Absolute, out var url) || url.Scheme is not ("https" or "http")
            || string.IsNullOrEmpty(url.Host) || url.UserInfo.Length != 0)
            throw new InvalidOperationException("Only HTTP and HTTPS links without credentials can be opened.");
        var details = new StackPanel { Spacing = 12 };
        details.Children.Add(new TextBlock
        {
            Text = "Opening this link leaves the editor and can contact a website. Check the address first.",
            TextWrapping = TextWrapping.Wrap
        });
        details.Children.Add(RustyUi.Inset(new ScrollViewer { MaxHeight = 200, Content = new TextBlock
            { Text = url.AbsoluteUri, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true } }));
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = "Review web link", Content = details,
            PrimaryButtonText = "Copy address", SecondaryButtonText = "Open in browser",
            CloseButtonText = "Cancel", DefaultButton = ContentDialogButton.Close
        };
        hostDialog = true;
        ContentDialogResult answer;
        try { answer = await dialog.ShowAsync(); }
        finally { hostDialog = false; }
        if (answer == ContentDialogResult.Primary)
        {
            var data = new DataPackage();
            data.SetText(url.AbsoluteUri);
            Clipboard.SetContent(data);
            Notify("Link copied.", InfoBarSeverity.Success);
        }
        else if (answer == ContentDialogResult.Secondary && !await Windows.System.Launcher.LaunchUriAsync(url))
            Notify("No browser could open this address.", InfoBarSeverity.Warning);
    }

    private FrameworkElement Table(JsonElement rows, JsonElement align, JsonElement links)
    {
        int columns = align.GetArrayLength();
        if (columns * rows.GetArrayLength() > 800)
        {
            string lines = string.Join("\n", rows.EnumerateArray().Select(row => string.Join("  |  ",
                row.EnumerateArray().Select(cell => string.Concat(cell.EnumerateArray().Select(s => s.GetProperty("text").ToString()))))));
            return new TextBlock { Text = lines, FontFamily = new FontFamily("Consolas"), TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        }
        var grid = new Grid { RowSpacing = 2 };
        for (int c = 0; c < columns; c++) grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto, MinWidth = 72 });
        var header = new Border { Style = StyleFor("Inset"), Padding = new Thickness(0) };
        Grid.SetColumnSpan(header, Math.Max(columns, 1));
        grid.Children.Add(header);
        int r = 0;
        foreach (var row in rows.EnumerateArray())
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            for (int c = 0; c < row.GetArrayLength(); c++)
            {
                var cell = SpanText(row[c], links);
                cell.MaxWidth = 300;
                cell.FontSize = 14;
                cell.Margin = new Thickness(10, 6, 10, 6);
                cell.TextAlignment = align[c].ToString() switch
                {
                    "Right" => TextAlignment.Right, "Center" => TextAlignment.Center, _ => TextAlignment.Left
                };
                if (cell.TextAlignment == TextAlignment.Right) Typography.SetNumeralAlignment(cell, FontNumeralAlignment.Tabular);
                if (r == 0) cell.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
                Grid.SetRow(cell, r);
                Grid.SetColumn(cell, c);
                grid.Children.Add(cell);
            }
            r++;
        }
        return new ScrollViewer
        {
            Content = grid, HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollMode = ScrollMode.Enabled, VerticalScrollMode = ScrollMode.Disabled
        };
    }
}
