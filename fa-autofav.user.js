// ==UserScript==
// @name         Telegram Like bot: favorite the Fur Affinity post this tab was opened for
// @namespace    tg-e621-favs
// @match        https://www.furaffinity.net/view/*
// @grant        GM_xmlhttpRequest
// @connect      127.0.0.1
// @run-at       document-idle
// ==/UserScript==

// Acts only on tabs the program opened (their address ends in #tg-fav=<token>), never on your own browsing.
// In a tab opened for a post you picked on the page (#tg-fav=<token>&auto=1) it presses +Fav, tells the program
// and closes the tab. In the others it never presses +Fav itself: you press +Fav on the pictures you like, or Skip
// in its bar on the others, and it tells the program.
(() => {
  const MAX_USERS_ONLINE = 15000; // Fur Affinity's rule for bots
  const post = location.pathname.match(/^\/view\/(\d+)/)?.[1];
  const key = `tg-fav-${post}`;

  /** Reads and writes this tab's notes; a browser without session storage only loses what survives a reload. */
  const note = {
    get(name) {
      try {
        return sessionStorage.getItem(`${key}${name}`);
      } catch (error) {
        console.log("Telegram Like bot: no session storage, so the tab forgets it was opened by the program", error);
        return null;
      }
    },
    set(name, value) {
      try {
        if (value) sessionStorage.setItem(`${key}${name}`, value);
        else sessionStorage.removeItem(`${key}${name}`);
      } catch (error) {
        console.log("Telegram Like bot: could not keep this tab's note", error);
      }
    },
  };

  /** The program's token and port for this tab, and whether you picked the post to favorite. The address loses its #...
   * after the +Fav redirect, so both are kept. */
  function tabOrders() {
    const address = new URLSearchParams(location.hash.slice(1));
    const token = address.get("tg-fav");
    if (!token) return { token: note.get(""), port: note.get("-port") ?? "8621", auto: note.get("-auto") === "1" };
    // Only a port number: the address is the one part of the tab a web page could have written.
    const port = /^\d{1,5}$/.test(address.get("port") ?? "") ? address.get("port") : "8621";
    note.set("", token);
    note.set("-port", port);
    note.set("-auto", address.get("auto") === "1" ? "1" : "");
    return { token, port, auto: address.get("auto") === "1" };
  }

  const bar = document.createElement("div");
  // At the bottom: Fur Affinity's header covers and blurs the top of the page.
  bar.style.cssText =
    "position:fixed;bottom:0;left:0;right:0;z-index:2147483647;padding:10px;background:#222;color:#fff;font:16px sans-serif;text-align:center;box-shadow:0 -2px 8px #0008";
  const say = (text, ...buttons) => {
    bar.replaceChildren(`Telegram Like bot: ${text}`, ...buttons);
    if (!bar.isConnected) document.body.append(bar);
  };
  const button = (label, onClick) => {
    const element = document.createElement("button");
    element.textContent = label;
    element.style.cssText = "margin-left:12px;padding:2px 12px;font:inherit;cursor:pointer";
    element.addEventListener("click", onClick);
    return element;
  };

  /** Tells the program what happened to the post; `favorite` remembers it, so a later -Fav here is a skip. */
  function tell({ token, port, auto }, path, done, favorite) {
    GM_xmlhttpRequest({
      method: "POST",
      url: `http://127.0.0.1:${port}/api/${path}`,
      headers: { "Content-Type": "application/json", "X-Token": token },
      data: JSON.stringify({ post }),
      onload: (response) => {
        if (response.status !== 200) return say(`the program refused it (${response.status}): reload its page and try again`);
        note.set("-favorite", favorite ? "1" : "");
        say(done);
        // A tab the program opened has one page in its history, so it may close itself.
        if (auto) setTimeout(() => window.close(), 1000);
      },
      onerror: () => say("the program isn't reachable: is it running?"),
    });
  }

  /** Why the script must not press +Fav on this page, or null when it may. */
  function blocker() {
    const online = document.body.innerHTML.match(/([\d,]+)\s*<strong>registered<\/strong>/);
    if (online && Number(online[1].replaceAll(",", "")) >= MAX_USERS_ONLINE)
      return "Fur Affinity is busy and asks programs to wait: press +Fav yourself, or try again later";
    return null;
  }

  /** Presses +Fav for you after a few seconds, like a person going through the tabs. The +Fav link is asked for
   * in the background, so the tab keeps one page and can close itself. */
  function favorite(orders, fav) {
    const busy = blocker();
    if (busy) return say(busy);
    const wait = 2000 + Math.random() * 6000;
    say(`favoriting in ${Math.round(wait / 1000)} s`);
    setTimeout(async () => {
      try {
        const page = await (await fetch(fav.href, { credentials: "include" })).text();
        if (!page.includes(`/unfav/${post}/`)) throw new Error("no -Fav after +Fav");
        tell(orders, "fa-done", "favorited, the program knows", true);
      } catch (error) {
        console.log("Telegram Like bot: +Fav failed", error);
        say("Fur Affinity didn't take the +Fav: press it yourself");
      }
    }, wait);
  }

  function choose(orders) {
    const skip = () => {
      say("skipping…");
      tell(orders, "fa-skip", "skipped, the program knows", false);
    };
    // Only someone logged in sees a +Fav or -Fav link with its key; the logout link isn't on every page.
    const favorited = document.querySelector(`a[href^="/unfav/${post}/"]`);
    const fav = document.querySelector(`a[href^="/fav/${post}/"]`);
    if (favorited) return tell(orders, "fa-done", "in your favorites, the program knows. Press -Fav if you don't want it", true);
    if (!fav) {
      if (/not in our database/i.test(document.body.textContent))
        return tell(orders, "fa-gone", "Fur Affinity no longer has this submission, the program knows", false);
      return say(document.querySelector('[href*="/logout"], [action*="/logout"]')
        ? "no +Fav button on this page" : "not logged in to Fur Affinity");
    }
    if (orders.auto) return favorite(orders, fav);
    // -Fav pressed on a post this tab reported as a favorite: you don't want it.
    if (note.get("-favorite") === "1") return skip();
    say("press +Fav if you like it, or", button("Skip", skip));
  }

  if (!post) return;
  const orders = tabOrders();
  if (!orders.token) return console.log("Telegram Like bot: this tab has no #tg-fav=… in its address, so the script leaves it alone");
  choose(orders);
})();
