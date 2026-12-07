const { app, BrowserWindow, dialog, shell } = require("electron");
const { mkdirSync } = require("node:fs");
const { join } = require("node:path");
const { startBackend, stopBackend } = require("./backend.cjs");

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

function faWindowCommand() {
  const command = app.isPackaged
    ? [process.execPath, "--fa-window"]
    : [process.execPath, app.getAppPath(), "--fa-window"];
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
      env: { TLB_DATA: data, TLB_FA_COMMAND: JSON.stringify(faWindowCommand()) },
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
}

run().catch((error) => {
  dialog.showErrorBox("Telegram Like bot could not start", error.stack ?? String(error));
  app.exit(1);
});
