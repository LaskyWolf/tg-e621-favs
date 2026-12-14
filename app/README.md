# The app

| Folder | What it holds |
| --- | --- |
| `core/` | Everything the app does: Telegram, the searches, e621, Fur Affinity, X and Bluesky, the board, and the local server the page talks to. |
| `shell/` | The window (Tauri), the Fur Affinity and X windows, and the update check. |
| `../web/` | The page shown in the window (React). |
| `vendor/tdlib-rs/` | The Telegram library's Rust bindings. |
| `tools/` | Scripts that build TDLib, the Telegram library. |
| `flatpak/` | The Flatpak package. |

## Run from source

You need Rust (stable), Node.js 22.12 or newer, and TDLib built into `app/tdlib`.

1. Build TDLib once. It takes about an hour.
   - **Linux:** `app/tools/build-tdlib.sh`. It needs git, cmake, gperf, a C++ compiler, make, OpenSSL and zlib, and says what is missing.
   - **Windows:** `app\tools\build-tdlib.ps1`. It needs Visual Studio with "Desktop development with C++", git, cmake and vcpkg.
   - On Linux the window also needs WebKitGTK 4.1 and libsoup 3 (`libwebkit2gtk-4.1-dev libsoup-3.0-dev` on Debian and Ubuntu).
2. Build the page: `cd web && npm ci && npm run build`.
3. Start the app: `cd app && cargo run -p yiff-shell`.

After changing anything in `web/src`, run `npm run build` in `web/` again and restart the app.

`ffmpeg` is optional. Without it, videos are searched by Telegram's preview picture only. With it, a frame of the video is searched too: a different one on each **Check again**.

## Where your data lives

| System | Folder |
| --- | --- |
| Windows | `%APPDATA%\TelegramLikeBot\data` |
| Flatpak | `~/.var/app/io.github.LaskyWolf.TelegramLikeBot/config/TelegramLikeBot/data` |
| AppImage and from source | `~/.config/TelegramLikeBot/data` |

Set `TLB_DATA` to use another folder. Installs of the older Python version keep their data: the new app reads the same folder.

## Updates

At start the installed app asks GitHub once for the latest release; nothing about you is sent. When a newer one exists it shows a dialog. On Windows, **Update now** downloads the installer, checks its SHA-256 against the release, runs it and restarts the app. On Linux the dialog opens the release page. Set `TLB_NO_UPDATE_CHECK=1` to turn the check off. A debug build (`cargo run`) never checks.

## Tests

```bash
cd web && npm test && npm run lint
cd app && cargo test --workspace --exclude tdlib-rs && cargo clippy --workspace --all-targets -- -D warnings
```

GitHub runs them on every push and pull request (`.github/workflows/tests.yml` and `rust.yml`), with made-up data only.

## Packages

The **Rust app** workflow (`.github/workflows/rust.yml`) builds `Yiff-Em-All.AppImage`, `Yiff-Em-All.flatpak` and `Yiff-Em-All-Setup.exe` as workflow artifacts. Run it from the Actions tab, or locally:

- **AppImage:** `cd app/shell && LD_LIBRARY_PATH=$PWD/../tdlib/lib npx @tauri-apps/cli build --bundles appimage,deb`. The library path lets the AppImage take TDLib in.
- **Flatpak:** put the `.deb` and `libtdjson.so.*` in `app/flatpak/input/`, then run `app/flatpak/build.sh`.
- **Windows installer:** `cd app/shell && npx @tauri-apps/cli build --bundles nsis`, with `tdjson.dll` next to the program (see `rust.yml`).
