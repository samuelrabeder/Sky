# Install and set up Sky

There is **no release yet**. You can build Sky from source or, with a GitHub account, try the unsigned test builds from continuous integration. Neither updates itself.

- [Test builds](#test-builds)
- [Build from source](#build-from-source)
- [First start](#first-start)
- [Update, back up, remove](#update-back-up-remove)
- [Troubleshooting](#troubleshooting)

What has been checked: automated jobs install, start, upgrade and remove Sky on Ubuntu, Windows (x64) and macOS (Apple silicon and Intel). Nobody has worked with Sky on a real Windows or macOS desktop yet, and Linux was tested by hand under X11 only. [DISTRIBUTION.md](DISTRIBUTION.md) has the details and the open failures.

## Test builds

1. Open the repository's **Actions** tab, choose **Unsigned bundles** and a successful run on `main`. You must be signed in to GitHub. Files are deleted after 14 days.
2. Download the artifact for your system. Its name contains the platform and `unsigned`. Unpack it; it holds every format for that platform, the licence texts and a checksum file.
3. Compare the checksums in the unpacked folder:
   - Linux: `sha256sum -c SHA256SUMS-linux-x64`
   - macOS: `shasum -a 256 -c SHA256SUMS-macos-arm64`
   - Windows (PowerShell): `Get-FileHash .\Sky-*.exe` and compare with the line in `SHA256SUMS-windows-x64`

   This finds a damaged download. It does not prove who built the file, because the checksums come from the same place and nothing is signed.

| System | File | Install |
|---|---|---|
| Debian 12, Ubuntu 22.04 or newer | `.deb` | `sudo apt install ./Sky-<version>-linux-x64.deb` |
| Fedora and similar | `.rpm` | `sudo dnf install ./Sky-<version>-linux-x64.rpm` (dependencies on a real Fedora not checked) |
| Other Linux | `.AppImage` | `chmod +x Sky-*.AppImage`, then start it |
| Windows 10/11 | `-setup.exe` | For your user only, no administrator rights |
| Windows, for all users | `.msi` (x64 only) | Needs administrator rights. Remove a per-user installation first |
| macOS 10.15 or newer | `.dmg` | Drag Sky to Applications |
| Any, without installing | portable archive | Unpack and start. Data stays in `sky-data` next to the program |

**Your system will warn you, because the files are unsigned.** Only continue if you trust this repository; otherwise build from source.

- **Windows:** SmartScreen shows "Windows protected your PC". *More info*, then *Run anyway*, starts the installer. Company policies can block it.
- **macOS:** Gatekeeper refuses the first start. Open **System Settings, Privacy & Security** and choose *Open Anyway* for Sky.

Windows needs the WebView2 runtime. It is part of Windows 11; on Windows 10 the installer downloads it from Microsoft if it is missing.

## Build from source

You need [Rust](https://www.rust-lang.org/tools/install) (stable) and [Node.js](https://nodejs.org) 22 or newer.

| System | Also needed |
|---|---|
| Debian, Ubuntu | `sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev libdbus-1-dev libasound2-dev build-essential pkg-config` |
| macOS | `xcode-select --install` |
| Windows | Microsoft C++ Build Tools and the WebView2 runtime |

```sh
cd apps/desktop
npm ci
npm run tauri build
```

The program and the installers for your system are in `target/release` and `target/release/bundle`. To build the program only, use `npm run tauri build -- --no-bundle`. Plain `cargo build` gives a window without content.

### Dictation

The Linux packages contain dictation; a build from source leaves it out unless you ask for it. It uses a prebuilt library of about 30 MB, which the script checks against a fixed SHA-256 (needs Python 3.11 or newer):

```sh
python3 scripts/release/native.py fetch --target x86_64-unknown-linux-gnu --out ~/sky-voice-library
export SHERPA_ONNX_ARCHIVE_DIR=~/sky-voice-library
cd apps/desktop
npm run tauri build -- --features voice
```

Use `aarch64-unknown-linux-gnu` on ARM. Without `SHERPA_ONNX_ARCHIVE_DIR` the build downloads the library itself and does not check it. The speech model is a separate download in **Settings, Voice**.

## First start

1. **Get a local model.** Install [Ollama](https://ollama.com), start it and download a model that fits your computer, for example `ollama pull llama3.2`. LM Studio and the llama.cpp server work too: start their server, then choose **Detect local servers** in Sky.
2. **Start Sky.** The welcome page says whether Ollama is running. Pick a model in the title bar and write.
3. **Shortcut.** `Ctrl+Shift+Space` (`Cmd+Shift+Space` on macOS) shows and hides Sky. Change it in **Settings, General**. Closing the window hides Sky; **Quit Sky** in the tray menu ends it.
4. **Resources.** **Settings, Resources** shows your hardware. *Balanced* is the default; choose *Eco* if the computer gets slow.
5. **Permissions.** Sky asks before it does something on your computer. **Settings, Permissions** lists and revokes what you allowed.
6. **Emergency stop.** `Ctrl+Shift+Esc` on Linux, `Cmd+Shift+Esc` on macOS, `Ctrl+Alt+Shift+S` on Windows; Settings shows the one in force. It stops replies and downloads and refuses every action until you press **Resume**. It is also in the tray menu.

**Cloud providers are optional.** Add one in **Settings, Providers** with your own API key and confirm the server your chats will go to. The key is kept in the keychain of your system, never in a file. Sky does not switch to a cloud provider by itself. Models that Ollama runs in its own cloud (`:cloud`, `-cloud`) are not offered.

## Update, back up, remove

- **Update:** install the newer file over the old one. Settings and chats stay. Sky saves a copy of the database before it changes its format.
- **Your data:**

  | System | Folder |
  |---|---|
  | Linux | `~/.local/share/dev.sky.desktop`, `~/.config/dev.sky.desktop` |
  | Windows | `%APPDATA%\dev.sky.desktop`, `%LOCALAPPDATA%\dev.sky.desktop` |
  | macOS | `~/Library/Application Support/dev.sky.desktop` |

  To make a backup, quit Sky and copy these folders. API keys are not in them.
- **Remove everything:** quit Sky, run `sky-desktop --purge-user-data --yes`, then uninstall. On Windows the program is `%LOCALAPPDATA%\Sky\sky-desktop.exe` (per-user installation), on macOS `/Applications/Sky.app/Contents/MacOS/sky-desktop`. The command deletes chats, settings, stored API keys and the login item. Uninstalling alone keeps your data unless you choose otherwise in the Windows uninstaller. Ollama and its models are not touched.

## Troubleshooting

**An API key cannot be saved (Linux).** Sky keeps keys only in a *Secret Service*. GNOME and KDE include one. On other desktops install `gnome-keyring` or KeePassXC, turn on its Secret Service, unlock it and try again. There is no file as a substitute.

**The shortcuts do nothing (Wayland).** Wayland does not let programs register global shortcuts. This applies to the emergency stop too. Use the tray icon and the buttons in the window, or an X11 session.

**The shortcut does nothing (elsewhere).** Another program probably owns it. **Settings, General** says so; choose another one.

**No tray icon (Linux).** Install `libayatana-appindicator3-1`. GNOME also needs an extension for tray icons (AppIndicator). Starting Sky again brings back a hidden window.

**"Ollama is not running".** Start it and press **Retry**. `curl http://127.0.0.1:11434/api/version` must answer.

**A model is missing or refused.** Sky lists what `ollama list` shows, except models that run in Ollama's cloud.

**Replies are slow.** The model is probably too large for the graphics memory. Try a smaller one, or *Eco* in **Settings, Resources**.

**The AppImage does not start.** Without FUSE, run it with `APPIMAGE_EXTRACT_AND_RUN=1 ./Sky-*.AppImage`.

**Sky does not open after an update.** `sky-desktop --list-snapshots` shows saved copies and `sky-desktop --restore-data --yes` restores the last one.

**Where is the log?** `sky.log` in the log folder: `~/.local/share/dev.sky.desktop/logs` on Linux, `%LOCALAPPDATA%\dev.sky.desktop\logs` on Windows, `~/Library/Logs/dev.sky.desktop` on macOS. Known secrets are masked; read it before you share it.
