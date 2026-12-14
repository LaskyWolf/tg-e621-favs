# Desktop app

An Electron window around the Python backend, so the program installs and starts without a terminal.
The window starts the backend (`favs`, built by PyInstaller) on a free local port, opens the live page on it,
and stops the backend when the window closes. The backend also starts this same program with
`--fa-window` to favorite on Fur Affinity.

## Install

- **Windows:** run `TelegramLikeBot-Setup.exe`. It installs for your user only and needs no administrator rights.
  Windows SmartScreen may warn because the installer is not code-signed: choose More info, then Run anyway.
- **Linux:** `flatpak install --user TelegramLikeBot.flatpak`, then start **Yiff 'Em All** from the app menu.

Both files are attached to each [release](https://github.com/LaskyWolf/yiff-em-all/releases/latest). The **Desktop** workflow builds them.

## Updates

At start the installed app asks GitHub once for the latest release (nothing about you is sent). When a newer one exists it
shows a dialog. On Windows, **Update now** downloads the installer, checks its SHA-256 against the release, runs it and
restarts the app. On Linux the dialog opens the release page, because a Flatpak can't install over itself.
Set `TLB_NO_UPDATE_CHECK=1` to turn the check off.

`ffmpeg` is optional and is not bundled. Without it, videos are searched by Telegram's preview picture only.
Install it with your package manager or `winget install Gyan.FFmpeg` to also search a frame of each video.

## Where your data lives

The backend writes only inside this folder (its `TLB_DATA` variable): login, settings, results and kept pictures.

| System | Folder |
|---|---|
| Windows | `%APPDATA%\TelegramLikeBot\data` |
| Flatpak | `~/.var/app/io.github.LaskyWolf.TelegramLikeBot/config/TelegramLikeBot/data` |
| AppImage | `~/.config/TelegramLikeBot/data` |

The Fur Affinity window keeps its own login next to it, in `tg-e621-favs-fur-affinity`.
Uninstalling the Flatpak keeps the data; add `--delete-data` to remove it.

## Build

Build the page first (needs Node.js 22.12 or newer):

```bash
npm ci --prefix web && npm run build --prefix web
```

### Linux AppImage

Build the backend with PyInstaller on the Linux you want to run it on (it must not be newer than your oldest target), then:

```bash
pip install -r requirements.txt -r desktop/requirements-build.txt
pyinstaller --noconfirm --distpath desktop/build/backend --workpath desktop/build/pyi desktop/backend.spec
cd desktop && npm ci && npx electron-builder --linux AppImage   # writes dist/TelegramLikeBot.AppImage
```

### Linux Flatpak

Needs `flatpak`, `flatpak-builder` and the flathub remote:

```bash
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak install --user flathub org.freedesktop.Platform//25.08 org.freedesktop.Sdk//25.08 org.electronjs.Electron2.BaseApp//25.08
desktop/flatpak/build-backend.sh      # PyInstaller, run inside the SDK so it matches the runtime's glibc
cd desktop && npm ci && npm run dist:linux
flatpak/build.sh                      # writes desktop/dist/TelegramLikeBot.flatpak
```

The app can read and write only its own folders and use the network and the display
(`finish-args` in `flatpak/io.github.LaskyWolf.TelegramLikeBot.yml`).

### Windows installer

Needs Python 3.11 or newer, run in PowerShell from the repository root:

```powershell
pip install -r requirements.txt -r desktop/requirements-build.txt
pyinstaller --noconfirm --distpath desktop/build/backend --workpath desktop/build/pyi desktop/backend.spec
cd desktop; npm ci; npm run dist:win    # writes desktop/dist/TelegramLikeBot-Setup.exe
```

### Run from source

```bash
cd desktop && npm ci
TLB_BACKEND='["../.venv/bin/python", "../backend/favs.py"]' npm start
```

`TLB_BACKEND` (the backend command as a JSON list) is read only when the app is not packaged.
Tests: `npm test` in `desktop/`.
