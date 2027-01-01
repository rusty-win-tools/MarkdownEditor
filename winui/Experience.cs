using System.Text;
using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly TextBox source = new()
    {
        AcceptsReturn = true, PlaceholderText = "Start typing Markdown…",
        TextWrapping = TextWrapping.Wrap, FontFamily = new FontFamily("Consolas"), FontSize = 16,
        VerticalAlignment = VerticalAlignment.Stretch, VerticalContentAlignment = VerticalAlignment.Top,
        Padding = new Thickness(14)
    };
    private readonly TextBlock file = Label("Untitled.md");
    private readonly TextBlock details = Caption("UTF-8  ·  LF");
    private readonly TextBlock words = Caption("");
    private readonly TextBlock outlineInfo = Caption("");
    private readonly ListView outline = new() { IsItemClickEnabled = true, SelectionMode = ListViewSelectionMode.None };
    private readonly ComboBox view = new() { MinWidth = 110 };
    private readonly StackPanel reader = new() { Spacing = 12, MaxWidth = 820, Padding = new Thickness(2, 2, 12, 12) };
    private readonly DispatcherTimer debounce = new() { Interval = TimeSpan.FromMilliseconds(300) };
    private readonly TextBox query = new() { PlaceholderText = "Find in source", MaxLength = 256 };
    private readonly TextBox replacement = new() { PlaceholderText = "Replace with", MaxLength = 1024 };
    private readonly CheckBox matchCase = new() { Content = "Match case" };
    private readonly TextBlock hits = Caption("");
    private readonly StackPanel finder = new() { Spacing = 6, Visibility = Visibility.Collapsed };
    private string? path;
    private string original = "", encoding = "UTF-8  ·  LF";
    private bool busy, loading;
    private long revision;
    private bool Dirty => SourceText != original;
    private string SourceText => Normalize(source.Text);
    private string FileName => path == null ? "Untitled.md" : Path.GetFileName(path);
    private static string Normalize(string text) => text.Replace("\r\n", "\n").Replace('\r', '\n');

    private static Grid Layout(int fill, params FrameworkElement[] elements)
    {
        var grid = new Grid { RowSpacing = 10 };
        for (int i = 0; i < elements.Length; i++)
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = i == fill ? new GridLength(1, GridUnitType.Star) : GridLength.Auto });
            Grid.SetRow(elements[i], i);
            grid.Children.Add(elements[i]);
        }
        return grid;
    }

    private Button Menu(string text, params (string Name, Func<Task> Run)[] actions)
    {
        var menu = new MenuFlyout();
        foreach (var action in actions)
        {
            var item = new MenuFlyoutItem { Text = action.Name };
            item.Click += async (_, _) => await GuardAsync(() => LockedAsync(action.Run));
            menu.Items.Add(item);
        }
        return new Button { Content = text, Flyout = menu };
    }

    private Button Tool(string glyph, string name, Func<Task> run)
    {
        var button = IconButton(glyph, name);
        button.Click += async (_, _) => await GuardAsync(() => LockedAsync(run));
        return button;
    }

    private void BuildPages()
    {
        AutomationProperties.SetName(source, "Markdown source");
        AutomationProperties.SetName(view, "Editor view");
        ToolTipService.SetToolTip(view, "Cycle views (F6) or toggle preview (Ctrl+P)");
        AutomationProperties.SetName(query, "Find in source");
        AutomationProperties.SetName(replacement, "Replacement text");
        AutomationProperties.SetName(outline, "Document headings");
        ScrollViewer.SetVerticalScrollBarVisibility(source, ScrollBarVisibility.Auto);
        ReceivePathsAsync = OpenInputsAsync;
        Root.AllowDrop = true;
        Root.DragOver += (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            e.AcceptedOperation = busy || hostDialog || hostCheckingClose ? DataPackageOperation.None : DataPackageOperation.Copy;
            e.DragUIOverride.Caption = "Open one Markdown or text file";
        };
        Root.Drop += async (_, e) =>
        {
            if (!e.DataView.Contains(StandardDataFormats.StorageItems)) return;
            e.Handled = true;
            if (busy || hostDialog || hostCheckingClose) return;
            var deferral = e.GetDeferral();
            string[]? paths = null;
            try { await GuardAsync(async () => paths = (await e.DataView.GetStorageItemsAsync()).Select(f => f.Path).ToArray()); }
            finally { deferral.Complete(); }
            if (paths != null) await GuardAsync(async () =>
            {
                if (paths.Length != 1 || !LocalInputPaths(paths))
                    throw new InvalidOperationException("Drop one Markdown or text file from a local drive.");
                if (await ConfirmAsync("Open this document?", paths[0], "Open")) await OpenInputsAsync(paths);
            });
        };
        view.Items.Add("Split");
        view.Items.Add("Source");
        view.Items.Add("Preview");
        view.SelectedIndex = 0;
        var commands = RustyUi.Toolbar(
            ActionButton("New", () => LockedAsync(() => LoadAsync("new"))),
            ActionButton("Open", () => LockedAsync(() => LoadAsync("open"))),
            ActionButton("Save", () => LockedAsync(() => WriteAsync(false, false)), true),
            Menu("More", ("Undo", () => HistoryAsync(false)), ("Redo", () => HistoryAsync(true)),
                ("Save as…", () => WriteAsync(true, false)), ("Reload from disk", () => LoadAsync("reload")),
                ("Export HTML…", () => WriteAsync(true, true))));

        Task Format(string kind) => ToolAsync("format", kind);
        var toolbar = RustyUi.Toolbar(Tool("\uE8DD", "Bold (Ctrl+Shift+B)", () => Format("bold")),
            Tool("\uE8DB", "Italic (Ctrl+I)", () => Format("italic")), Tool("\uE71B", "Link (Ctrl+K)", () => Format("link")),
            Menu("Format", ("Heading 1", () => Format("h1")), ("Heading 2", () => Format("h2")),
                ("Heading 3", () => Format("h3")), ("Remove heading", () => Format("plain")),
                ("Strikethrough", () => Format("strike")), ("Inline code", () => Format("code")),
                ("Block quote", () => Format("quote")), ("Bullets", () => Format("bullets")),
                ("Numbered list", () => Format("numbers")), ("Task list", () => Format("tasks"))),
            Menu("Insert", ("Code block", () => Format("fence")), ("Table", () => Format("table")),
                ("Horizontal rule", () => Format("rule"))),
            Tool("\uE721", "Find and replace (Ctrl+F)", ShowFindAsync));
        var document = Row(new FontIcon { Glyph = "\uE8A5", FontSize = 15 }, file, view);
        hits.Margin = new Thickness(0, 8, 0, 0);
        var findTools = RustyUi.Toolbar(
            Tool("\uE70E", "Previous match (Shift+F3)", () => ToolAsync("find", back: true)),
            Tool("\uE70D", "Next match (F3)", () => ToolAsync("find")), matchCase, hits);
        var replaceTools = RustyUi.Toolbar(ActionButton("Replace", () => LockedAsync(() => ToolAsync("replace"))),
            ActionButton("Replace all", () => LockedAsync(() => ToolAsync("replaceAll"))),
            Tool("\uE711", "Close find (Esc)", HideFindAsync));
        finder.Children.Add(RustyUi.Inset(RustyUi.Pair(
            new StackPanel { Spacing = 6, Children = { query, findTools } },
            new StackPanel { Spacing = 6, Children = { replacement, replaceTools } }, 560, 1.18)));

        var controls = new ScrollViewer { Content = Layout(-1, RustyUi.Pair(toolbar, document, 640, 1.2), finder) };
        var previewScroll = new ScrollViewer { Content = reader };
        AutomationProperties.SetName(previewScroll, "Rendered Markdown");
        var preview = Card(previewScroll);
        var panes = new Grid
        {
            RowDefinitions = { new RowDefinition(), new RowDefinition() },
            ColumnDefinitions = { new ColumnDefinition(), new ColumnDefinition() },
            Children = { source, preview }
        };
        words.TextAlignment = TextAlignment.Right;
        words.TextWrapping = details.TextWrapping = TextWrapping.Wrap;
        var page = Layout(1, controls, panes, RustyUi.Cells((details, 1.2), (words, 1)));
        page.SizeChanged += (_, e) => controls.MaxHeight = Math.Max(50, e.NewSize.Height - 162);
        AddPage("Editor", "\uE70F", page, commands: commands);
        AddPage("Outline", "\uE8FD", OutlinePage(), RefreshAsync);
        void FitPanes()
        {
            bool split = view.SelectedIndex == 0;
            bool stack = split && panes.ActualWidth < 680 && panes.ActualHeight >= 320;
            source.Visibility = ShowIf(view.SelectedIndex != 2);
            preview.Visibility = ShowIf(view.SelectedIndex != 1);
            Grid.SetColumn(preview, split && !stack ? 1 : 0);
            Grid.SetRow(preview, stack ? 1 : 0);
            panes.ColumnDefinitions[1].Width = new GridLength(split && !stack ? 1 : 0, GridUnitType.Star);
            panes.RowDefinitions[1].Height = new GridLength(stack ? 1 : 0, GridUnitType.Star);
            panes.ColumnSpacing = split && !stack ? 12 : 0;
            panes.RowSpacing = stack ? 12 : 0;
        }
        FitPanes();
        view.SelectionChanged += (_, _) => FitPanes();
        panes.SizeChanged += (_, _) => FitPanes();
        outline.ItemClick += (_, e) =>
        {
            if (e.ClickedItem is not ListViewItem { Tag: int start }) return;
            GoTo(0);
            Reveal(start, 0);
        };
        source.BeforeTextChanging += (_, e) =>
        {
            if (loading) return;
            string text = Normalize(e.NewText);
            int bytes = Encoding.UTF8.GetByteCount(text) + (encoding.Contains("BOM") ? 3 : 0)
                + (encoding.Contains("CRLF") ? text.Count(c => c == '\n') : 0);
            if ((bytes > 512 * 1024 && text != original) || text.Contains('\0'))
            {
                e.Cancel = true;
                Notify("Use UTF-8 text up to 512 KiB including line endings. The edit was not applied.", InfoBarSeverity.Warning);
            }
        };
        source.TextChanging += (_, _) =>
        {
            if (loading) return;
            revision++;
            hits.Text = "";
            Status();
            debounce.Stop();
            debounce.Start();
        };
        query.TextChanging += (_, _) => hits.Text = "";
        matchCase.Click += (_, _) => hits.Text = "";
        query.KeyDown += async (_, e) =>
        {
            if (e.Key != VirtualKey.Enter) return;
            e.Handled = true;
            await GuardAsync(() => LockedAsync(() => ToolAsync("find")));
        };
        replacement.KeyDown += async (_, e) =>
        {
            if (e.Key != VirtualKey.Enter) return;
            e.Handled = true;
            await GuardAsync(() => LockedAsync(() => ToolAsync("replace")));
        };
        debounce.Tick += async (_, _) => { debounce.Stop(); await GuardAsync(RefreshAsync); };
        void Key(VirtualKey key, Func<Task> command, VirtualKeyModifiers modifiers = VirtualKeyModifiers.Control,
            FrameworkElement? owner = null)
        {
            var accelerator = new KeyboardAccelerator { Key = key, Modifiers = modifiers };
            if (owner != null) accelerator.ScopeOwner = owner;
            accelerator.Invoked += async (_, e) =>
            {
                if (hostDialog || busy || hostCheckingClose) return;
                if (key == VirtualKey.Escape && finder.Visibility != Visibility.Visible) return;
                e.Handled = true;
                await GuardAsync(() => LockedAsync(command));
            };
            (owner ?? Root).KeyboardAccelerators.Add(accelerator);
        }
        Key(VirtualKey.S, () => WriteAsync(false, false));
        Key(VirtualKey.S, () => WriteAsync(true, false), VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift);
        Key(VirtualKey.N, () => LoadAsync("new"));
        Key(VirtualKey.O, () => LoadAsync("open"));
        Key(VirtualKey.E, () => WriteAsync(true, true));
        Key(VirtualKey.F, ShowFindAsync);
        Key(VirtualKey.H, async () =>
        {
            await ShowFindAsync();
            if (query.Text.Length > 0) { replacement.Focus(FocusState.Keyboard); replacement.SelectAll(); }
        });
        Key(VirtualKey.Escape, HideFindAsync, VirtualKeyModifiers.None, page);
        Key(VirtualKey.F3, () => ToolAsync("find"), VirtualKeyModifiers.None);
        Key(VirtualKey.F3, () => ToolAsync("find", back: true), VirtualKeyModifiers.Shift);
        Key(VirtualKey.F6, () => ViewAsync((view.SelectedIndex + 1) % 3), VirtualKeyModifiers.None);
        Key(VirtualKey.P, () => ViewAsync(view.SelectedIndex == 2 ? 0 : 2));
        Key(VirtualKey.I, () => Format("italic"), owner: page);
        Key(VirtualKey.K, () => Format("link"), owner: page);
        Key(VirtualKey.B, () => Format("bold"), VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift, page);
        Key(VirtualKey.Number1, () => Format("h1"), owner: source);
        Key(VirtualKey.Number2, () => Format("h2"), owner: source);
        Key(VirtualKey.Number3, () => Format("h3"), owner: source);
        CanClosePreviewAsync = async () =>
        {
            if (busy) return false;
            bool close = false;
            await LockedAsync(async () => close = await CanLeaveAsync());
            return close;
        };
        Status();
        EmptyPreview();
    }

    private async Task LockedAsync(Func<Task> action)
    {
        if (busy || hostDialog || hostClosing) return;
        busy = source.IsReadOnly = true;
        try { await action(); }
        finally { busy = false; source.IsReadOnly = hostClosing; }
    }

    private void Status()
    {
        file.Text = (Dirty ? "●  " : "") + FileName;
        Title = $"{(Dirty ? "*" : "")}{FileName} — Rusty Markdown Editor";
        ToolTipService.SetToolTip(file, path ?? FileName);
        details.Text = $"{encoding}  ·  {(Dirty ? "Unsaved changes" : path == null ? "New document" : "Saved")}";
    }

    private async Task<bool> CanLeaveAsync()
    {
        if (!Dirty) return true;
        var dialog = new ContentDialog
        {
            XamlRoot = Root.XamlRoot, RequestedTheme = Root.RequestedTheme, Title = $"Save changes to {FileName}?",
            Content = "Your edits are only in memory. Discarding them cannot be undone.",
            PrimaryButtonText = "Save", SecondaryButtonText = "Discard", CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Primary
        };
        ContentDialogResult result;
        hostDialog = true;
        try { result = await dialog.ShowAsync(); }
        finally { hostDialog = false; }
        return result == ContentDialogResult.Secondary ||
            (result == ContentDialogResult.Primary && await WriteAsync(false, false));
    }

    private Task OpenInputsAsync(string[] paths) => busy
        ? throw new InvalidOperationException("Finish the pending edit or save before opening a document.")
        : LockedAsync(() => LoadAsync("open", paths));

    private async Task LoadAsync(string action, string[]? inputs = null)
    {
        if (inputs != null && inputs.Length != 1)
            throw new InvalidOperationException("Open a single Markdown or plain text file at a time.");
        string? target = action switch
        {
            "new" => null,
            "reload" => path ?? throw new InvalidOperationException("Save this document before reloading."),
            _ => inputs?[0] ?? await OpenFileAsync(".md", ".markdown", ".mdown", ".mkd", ".txt")
        };
        if (action != "new" && target == null) return;
        if (target != null && !LocalInputPaths([target]))
            throw new InvalidOperationException("Choose a file on a local drive.");
        if (!await CanLeaveAsync()) return;
        var response = await CallAsync(new { op = action == "new" ? "new" : "open", paths = new[] { target } });
        loading = true;
        try
        {
            original = response.GetProperty("text").ToString();
            encoding = response.GetProperty("encoding").ToString();
            path = target;
            source.Text = original;
            source.Select(0, 0);
            revision++;
            finder.Visibility = Visibility.Collapsed;
            if (action != "reload") headingFilter.Text = "";
            Status();
        }
        finally { loading = false; }
        GoTo(0);
        if (action == "new") Reveal(0, 0);
        await RefreshAsync();
    }

    private async Task<bool> WriteAsync(bool choose, bool html)
    {
        string? target = path;
        if (choose || target == null)
        {
            var picker = new Microsoft.Windows.Storage.Pickers.FileSavePicker(AppWindow.Id)
            {
                SuggestedFileName = Path.GetFileNameWithoutExtension(FileName),
                DefaultFileExtension = html ? ".html" : ".md"
            };
            if (html) picker.FileTypeChoices.Add("HTML", new List<string> { ".html", ".htm" });
            else
            {
                picker.FileTypeChoices.Add("Markdown", new List<string> { ".md", ".markdown", ".mdown", ".mkd" });
                picker.FileTypeChoices.Add("Plain text", new List<string> { ".txt" });
            }
            target = (await picker.PickSaveFileAsync())?.Path;
            if (target == null) return false;
        }
        if (!LocalInputPaths([target])) throw new InvalidOperationException("Choose a file on a local drive.");
        string text = SourceText;
        var result = await CallAsync(new { op = html ? "export" : "save", path = target, text });
        while (result.TryGetProperty("conflict", out var state))
        {
            if (!await ConfirmAsync("Replace the version on disk?",
                $"{target}\n\nThis file {state}. Cancel and choose another name to keep both versions.", "Replace")) return false;
            result = await CallAsync(new { op = "confirmWrite", confirmed = true });
        }
        if (!html)
        {
            path = target;
            original = text;
            encoding = result.GetProperty("encoding").ToString();
            Status();
        }
        else Notify("HTML exported. The source document has not been saved by this export.", InfoBarSeverity.Success);
        return true;
    }

    private Task ShowFindAsync()
    {
        GoTo(0);
        if (view.SelectedIndex == 2) view.SelectedIndex = 0;
        finder.Visibility = Visibility.Visible;
        if (source.SelectedText is { Length: > 0 and <= 256 } selected && !selected.Contains('\r') && !selected.Contains('\n'))
            query.Text = selected;
        query.Focus(FocusState.Programmatic);
        query.SelectAll();
        return Task.CompletedTask;
    }

    private Task HideFindAsync()
    {
        finder.Visibility = Visibility.Collapsed;
        source.Focus(FocusState.Programmatic);
        return Task.CompletedTask;
    }

    private Task ViewAsync(int index)
    {
        GoTo(0);
        view.SelectedIndex = index;
        if (index != 2) source.Focus(FocusState.Keyboard);
        return Task.CompletedTask;
    }

    private Task HistoryAsync(bool redo)
    {
        if (view.SelectedIndex == 2) view.SelectedIndex = 0;
        source.IsReadOnly = false;
        source.Focus(FocusState.Programmatic);
        if (redo) source.Redo();
        else source.Undo();
        return Task.CompletedTask;
    }

    private void Reveal(int start, int length)
    {
        if (view.SelectedIndex == 2) view.SelectedIndex = 0;
        string raw = source.Text;
        int Position(int offset)
        {
            int i = 0;
            for (; offset > 0 && i < raw.Length; offset--, i++)
                if (raw[i] == '\r' && i + 1 < raw.Length && raw[i + 1] == '\n') i++;
            return i;
        }
        int first = Position(start);
        source.Focus(FocusState.Programmatic);
        source.Select(first, Position(start + length) - first);
    }

    private async Task ToolAsync(string op, string? kind = null, bool back = false)
    {
        if (hostIndex != 0) GoTo(0);
        if (op != "format" && query.Text.Length == 0) { await ShowFindAsync(); return; }
        int start = Normalize(source.Text[..source.SelectionStart]).Length;
        var result = await CallAsync(new
        {
            op, kind, text = SourceText, start, end = start + Normalize(source.SelectedText).Length,
            query = query.Text, replacement = replacement.Text, matchCase = matchCase.IsChecked == true, back
        });
        int total = result.GetProperty("total").GetInt32();
        if (op != "format" && total == 0) { hits.Text = "No matches"; return; }
        if (result.TryGetProperty("text", out var updated))
        {
            int at = result.GetProperty("from").GetInt32();
            int removed = result.GetProperty("removed").GetInt32();
            int inserted = result.GetProperty("inserted").GetInt32();
            if (removed != 0 || inserted != 0)
            {
                source.IsReadOnly = false;
                Reveal(at, removed);
                source.SelectedText = updated.ToString().Substring(at, inserted);
            }
            if (op != "format") hits.Text = $"Replaced {total}";
        }
        else hits.Text = $"{result.GetProperty("index")} / {total}";
        Reveal(result.GetProperty("start").GetInt32(), result.GetProperty("length").GetInt32());
    }

    partial void OnPreviewClosed() => debounce.Stop();
}
