// Runs in every page of the X window.
// X offers a passkey this window can't answer and waits for it. Hiding WebAuthn from the page makes X ask for the
// password instead.
delete window.PublicKeyCredential;
const refuse = () => Promise.reject(new DOMException("Passkeys are not available in this window.", "NotAllowedError"));
if (navigator.credentials) {
  Object.defineProperty(navigator.credentials, "get", { value: refuse });
  Object.defineProperty(navigator.credentials, "create", { value: refuse });
}
// Reports whether the post on screen is liked, so the program can press the button.
if (window.top === window && /^(x|twitter|mobile\.x)\.com$/.test(location.hostname)) {
  setInterval(() => {
    if (document.readyState === "loading") return;
    const state = {
      liked: document.querySelector('article [data-testid="unlike"]') ? true
        : document.querySelector('article [data-testid="like"]') ? false : null,
      missing: /this page doesn.t exist|post (is unavailable|was deleted)/i.test(document.body?.innerText ?? ""),
      signedOut: Boolean(document.querySelector('a[href="/login"], [data-testid="loginButton"]')),
      path: location.pathname,
      // For the likes import: the links of the side menu (one is your profile) and, on the Likes page, each post's links.
      nav: [...document.querySelectorAll("nav a")].map((link) => link.getAttribute("href")),
      articles: location.pathname.endsWith("/likes")
        ? [...document.querySelectorAll("article")].map((article) => [...article.querySelectorAll("a")].map((link) => link.getAttribute("href")))
        : [],
    };
    window.__TAURI_INTERNALS__.invoke("page_state", { state });
  }, 700);
}
