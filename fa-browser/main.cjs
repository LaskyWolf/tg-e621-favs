const { app, BrowserWindow } = require("electron");
const { mkdirSync } = require("node:fs");
const { join } = require("node:path");
const { setTimeout: wait } = require("node:timers/promises");
const { nextStep, submissionState, sitePage } = require("./submission.cjs");

app.setName("tg-e621-favs Fur Affinity");
// The desktop app starts this window as `<program> --fa-window <post> <action>`, or with `0 login` to sign in.
const [post, action] = process.argv.slice(2).filter((arg) => arg !== "--fa-window");
const submission = `https://www.furaffinity.net/view/${post}/`;
const title = "Fur Affinity · Complete any browser check or sign in";

async function navigate(contents, url) {
  try {
    await contents.loadURL(url);
  } catch (error) {
    // A challenge or login page can start another navigation before this one finishes.
    if (error.code !== "ERR_ABORTED") throw error;
  }
}

/** A window that stays on Fur Affinity: no pop-ups, downloads, permissions or navigation to other sites. */
function lockedWindow() {
  const window = new BrowserWindow({
    title, width: 960, height: 740, autoHideMenuBar: true,
    webPreferences: { sandbox: true, nodeIntegration: false, contextIsolation: true },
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

/** The loaded page's address, links, online count and text; null when it changed while being read. */
async function readPage(window) {
  const contents = window.webContents;
  try {
    return await contents.executeJavaScriptInIsolatedWorld(1001, [{
      code: `({
        url: location.href,
        links: Array.from(document.links, (link) => link.href),
        users: document.body?.textContent.match(/([\\d,]+)\\s+registered\\b/i)?.[1],
        text: document.body?.textContent.slice(0, 20000) ?? "",
      })`,
    }]);
  } catch (error) {
    // Closing the window or a new navigation ends the read; the loop looks again.
    if (window.isDestroyed() || contents.isLoadingMainFrame()) return null;
    throw error;
  }
}

/** One look at the window: what nextStep says about the page, or a wait while it loads or changes. */
async function look(window, progress) {
  const contents = window.webContents;
  if (contents.isLoadingMainFrame() || !sitePage(contents.getURL())) {
    await wait(350);
    return {};
  }
  const page = await readPage(window);
  if (!page || page.url !== contents.getURL()) return {};
  return nextStep(submissionState(page, post), action, progress);
}

/** Waits for Fur Affinity's login cookies, so the window closes by itself once you are signed in. */
async function signIn(window) {
  const { cookies } = window.webContents.session;
  await navigate(window.webContents, "https://www.furaffinity.net/login/");
  while (!window.isDestroyed()) {
    await wait(1000);
    const names = (await cookies.get({})).filter((cookie) => cookie.domain.endsWith("furaffinity.net")).map((cookie) => cookie.name);
    if (names.includes("a") && names.includes("b")) {
      await cookies.flushStore();
      return "signed_in";
    }
  }
  throw new Error("The Fur Affinity window closed before you signed in.");
}

async function run() {
  if (!/^\d+$/.test(post ?? "") || !["favorite", "undo", "login"].includes(action)) {
    throw new Error("Invalid Fur Affinity action.");
  }
  const window = lockedWindow();
  if (action === "login") return signIn(window);
  await navigate(window.webContents, submission);
  let progress = { sent: false, returned: false };
  while (!window.isDestroyed()) {
    const step = await look(window, progress);
    if (step.done) return step.done;
    if (step.wait) await wait(350);
    if (step.go) {
      progress = step.progress;
      await navigate(window.webContents, step.go === "post" ? submission : step.go);
    }
  }
  throw new Error("Fur Affinity window closed. Check the submission if you closed it during the change.");
}

app.on("window-all-closed", () => {});

/** Closes this window when the program that opened it stops, so it never keeps holding the login. */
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
    const profile = join(app.getPath("appData"), "tg-e621-favs-fur-affinity");
    mkdirSync(profile, { recursive: true, mode: 0o700 });
    app.setPath("userData", profile);
    // Two windows can't share the saved login: the second one would ask you to sign in again.
    if (!app.requestSingleInstanceLock()) {
      throw new Error("Another Fur Affinity window is still open. Close it, then try again.");
    }
    followParent();
    await app.whenReady();
    result = { state: await run() };
  } catch (error) {
    result = { error: error.message.includes("https://") ? "Fur Affinity could not load. Check the submission before retrying." : error.message };
  }
  process.stdout.write(`${JSON.stringify(result)}\n`, () => app.quit());
}

void main();
