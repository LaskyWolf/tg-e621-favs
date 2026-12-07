// ==UserScript==
// @name         Telegram Like bot: favorite the Fur Affinity post this tab was opened for
// @namespace    tg-e621-favs
// @match        https://www.furaffinity.net/view/*
// @grant        GM_xmlhttpRequest
// @connect      127.0.0.1
// @run-at       document-idle
// ==/UserScript==

// Acts only on tabs the program opened (their address ends in #tg-fav=<token>), never on your own browsing.
(() => {
  const MAX_USERS_ONLINE = 15000; // Fur Affinity's rule for bots
  const post = location.pathname.match(/^\/view\/(\d+)/)?.[1];
  const key = `tg-fav-${post}`;

  /** The program's token for this tab. The address loses its #... after the +Fav redirect, so it is kept. */
  function tabToken() {
    const token = new URLSearchParams(location.hash.slice(1)).get("tg-fav");
    try {
      if (token) sessionStorage.setItem(key, token);
      return token ?? sessionStorage.getItem(key);
    } catch (error) {
      // Without session storage the +Fav redirect ends the script's work, and you press "Did it on FA".
      console.log("Telegram Like bot: no session storage, so the tab forgets it was opened by the program", error);
      return token;
    }
  }

  const say = (text) => {
    const bar = document.createElement("div");
    bar.textContent = `Telegram Like bot: ${text}`;
    bar.style.cssText = "position:fixed;top:0;left:0;right:0;z-index:99999;padding:8px;background:#222;color:#fff;font:14px sans-serif;text-align:center";
    document.body.append(bar);
  };

  const forget = () => {
    try {
      sessionStorage.removeItem(key);
    } catch (error) {
      console.log("Telegram Like bot: could not clear this tab's note", error);
    }
  };

  const tell = (token) =>
    GM_xmlhttpRequest({
      method: "POST",
      url: "http://127.0.0.1:8621/api/fa-done",
      headers: { "Content-Type": "application/json", "X-Token": token },
      data: JSON.stringify({ post }),
      onload: () => {
        forget();
        say("favorited, the program knows");
      },
      onerror: () => say("favorited, but the program isn't reachable: press Did it on FA"),
    });

  /** Why the script must not press +Fav on this page, or null when it may. */
  function blocker() {
    const online = document.body.innerHTML.match(/([\d,]+)\s*<strong>registered<\/strong>/);
    if (online && Number(online[1].replaceAll(",", "")) >= MAX_USERS_ONLINE) return "Fur Affinity is busy, not favoriting now";
    if (!document.querySelector('[href*="/logout"], [action*="/logout"]')) return "not logged in to Fur Affinity";
    return null;
  }

  function favorite(token) {
    const busy = blocker();
    if (busy) return say(busy);
    if (document.querySelector(`a[href^="/unfav/${post}/"]`)) return tell(token);
    const fav = document.querySelector(`a[href^="/fav/${post}/"]`);
    if (!fav) return say("no +Fav button on this page");
    // Spread the ten tabs over about ten seconds, like a person going through them.
    const wait = 2000 + Math.random() * 8000;
    say(`favoriting in ${Math.round(wait / 1000)} s`);
    setTimeout(() => fav.click(), wait);
  }

  const token = tabToken();
  if (!post) return;
  if (!token) return console.log("Telegram Like bot: this tab has no #tg-fav=… in its address, so the script leaves it alone");
  favorite(token);
})();
