const { app, BrowserWindow } = require("electron");
const { mkdirSync } = require("node:fs");
const { join } = require("node:path");
const { setTimeout: wait } = require("node:timers/promises");
const { nextStep, sitePage } = require("./like.cjs");


app.setName("tg-e621-favs X");
// The desktop app starts this window as `<program> --x-window <tweet> <like|unlike>`, or with `0 login` to sign in.
const [tweet, action] = process.argv.slice(2).filter((arg) => arg !== "--x-window");
const post = `https://x.com/i/status/${tweet}`;
const title = "X · Sign in if asked, then wait";

/** A window that stays on X: no pop-ups, downloads, permissions or navigation to other sites. */
function lockedWindow() {
  const window = new BrowserWindow({
    title, width: 960, height: 740, autoHideMenuBar: true,
    // contextIsolation is off only so preload.cjs can hide passkeys from the page; the preload has no Node access.
    webPreferences: { sandbox: true, nodeIntegration: false, contextIsolation: false, preload: join(__dirname, "preload.cjs") },
  });
  const contents = window.webContents;
  window.on("page-title-updated", (event) => event.preventDefault());
  contents.setWindowOpenHandler(() => ({ action: "deny" }));
  contents.session.setPermissionRequestHandler((_contents, _permission, reply) => reply(false));
  contents.session.setPermissionCheckHandler(() => false);
  contents.session.on("will-download", (event) => event.preventDefault());
  for (const eventName of ["will-navigate", "will-redirect"]) {
    contents.on(eventName, (event) => {
      if (event.isMainFrame && !sitePage(event.url)) event.preventDefault();
    });
  }
  return window;
}

const READ = `({
  liked: document.querySelector('article [data-testid="unlike"]') ? true
    : document.querySelector('article [data-testid="like"]') ? false : null,
  missing: /this page doesn.t exist|post (is unavailable|was deleted)/i.test(document.body?.innerText ?? ""),
  signedOut: Boolean(document.querySelector('a[href="/login"], [data-testid="loginButton"]')),
})`;
const PRESS = `document.querySelector('article [data-testid="like"], article [data-testid="unlike"]')?.click()`;

/** Waits for X's login cookie, so the window closes by itself once you are signed in. */
async function signIn(window) {
  const { cookies } = window.webContents.session;
  await window.webContents.loadURL("https://x.com/login").catch((error) => {
    if (error.code !== "ERR_ABORTED") throw error;
  });
  while (!window.isDestroyed()) {
    await wait(1000);
    if ((await cookies.get({ name: "auth_token" })).some((cookie) => cookie.domain.endsWith("x.com"))) {
      await cookies.flushStore();
      return "signed_in";
    }
  }
  throw new Error("The X window closed before you signed in.");
}

async function run() {
  if (!/^\d+$/.test(tweet ?? "") || !["like", "unlike", "login"].includes(action)) throw new Error("Invalid X action.");
  const window = lockedWindow();
  if (action === "login") return signIn(window);
  const contents = window.webContents;
  await contents.loadURL(post).catch((error) => {
    if (error.code !== "ERR_ABORTED") throw error;
  });
  let progress = { sent: false, looks: 0 };
  while (!window.isDestroyed()) {
    await wait(700);
    if (contents.isLoadingMainFrame() || !sitePage(contents.getURL())) continue;
    let state;
    try {
      state = await contents.executeJavaScriptInIsolatedWorld(1001, [{ code: READ }]);
    } catch (error) {
      if (window.isDestroyed() || contents.isLoadingMainFrame()) continue;
      throw error;
    }
    const step = nextStep(state, action, progress);
    if (step.progress) progress = step.progress;
    if (step.done) return step.done;
    if (step.click) await contents.executeJavaScriptInIsolatedWorld(1001, [{ code: PRESS }]);
  }
  throw new Error("The X window closed. Check the post if you closed it during the change.");
}

app.on("window-all-closed", () => {});

/** Closes this window when the program that opened it stops. */
function followParent() {
  const parent = process.ppid;
  setInterval(() => {
    try {
      process.kill(parent, 0);
    } catch {
      app.exit(0);
    }
  }, 2000).unref();
}

async function main() {
  let result;
  try {
    const profile = join(app.getPath("appData"), "tg-e621-favs-x");
    mkdirSync(profile, { recursive: true, mode: 0o700 });
    app.setPath("userData", profile);
    if (!app.requestSingleInstanceLock()) throw new Error("Another X window is still open. Close it, then try again.");
    followParent();
    await app.whenReady();
    result = { state: await run() };
  } catch (error) {
    result = { error: error.message.includes("https://") ? "X could not load. Check the post before retrying." : error.message };
  }
  process.stdout.write(`${JSON.stringify(result)}\n`, () => app.quit());
}

void main();
