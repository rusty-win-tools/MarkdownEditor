<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Markdown Editor: Write, preview and export Markdown documents"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Markdown Editor</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/MarkdownEditor/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/MarkdownEditor/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/MarkdownEditor/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/MarkdownEditor/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#work-with-a-document">Work with a document</a> &middot; <a href="#keyboard-shortcuts">Shortcuts</a> &middot; <a href="#privacy-and-limits">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/MarkdownEditor/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Edit one local Markdown file at a time, with an independent source pane, live reading pane and navigable outline. Files stay ordinary UTF-8 text; there is no project, account or document database.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/MarkdownEditor/releases/latest/download/MarkdownEditor-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/MarkdownEditor/releases/latest/download/MarkdownEditor-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/MarkdownEditor/releases/latest/download/MarkdownEditor-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/MarkdownEditor/releases/latest/download/MarkdownEditor-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Markdown Editor** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `MarkdownEditor.exe`. Keep `rusty-markdowneditor-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`MarkdownEditor.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\MarkdownEditor-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/MarkdownEditor/releases/latest/download/SHA256SUMS.txt) from the same release.

No administrator privileges are required. Use Windows 10 or 11 with a current OpenGL-capable graphics driver.

Start typing, use **Open**, drop a file onto the window or pass a single path to `MarkdownEditor.exe`. Only one instance runs at a time.

## Work with a document

- In **Split view**, write on the left and read on the right. Choose **Source** or **Preview** for more space. **Outline** jumps to a heading in the source. The sidebar can be collapsed, and the theme switch works in both sizes.
- Select text for bold, emphasis, strikethrough, inline code or a link. The link tool selects `https://` so you can paste a destination. Heading, quote and list tools operate on whole lines. **Insert** adds fenced code, a table or a rule.
- **Find** highlights a literal match. Use **Aa** for case-sensitive matching. **Replace** and **Replace all** use literal replacement text, not regular expressions. Undo is available in the source editor.
- **Save** writes the current file. **Save as** changes the working path. A dot and an asterisk indicate unsaved changes. New, open, drop, reload and close offer save, discard and cancel when necessary. A failed open leaves the previous document intact.
- **Reload** reads the file from disk. Saving checks the actual bytes for outside edits or deletion, stages a sibling file and asks before replacing an unexpected version. Choose another name to preserve both. This is not a live file watcher or a collaborative editor; avoid simultaneous writers.
- **Export HTML** writes a separate, self-contained `.html` or `.htm` from the current text, including unsaved edits. It does **not** mark the source saved.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| Ctrl+N / Ctrl+O | New / open |
| Ctrl+S / Ctrl+Shift+S | Save / save as |
| Ctrl+E | Export HTML |
| Ctrl+F / Ctrl+H | Find / replace |
| F3 / Shift+F3 / Esc | Next / previous / dismiss find |
| Ctrl+Shift+B / Ctrl+I / Ctrl+K | Bold / italic / link |
| Ctrl+1, Ctrl+2, Ctrl+3 | Heading levels 1–3 |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| F6 / Ctrl+P / Ctrl+B | Cycle views / toggle preview / toggle sidebar |

## Privacy and limits

Editing, preview and export are offline. Raw HTML is shown as text, images become alt text, and only absolute HTTP(S) web links without embedded credentials are interactive. In the app, click a link to review and copy it or explicitly open it in your default browser. Following a link in the app or exported HTML can contact a website. Preview never retrieves remote resources. This is CommonMark with tables, task lists and strikethrough, not a browser or a Markdown extension runtime.

Open/save `.md`, `.markdown`, `.mdown`, `.mkd` and `.txt` files up to **512 KiB**. UTF-8 BOM and line endings are retained; mixed endings round-trip unchanged until an edit, then use the predominant style shown in the status bar. Editing is in memory until you save. No crash-recovery copy or history of your text is maintained. Appearance and the session lock live in `%LOCALAPPDATA%\Rusty\MarkdownEditor.WinUI`. Atomic replacement needs write access to the containing folder. Symbolic links, binary input and UTF-16 files are not supported.

Live rendering is bounded (5,000 blocks, 50,000 parser events, 64 table columns and 2 MiB of expanded link targets). A complex file can still be edited, saved or exported. HTML output is limited to 8 MiB. No content is silently truncated to fit a file limit.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\MarkdownEditor.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyMarkdownEditor.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `MarkdownEditor.exe` in the build output. Keep `rusty-markdowneditor-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use current stable Rust with the MSVC toolchain, Visual Studio C++ Build Tools, Windows SDK (including `rc.exe`) and PowerShell. Install the Rust target and MSVC libraries for the selected architecture. From this folder:

```powershell
cargo test --locked
.\release.ps1 -Architecture x64
.\release.ps1 -Architecture arm64
```

The release script checks formatting and lints, runs native tests (cross-compiles tests for the other architecture), and creates the portable packages under `dist`.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
