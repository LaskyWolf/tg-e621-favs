const hosts = new Set(["https://www.furaffinity.net", "https://furaffinity.net"]);

function sitePage(raw) {
  const url = URL.parse(raw);
  return url && hosts.has(url.origin) && !url.username && !url.password ? url : null;
}

/** The keyed +Fav or -Fav link of this post among the page's links. */
function favoriteLink(links, post) {
  const paths = [`/fav/${post}`, `/fav/${post}/`, `/unfav/${post}`, `/unfav/${post}/`];
  return links.find((url) => paths.includes(url.pathname) && url.searchParams.getAll("key").some(Boolean));
}

function submissionState(page, post) {
  const current = sitePage(page.url);
  if (!current) return {};
  const links = page.links.map(sitePage).filter((url) => url?.origin === current.origin);
  const signedIn = links.some((url) => /^\/logout(?:\/|$)/.test(url.pathname));
  if (![`/view/${post}/`, `/view/${post}`, `/full/${post}/`, `/full/${post}`].includes(current.pathname)) {
    return { returnToPost: signedIn };
  }
  const link = favoriteLink(links, post);
  // Fur Affinity's page for a deleted or never-made submission.
  if (!link && /not in our database/i.test(page.text ?? "")) return { missing: true };
  if (!link) return signedIn ? { signedIn } : {};
  return {
    link: link.href,
    favorited: link.pathname.startsWith("/unfav/"),
    users: Number(page.users?.replaceAll(",", "")),
  };
}

const MAX_USERS_ONLINE = 15000; // Fur Affinity's rule for programs

/**
 * What the window does next on a submission page whose state is `state` (from submissionState). `progress`
 * holds `sent` (the favorite link was followed) and `returned` (the window went back to the post once).
 * Returns `{ done: result }`, `{ go: url, progress }` with "post" meaning the submission, or `{ wait: true }`.
 * Throws with a message for the person when the change can't be made.
 */
function nextStep(state, action, progress) {
  if (state.missing) return { done: action === "favorite" ? "gone" : "undone" };
  if (state.returnToPost) {
    if (progress.returned) throw new Error("Fur Affinity redirected away from the submission. Check the post in your browser.");
    return { go: "post", progress: { ...progress, returned: true } };
  }
  if (state.link) return favoriteStep(state, action, progress);
  if (state.signedIn) throw new Error("Fur Affinity shows no favorite button for this submission.");
  return { wait: true };
}

function favoriteStep(state, action, progress) {
  const desired = action === "favorite";
  if (state.favorited === desired) return { done: !desired ? "undone" : progress.sent ? "favorited" : "already" };
  if (progress.sent) throw new Error("Fur Affinity did not confirm the change. Check the submission before retrying.");
  if (state.users >= MAX_USERS_ONLINE) {
    throw new Error("Fur Affinity asks programs to wait until fewer than 15,000 registered users are online.");
  }
  return { go: state.link, progress: { sent: true, returned: false } };
}

module.exports = { nextStep, sitePage, submissionState };
