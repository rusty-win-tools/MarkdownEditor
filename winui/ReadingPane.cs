using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.UI.Text;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private void EmptyPreview()
    {
        reader.Children.Clear();
        reader.Children.Add(Heading("Live preview"));
        reader.Children.Add(new TextBlock
        {
            Text = "Write a heading with # or use the Format menu. Images appear as alt text. Links are never loaded automatically.",
            TextWrapping = TextWrapping.Wrap
        });
        words.Text = "0 words";
        outlineInfo.Text = "Add headings to navigate this document.";
    }

    private async Task RefreshAsync()
    {
        debounce.Stop();
        long version = revision;
        var page = await CallAsync(new { op = "render", text = SourceText });
        if (version != revision) return;
        outline.Items.Clear();
        reader.Children.Clear();
        if (page.TryGetProperty("unavailable", out var reason))
        {
            outlineInfo.Text = "Outline unavailable for this document.";
            words.Text = "Source only";
            reader.Children.Add(new TextBlock { Text = reason.ToString(), TextWrapping = TextWrapping.Wrap });
            return;
        }
        var blocks = page.GetProperty("blocks");
        if (blocks.GetArrayLength() == 0) { EmptyPreview(); return; }
        foreach (var heading in page.GetProperty("headings").EnumerateArray())
        {
            int level = heading.GetProperty("level").GetInt32();
            var name = Label(heading.GetProperty("name").ToString());
            name.Margin = new Thickness((level - 1) * 18, 8, 0, 8);
            outline.Items.Add(new ListViewItem
            {
                Tag = heading.GetProperty("start").GetInt32(), HorizontalContentAlignment = HorizontalAlignment.Stretch,
                Content = Row(Caption($"H{level}"), name, Caption($"Line {heading.GetProperty("line")}"))
            });
        }
        words.Text = $"{page.GetProperty("words")} words  ·  {outline.Items.Count} headings";
        outlineInfo.Text = outline.Items.Count == 0 ? "Add a heading to navigate this document." : "Choose a heading to jump to its source.";
        var links = page.GetProperty("links");
        int next = 0;
        var more = new Button { Content = "Show more paragraphs" };
        void Append()
        {
            int end = Math.Min(next + 200, blocks.GetArrayLength());
            while (next < end) reader.Children.Add(BlockView(blocks[next++], links));
            if (next < blocks.GetArrayLength()) reader.Children.Add(more);
        }
        more.Click += (_, _) => { reader.Children.Remove(more); Append(); };
        Append();
    }

    private FrameworkElement BlockView(JsonElement block, JsonElement links)
    {
        FrameworkElement child;
        if (block.TryGetProperty("rule", out _))
            child = new Border { Height = 1, Background = (Brush)Application.Current.Resources["DividerStrokeColorDefaultBrush"] };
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
                text.FontSize = heading.GetInt32() switch { 1 => 28, 2 => 24, 3 => 21, _ => 18 };
                text.Margin = new Thickness(0, 8, 0, 2);
            }
            if (block.TryGetProperty("code", out var code))
            {
                text.FontFamily = new FontFamily("Consolas");
                text.FontSize = 14;
                var box = new StackPanel { Spacing = 6 };
                if (code.ToString().Length > 0) box.Children.Add(Caption(code.ToString()));
                box.Children.Add(text);
                child = Card(box);
            }
            else child = text;
        }
        int depth = Math.Clamp(block.GetProperty("depth").GetInt32() - 1, 0, 5);
        bool quote = block.GetProperty("quote").GetBoolean();
        if (depth == 0 && !quote) return child;
        return new Border
        {
            Child = child, Margin = new Thickness(depth * 14, 0, 0, 0), Padding = new Thickness(quote ? 10 : 0, 0, 0, 0),
            BorderThickness = new Thickness(quote ? 3 : 0, 0, 0, 0),
            BorderBrush = (Brush)Application.Current.Resources["PreviewAccent"]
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
        details.Children.Add(new ScrollViewer { MaxHeight = 200, Content = new TextBlock
            { Text = url.AbsoluteUri, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true } });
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
        var grid = new Grid { ColumnSpacing = 16, RowSpacing = 8 };
        for (int c = 0; c < columns; c++) grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        int r = 0;
        foreach (var row in rows.EnumerateArray())
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            for (int c = 0; c < row.GetArrayLength(); c++)
            {
                var cell = SpanText(row[c], links);
                cell.MaxWidth = 300;
                cell.TextAlignment = align[c].ToString() switch
                {
                    "Right" => TextAlignment.Right, "Center" => TextAlignment.Center, _ => TextAlignment.Left
                };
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
