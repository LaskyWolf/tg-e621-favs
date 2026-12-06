const { app, BrowserWindow } = require("electron");
const { mkdirSync } = require("node:fs");
const { join } = require("node:path");
const { setTimeout: wait } = require("node:timers/promises");
const { submissionState, sitePage } = require("./submission.cjs");

app.setName("tg-e621-favs Fur Affinity");
// The desktop app starts this window as `<program> --fa-window <post> <action>`.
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

async function run() {
  if (!/^\d+$/.test(post ?? "") || !["favorite", "undo"].includes(action)) {
    throw new Error("Invalid Fur Affinity action.");
  }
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

  await navigate(contents, submission);
  let sent = false;
  let returned = false;
  while (!window.isDestroyed()) {
    if (contents.isLoadingMainFrame() || !sitePage(contents.getURL())) {
      await wait(350);
      continue;
    }
    let page;
    try {
      page = await contents.executeJavaScriptInIsolatedWorld(1001, [{
        code: `({
          url: location.href,
          links: Array.from(document.links, (link) => link.href),
          users: document.body?.textContent.match(/([\\d,]+)\\s+registered\\b/i)?.[1],
          text: document.body?.textContent.slice(0, 20000) ?? "",
        })`,
      }]);
    } catch (error) {
      if (window.isDestroyed()) break;
      if (contents.isLoadingMainFrame()) continue;
      throw error;
    }
    if (page.url !== contents.getURL()) continue;
    const state = submissionState(page, post);
    if (state.missing) return action === "favorite" ? "gone" : "undone";
    if (state.returnToPost) {
      if (returned) throw new Error("Fur Affinity redirected away from the submission. Check the post in your browser.");
      returned = true;
      await navigate(contents, submission);
      continue;
    }
    if (state.link) {
      const desired = action === "favorite";
      if (state.favorited === desired) {
        if (!desired) return "undone";
        return sent ? "favorited" : "already";
      }
      if (sent) throw new Error("Fur Affinity did not confirm the change. Check the submission before retrying.");
      if (state.users >= 15000) throw new Error("Fur Affinity asks programs to wait until fewer than 15,000 registered users are online.");
      sent = true;
      returned = false;
      await navigate(contents, state.link);
      continue;
    }
    if (state.signedIn) throw new Error("Fur Affinity shows no favorite button for this submission.");
    await wait(350);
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
