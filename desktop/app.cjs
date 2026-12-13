const { app, BrowserWindow, dialog, shell } = require("electron");
const { spawn } = require("node:child_process");
const { mkdirSync } = require("node:fs");
const { join } = require("node:path");
const { startBackend, stopBackend } = require("./backend.cjs");
const { download, findUpdate } = require("./updater.cjs");

app.setName("TelegramLikeBot");

function backendCommand() {
  // Unpackaged runs (npm start, tests) name their own backend, as a JSON list.
  if (!app.isPackaged) {
    if (!process.env.TLB_BACKEND) {
      throw new Error('Set TLB_BACKEND to the backend command as a JSON list, e.g. ["python3", "backend/favs.py"].');
    }
    return JSON.parse(process.env.TLB_BACKEND);
  }
  return [join(process.resourcesPath, "backend", process.platform === "win32" ? "favs.exe" : "favs")];
}

function windowCommand(flag) {
  const command = app.isPackaged
    ? [process.execPath, flag]
    : [process.execPath, app.getAppPath(), flag];
  // Inside Flatpak, Chromium's own sandbox can't start: zypak makes it work.
  return process.env.FLATPAK_ID ? ["zypak-wrapper", ...command] : command;
}

function openWindow(url) {
  const window = new BrowserWindow({
    width: 1280, height: 860, autoHideMenuBar: true, icon: join(__dirname, "build-resources", "icon.png"),
    webPreferences: { sandbox: true, contextIsolation: true, nodeIntegration: false },
  });
  window.removeMenu();
  const { origin } = new URL(url);
  const external = (target) => {
    if (URL.parse(target)?.protocol === "https:") void shell.openExternal(target);
  };
  window.webContents.setWindowOpenHandler(({ url: target }) => {
    external(target);
    return { action: "deny" };
  });
  window.webContents.on("will-navigate", (event, target) => {
    if (URL.parse(target)?.origin === origin) return;
    event.preventDefault();
    external(target);
  });
  void window.loadURL(url);
}

// Asks once at start whether a newer release exists; TLB_NO_UPDATE_CHECK=1 turns it off.
async function offerUpdate() {
  if (!app.isPackaged || process.env.TLB_NO_UPDATE_CHECK) return;
  try {
    const update = await findUpdate(app.getVersion());
    if (!update) return;
    const windows = process.platform === "win32" && update.installer;
    const { response } = await dialog.showMessageBox({
      type: "info", title: "Update available", buttons: [windows ? "Update now" : "Open the download page", "Later"],
      defaultId: 0, cancelId: 1,
      message: `Telegram Like bot ${update.version} is available.`,
      detail: windows ? "It downloads, then the app restarts to install it. Your data stays."
        : "Download the new file there and install it over this one. Your data stays.",
    });
    if (response !== 0) return;
    if (!windows) return void shell.openExternal(update.page);
    const installer = await download(update.installer, app.getPath("temp"));
    spawn(installer, [], { detached: true, stdio: "ignore" }).unref();
    app.quit();
  } catch (error) {
    console.error(`[developer] Update check failed: ${error.message}`);
    if (error.message.includes("checksum") || error.message.includes("download")) dialog.showErrorBox("Update failed", error.message);
  }
}

async function run() {
  if (!app.requestSingleInstanceLock()) {
    app.quit();
    return;
  }
  app.on("second-instance", () => {
    const [window] = BrowserWindow.getAllWindows();
    if (window) {
      if (window.isMinimized()) window.restore();
      window.focus();
    }
  });
  await app.whenReady();

  let quitting = false;
  const fail = (message) => {
    if (quitting) return;
    quitting = true;
    dialog.showErrorBox("Telegram Like bot could not start", message);
    app.quit();
  };
  let backend;
  try {
    const data = join(app.getPath("userData"), "data");
    mkdirSync(data, { recursive: true });
    backend = await startBackend({
      command: backendCommand(),
      env: {
        TLB_DATA: data, TLB_FA_COMMAND: JSON.stringify(windowCommand("--fa-window")),
        TLB_X_COMMAND: JSON.stringify(windowCommand("--x-window")),
      },
    });
  } catch (error) {
    fail(error.message);
    return;
  }
  backend.child.once("exit", (code, signal) => {
    fail(`The backend stopped (${signal ?? `exit code ${code}`}).\n\n${backend.tail()}`.trim());
  });
  app.on("before-quit", (event) => {
    if (quitting) return;
    quitting = true;
    event.preventDefault();
    void stopBackend(backend.child).finally(() => app.quit());
  });
  app.on("window-all-closed", () => app.quit());
  openWindow(backend.url);
  void offerUpdate();
}

run().catch((error) => {
  dialog.showErrorBox("Telegram Like bot could not start", error.stack ?? String(error));
  app.exit(1);
});
