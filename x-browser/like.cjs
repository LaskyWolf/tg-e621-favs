const HOSTS = ["https://x.com", "https://twitter.com", "https://mobile.x.com"];

/** The URL when it is a plain page of X or Twitter, else null: the window never leaves them. */
function sitePage(raw) {
  const url = URL.parse(raw);
  return url && HOSTS.includes(url.origin) && !url.username && !url.password ? url : null;
}

/**
 * What the window does next, given what its page shows: `{ liked: true|false|null, missing, signedOut }`.
 * `progress.sent` says the like button was already pressed. Returns `{ done }`, `{ click: true, progress }` or
 * `{ wait: true }`; throws when pressing the button changed nothing.
 */
function nextStep(state, action, progress) {
  if (state.missing) return { done: action === "like" ? "gone" : "unliked" };
  if (state.liked === null || state.signedOut) return { wait: true };
  const wanted = action === "like";
  if (state.liked === wanted) return { done: wanted ? (progress.sent ? "liked" : "already") : "unliked" };
  if (progress.sent) {
    if (progress.looks > 12) throw new Error("X did not confirm the change. Check the post before retrying.");
    return { wait: true, progress: { ...progress, looks: progress.looks + 1 } };
  }
  return { click: true, progress: { sent: true, looks: 0 } };
}

module.exports = { nextStep, sitePage };
