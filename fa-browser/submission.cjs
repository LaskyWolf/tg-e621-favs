const hosts = new Set(["https://www.furaffinity.net", "https://furaffinity.net"]);

function sitePage(raw) {
  const url = URL.parse(raw);
  return url && hosts.has(url.origin) && !url.username && !url.password ? url : null;
}

function submissionState(page, post) {
  const current = sitePage(page.url);
  if (!current) return {};
  const links = page.links.map(sitePage).filter((url) => url?.origin === current.origin);
  const signedIn = links.some((url) => /^\/logout(?:\/|$)/.test(url.pathname));
  if (![`/view/${post}/`, `/view/${post}`, `/full/${post}/`, `/full/${post}`].includes(current.pathname)) {
    return { returnToPost: signedIn };
  }
  const add = `/fav/${post}`;
  const remove = `/unfav/${post}`;
  const link = links.find((url) =>
    [add, `${add}/`, remove, `${remove}/`].includes(url.pathname)
    && url.searchParams.getAll("key").some(Boolean));
  // Fur Affinity's page for a deleted or never-made submission.
  if (!link && /not in our database/i.test(page.text ?? "")) return { missing: true };
  if (!link) return signedIn ? { signedIn } : {};
  return {
    link: link.href,
    favorited: link.pathname === remove || link.pathname === `${remove}/`,
    users: Number(page.users?.replaceAll(",", "")),
  };
}

module.exports = { sitePage, submissionState };
