// Runs in every page of the Fur Affinity window. Reports what the page shows to the program, which decides what to do.
(() => {
  if (window.top !== window || !/^(www\.)?furaffinity\.net$/.test(location.hostname)) return;
  const load = Math.random().toString(36).slice(2); // a new page load gets a new id
  setInterval(() => {
    if (document.readyState === "loading") return;
    const text = document.body?.textContent ?? "";
    const state = {
      load,
      url: location.href,
      // Fur Affinity replaces Array.from with one that ignores the mapping function, so it would send the elements.
      links: [...document.links].map((link) => link.href),
      users: text.match(/([\d,]+)\s+registered\b/i)?.[1] ?? null,
      text: text.slice(0, 20000),
    };
    window.__TAURI_INTERNALS__.invoke("page_state", { state });
  }, 400);
})();
