# Stop Watch

A Windows stopwatch desktop app written in Rust with native Win32 controls through `windows-rs`. It stores settings and stopwatch data in `%APPDATA%\StopwatchRust\settings.json`.

The app supports multiple stopwatches, laps, per-timer time adjustments, light/dark themes, a system tray menu, and a compact floating timer. Timing updates are scheduled only while a stopwatch is running.

The interface uses rounded stopwatch cards, large timer digits, purple accents, and native owner-drawn buttons with vector icons. Click a stopwatch name or its circled plus button to expand renaming and time adjustments. **Show lap history** opens the optional lap list; **Hide lap history** collapses it without deleting laps. Tab, Shift+Tab, Space, and Enter work with the native controls.

The arrow on each card toggles a borderless, topmost timer pill, initially aligned with the taskbar. Drag its time display or background to move it; its position is saved in your per-user settings. Its dropdown selects a stopwatch; the other buttons start/pause, reset, unfloat into the main window, and hide the pill. Closing the main window keeps the app in the notification area; use the tray menu to quit. Opening Stop Watch again restores the existing instance.

## Build

Install the Rust MSVC toolchain, Visual Studio C++ Build Tools with both x64 and ARM64 tools, and the Windows SDK. The SDK resource compiler embeds the icon, version information, and an `asInvoker` manifest; the application needs no framework runtime.

```powershell
rustup target add aarch64-pc-windows-msvc x86_64-pc-windows-msvc
.\packaging\build.ps1
```

Run this from PowerShell on Windows ARM64 or x64. It initializes the appropriate Visual Studio environments, checks formatting, runs the unit tests and Clippy, builds both release executables, and creates:

- `dist\StopWatch-<version>-arm64.msi`
- `dist\StopWatch-<version>-x64.msi`
- `dist\SHA256SUMS.txt`

Use `-Architecture arm64` or `-Architecture x64` to build just one installer. The script downloads official WiX 3.14.1 build tools into `.tools` and verifies the pinned archive's SHA-256. WiX is an installer build tool, not an application dependency.

For executable-only builds, run `cargo build --release --target aarch64-pc-windows-msvc` or `cargo build --release --target x86_64-pc-windows-msvc` from a Visual Studio Developer Command Prompt initialized for that target.

## Install

Download the appropriate MSI from [GitHub Releases](https://github.com/Muhammad-Rajput-IT-Professional/Stopwatch/releases). Use ARM64 for Windows on ARM, or x64 for Intel/AMD Windows. Double-click the installer and select **Install**.

Installation is per-user, creates a **Stop Watch** Start menu shortcut, and installs the executable at `%LOCALAPPDATA%\Programs\Stop Watch\Stop Watch.exe`. Uninstall through Windows **Settings > Apps > Installed apps**. Updates and uninstall leave `%APPDATA%\StopwatchRust\settings.json` untouched.

The complete app, icon generation, Windows resources, and installer definitions are retained in source. `target`, `dist`, and `.tools` are regenerable and are not committed.
