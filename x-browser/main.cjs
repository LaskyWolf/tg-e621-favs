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

// X's profile link has no stable test id, so it is the nav link that is a bare account name.
const PROFILE = `[...document.querySelectorAll("nav a")].map((link) => link.getAttribute("href"))
  .find((href) => /^\\/[A-Za-z0-9_]{1,15}$/.test(href ?? "") && !["/home", "/explore", "/notifications", "/messages", "/settings"].includes(href))`;
// The first link of a post that ends at its number is the post itself, not a quote or a photo inside it.
const LIKED = `[...document.querySelectorAll("article")].map((article) =>
  [...article.querySelectorAll("a")].map((link) => link.getAttribute("href")).find((href) => /^\\/[^/]+\\/status\\/\\d+$/.test(href ?? "")))`;
const MOST_LIKES = Number(process.env.TLB_X_LIKES_MAX) || 5000; // the variable lets a test read only a few
const STILL_ROUNDS = 8; // scrolls that bring nothing new before the end of the list is taken to be reached

async function open(contents, url) {
  await contents.loadURL(url).catch((error) => {
    if (error.code !== "ERR_ABORTED") throw error;
  });
}

/** Scrolls the Likes page and hands the tweet numbers X shows to `emit`; X keeps only the nearby ones on the page. */
async function collectLikes(window, emit) {
  const contents = window.webContents;
  const read = (code) => contents.executeJavaScriptInIsolatedWorld(1001, [{ code }]);
  await open(contents, "https://x.com/home");
  let profile;
  for (let tries = 0; !profile && tries < 60 && !window.isDestroyed(); tries++) {
    await wait(1000);
    if (sitePage(contents.getURL())) profile = await read(PROFILE).catch(() => null);
  }
  if (!profile) throw new Error("Sign in to X first: Sign in on X in the left column.");
  await open(contents, `https://x.com${profile}/likes`);
  const found = new Set();
  let still = 0;
  while (!window.isDestroyed() && still < STILL_ROUNDS && found.size < MOST_LIKES) {
    await wait(1200);
    const before = found.size;
    const fresh = [];
    for (const href of await read(LIKED).catch(() => [])) {
      const number = /\/status\/(\d+)/.exec(href ?? "")?.[1];
      if (number && !found.has(number)) {
        found.add(number);
        fresh.push(number);
      }
    }
    if (fresh.length) emit(fresh);
    still = found.size === before ? still + 1 : 0;
    await read("window.scrollBy(0, window.innerHeight * 0.9)").catch(() => {});
  }
}

async function run() {
  if (!/^\d+$/.test(tweet ?? "") || !["like", "unlike", "login", "likes"].includes(action)) throw new Error("Invalid X action.");
  const window = lockedWindow();
  if (action === "login") return signIn(window);
  if (action === "likes") {
    // One line per scroll that found new tweets, so the program can check them while the window keeps going.
    await collectLikes(window, (tweets) => process.stdout.write(`${JSON.stringify({ tweets })}\n`));
    return "likes_done";
  }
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
    const done = await run();
    result = typeof done === "string" ? { state: done } : done;
  } catch (error) {
    result = { error: error.message.includes("https://") ? "X could not load. Check the post before retrying." : error.message };
  }
  process.stdout.write(`${JSON.stringify(result)}\n`, () => app.quit());
}

void main();
