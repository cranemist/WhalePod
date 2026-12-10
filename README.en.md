# WhalePod

**A Windows desktop client / GUI shell for DeepSeek Harness**: browser-style tabs, a native console, approval requests, DeepSeek balance, a tray icon, and a background guardian. Built with Rust, Win32, Direct2D and WebView2. The interface is available in Simplified Chinese, English, Japanese and Korean.

Keywords: DeepSeek, DeepSeek Harness, DSH, Windows desktop client, desktop shell, GUI, AI coding assistant, coding agent, AI agent, WebView2, Rust, Win32, Direct2D, DeepSeek balance, tabs, tray, background guardian, open source. 日本語：DeepSeek デスクトップクライアント、コーディング AI。한국어: DeepSeek 데스크톱 클라이언트, 코딩 AI.

![WhalePod console](docs/screenshot-en.png)

## What it is

[DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness) (DSH) is DeepSeek's coding AI. It is installed as the npm package `@deepseek-ai/dsh`, its backend command is `dsh --profile web`, and it is normally used in a browser.

WhalePod is a Windows desktop shell around it:

- Open several DSH pages inside the shell instead of keeping browser tabs around.
- Closing the window, closing a tab, or killing the window does not interrupt the AI that is working.
- If the backend crashes or its port is taken, the guardian restarts it or picks another port.
- When no page is open, the web view is released completely and memory drops to a minimum.

The shell does not modify DSH and does not give it extra permissions. The AI still runs in the original DSH backend, with the same sandbox and approval rules as DSH in a browser.

## Features

- **Browser-style tabs**: a fixed Console tab; DSH pages, DeepSeek Chat, the Open Platform and the API docs all open as tabs; tabs can sleep, reload, open in the system browser, or copy their link.
- **Native console**: backend state, PID, port, uptime, running tasks, pending approvals, DSH and Node versions, memory usage, and logs; dedicated pages for starting, updating and failure states.
- **Approvals and questions**: when the AI wants to run a command, change files or access the network, DSH asks for approval. If a DSH page is open in the app (or in a browser), the page handles it; otherwise the console shows a dialog or a corner notification without stealing focus.
- **Tray and background guardian**: the backend keeps running after the window is sent to the tray; if the window is closed or killed, the guardian restores it; if the backend crashes, it restarts it.
- **DeepSeek balance**: the console shows the API balance and today's/monthly usage (estimated from balance changes), with a link to the Open Platform usage page.
- **Workspace and safety**: the AI works in `%USERPROFILE%\WhalePod-workspace` by default, separate from the program files, so it cannot modify the shell itself.
- **Four languages**: Simplified Chinese, English, Japanese and Korean, switchable at any time.
- **Any install path**: the program works from any folder, including paths with spaces and non-ASCII characters.

## Requirements

- Windows 10 or Windows 11, 64-bit (x64).
- Microsoft Edge WebView2 Runtime (included with Windows 11; usually present on Windows 10 with Edge).
- Node.js **24.9 or later** and DSH: checked automatically on first launch. If they are missing, WhalePod shows an “Install the runtime” page; click “Install automatically” and it downloads Node.js and installs DSH with npm into the data folder, with no administrator rights. The manual route still works:

  ```powershell
  npm install -g @deepseek-ai/dsh
  ```

## Installation

### Installer (recommended)

1. Download `WhalePod-<version>-setup.exe` from [Releases](https://github.com/cranemist/WhalePod/releases).
2. Run it. It installs to `%LOCALAPPDATA%\Programs\WhalePod` by default; you can choose another folder and opt into a desktop shortcut, a Start menu entry, and launching after installation.
3. It installs per user and does not require administrator rights. An uninstall entry is added under Settings → Apps.

### Portable zip

Download `WhalePod-<version>-win-x64.zip`, extract it, and run `WhalePod\WhalePod.exe`. Keep `core\dsh-guard.exe` next to the main program; do not copy the main program alone.

### First run

On first start WhalePod looks for Node.js and DSH. If they are missing, it shows the install page first; click “Install automatically” (progress, retry, resumable download), and the backend starts as soon as it finishes. When the console shows “Running”, it is ready. Data, logs and the web cache live in `%LOCALAPPDATA%\WhalePod`.

## Usage

### Tabs

- **+** in the top left opens a new DSH page tab; `Ctrl+T` also works.
- `Ctrl+W` closes a tab and the task continues in the background; `Ctrl+Tab` switches tabs; `Ctrl+Shift+T` reopens the last closed tab.
- **Open in the app** in the top right opens a DSH page; the small arrow next to it opens DeepSeek Chat, the Open Platform or the API docs.
- Right-click a tab to open it in the browser, copy its link, reload it, or close it.

### Console

The Console tab is always present and cannot be closed. It shows:

- whether the backend is running, its PID, port and uptime;
- how many tasks the AI is running;
- how many approvals are pending;
- the DSH and Node versions;
- memory used by the backend, pages and windows;
- backend logs (errors, notices and information in different colours);
- the DeepSeek account balance and usage.

### Approvals and questions

When the AI needs to leave the sandbox to run a command, change files or access the network, DSH sends an approval request:

- If a DSH page is open in the app (or in a browser), the page handles it and the shell stays out of the way.
- Otherwise, the shell shows a dialog when the window is in the foreground, or a corner notification when it is in the background or in the tray.
- The answers are “Allow once” and “Reject”, the same as DSH.

The same applies when the AI has a question: answer it in the page if one is open, otherwise the console shows it.

### Tray and background guardian

- The × button lets you quit, send the window to the tray, or cancel.
- In the tray the window is hidden, the backend and tasks keep running, and a click on the tray icon brings it back.
- A guardian process watches the backend: it restarts a crashed backend and restores a killed window.
- Quitting stops the backend too; running tasks are interrupted and the conversation history is kept.

### Workspace

The workspace is the default directory where the AI runs commands and reads/writes files.

- The default is `%USERPROFILE%\WhalePod-workspace`; it is created if missing.
- Change it with **⋯ → Change workspace…**. The backend restarts to apply it; if tasks are running, the shell warns first.
- The console always shows the current workspace.

This default is deliberate: older versions used the program folder as the workspace, so the AI could modify the shell's own exe, configuration and source. The workspace and the program folder are now separate.

### Language

The globe button at the bottom-right of the console opens the language list: **Follow system**, Simplified Chinese, English, Japanese, Korean.

- Follow system by default: a Chinese, Japanese or Korean system UI uses that language; any other system language uses English.
- Missing translations fall back to English line by line; nothing is left blank.
- You can also pin a language; the choice is saved for the next start. Choosing “Follow system” clears the saved language.
- Switching rebuilds the UI fonts; the console, menus, tray tooltip and guardian logs follow.

### DeepSeek balance

The “DeepSeek account” card shows the API balance and today's/monthly usage. The balance comes from the DSH account plugin; the shell never touches DeepSeek tokens directly.

- Log in to DSH with the same account used to create the API key, otherwise the balance will not match.
- DeepSeek does not expose a usage API to DSH, so today's/monthly usage is estimated from balance decreases: top-ups are not counted, and a decrease between two queries is attributed to the day of the earlier query.
- When you are signed out, the DSH version has no account support, or a query fails, the card explains why and keeps the previous numbers.

## Configuration

The settings file is `%LOCALAPPDATA%\WhalePod\config.json`. The old `DeepSeekHarness.launcher.json` next to the program is still read, but new settings are written to the data folder.

| Field | Meaning | Default |
|---|---|---|
| `port` | Backend port. `0` means choose automatically | `3080` |
| `nodePath` | Path to `node.exe`; auto-detected when empty | empty |
| `dshInstallDir` | DSH install directory; auto-detected when empty | empty |
| `nodeMirror` | Node.js download base URL. Empty = official nodejs.org; Chinese systems try the China CDN first and fall back automatically | empty |
| `npmRegistry` | npm registry. Empty = official npmjs; Chinese systems try npmmirror first and fall back automatically | empty |
| `workspace` | Directory where the AI works | `%USERPROFILE%\WhalePod-workspace` |
| `startupTimeoutSeconds` | Seconds to wait for the backend, clamped to 30–900 | `180` |
| `checkUpdates` | Periodically check for a new DSH version | `true` |
| `language` | `zh`, `en`, `ja`, `ko`; follows the system when empty | empty |

Example:

```json
{
  "port": 3080,
  "workspace": "C:\\Users\\Public\\WhalePod",
  "checkUpdates": true,
  "language": "en"
}
```

Restart the program after editing. If the port is taken, the guardian picks a free one and records it in the log. If another DSH instance holds the default port, the shell asks you to close it instead of taking over, because only that instance knows its login token.

## Where data is stored

By default in `%LOCALAPPDATA%\WhalePod`:

- `config.json` — settings
- `logs\` — one log file per day
- `webview\` — web data, login state, layout and zoom
- `window.json` — window position and size
- `startup.json`, `update.json`, `balance.json` — startup timing, update record, balance ledger

When upgrading from an older version, if the new `WhalePod` folder does not exist and the old `DeepSeekHarness` folder does, the old folder is renamed automatically; if renaming fails, the old folder keeps being used. For tests or isolated data, set `DSH_HARNESS_DATA` to another directory.

## Uninstalling

- Settings → Apps → WhalePod → Uninstall, or run `uninstall.exe` in the install folder.
- “Also delete user data” is optional; conversations, settings and logs are kept by default.
- Uninstalling removes program files, shortcuts and the registry uninstall entry, and deletes `uninstall.exe` itself.

## Building from source

Requirements:

- Rust with the MSVC toolchain (1.82 or later)
- Visual Studio Build Tools (provides `rc.exe` and the linker)
- Windows SDK

```powershell
$env:CARGO_NET_OFFLINE='true'   # when the crates are already cached; omit on the first build
cargo build --release
cargo test --release --lib
```

Outputs:

- `target\release\harness-window.exe` — the main program
- `target\release\dsh-guard.exe` — the guardian
- `target\release\whalepod-setup.exe` — the installer (a normal build contains no payload; see below)

Install into a chosen folder:

```powershell
.\build.ps1 -Install "D:\Programs\WhalePod"
```

Build the release artifacts (installer + portable zip, written to `dist\`):

```powershell
.\release.ps1
```

`release.ps1` strips local build paths with `--remap-path-prefix`, then embeds the main program and the guardian into the installer. Before publishing, it checks that the files in `dist\` do not contain the local user name or project path.

## Project layout

```
src/
  lib.rs             shared library harness: config, paths, i18n, API, IPC, process, WebSocket
  window/            window binary harness-window (installed as WhalePod.exe)
    app.rs           main window, tab strip, menus
    app/             approvals, balance card, tabs, tray
    console.rs       console page
    web.rs           WebView2 pages
    paint.rs         Direct2D/DirectWrite drawing
  guard/             guardian binary dsh-guard
    main.rs          supervision loop, start and recovery
    backend.rs       start node, collect output, graceful shutdown
    server.rs        IPC with the window, memory sampling
  setup/             installer binary whalepod-setup
res/                 icon and manifests
locale/              en.json, ja.json, ko.json (keys are the Chinese source strings)
testkit/             isolated test tools (development only)
tools/               UI string extraction script
docs/                screenshots used by the READMEs
build.rs             compiles resources and version info with rc.exe
build.ps1            build and install into a chosen folder
release.ps1          build the installer and zip
```

## Security notes

- **No extra permissions for the AI**: the AI runs in the same DSH backend (`dsh --profile web`), with the same sandbox and approval rules as upstream DSH.
- **Web pages are separate from the native UI**: there is no bridge between DSH pages / DeepSeek site tabs and the native console, so web pages and plugins cannot modify the console.
- **Creator-mode plugins** live in `~/.dsh` and only affect the DSH web UI; they do not go through the shell.
- **Workspace isolation**: the default workspace is `%USERPROFILE%\WhalePod-workspace`, not the program folder, so the AI cannot modify the shell's exe, configuration or source. Older versions used the program folder; 2.3.0 fixes this.
- **Limitations (same as upstream DSH)**: the Windows sandbox does not restrict reading files or managing processes; after the user approves “full access” the sandbox no longer applies; if the AI kills the window or the backend, the guardian restores the window or restarts the backend, but it cannot undo commands that already ran.
- The guardian, its pipe and the window class use machine-local private access control; only the current user can connect.

## FAQ

**It stays on “Starting” or shows “Backend not running”**

Check the console log and “View startup log”. Common causes: Node.js 24.9+ is not installed, `npm i -g @deepseek-ai/dsh` has not been run, or Node is not on PATH. Set `nodePath` or `dshInstallDir` in `config.json` if needed.

**Port 3080 is in use**

If another DSH started from the command line or an older launcher holds it, the shell will not take over (only that instance knows its login token) and asks you to close it and retry. You can start another backend, but both will use the same session data. If another program holds the port, the guardian picks a free one.

**How do I update DSH?**

The console offers the update when one is available. Updating restarts the backend and usually takes a few minutes; conversations, plugins and settings are kept. If the new version fails to start, you can roll back to the previous one.

**The balance is missing**

Log in to DSH with the same DeepSeek account used to create the API key. Older DSH versions have no account support; use “Usage details” to check the Open Platform instead.

**Do I keep my data after reinstalling or moving to another PC?**

Data lives in `%LOCALAPPDATA%\WhalePod` and is kept by default on uninstall, so a reinstall picks it up. Delete that folder to start clean.

**Why is there no “Always allow”?**

DSH's approval answers are `allowed-once` and `rejected`; the shell does not add rules of its own.

## Development

- UI strings are written as Chinese source text in the code and looked up in `app/locale/*.json` at runtime. After changing source strings, run `python tools/i18n_extract.py` and use `--check` to find missing entries.
- Tests: `cargo test --release --lib`. Features that steal focus (tray icon, keyboard shortcuts) are not covered by automated tests.
- Isolated testing is described at the top of `testkit/drive.js`.
- Keep the existing Chinese comments and module layout when contributing.

## Credits

Developed by **Claude** and **John Lewis**.

## Unofficial project

This is an **unofficial project**. It is not affiliated with, endorsed by, or connected to DeepSeek. DeepSeek and DeepSeek Harness are trademarks of their respective owners. The black-whale icon may resemble DeepSeek's logo; evaluate the trademark risk yourself before redistributing or using it commercially.

## License

[MIT](LICENSE). Use, modify and redistribute freely; keep the copyright and license notice.
