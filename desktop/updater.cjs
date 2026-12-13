// Looks for a newer GitHub release. Windows downloads and runs the installer; other systems open the release page.
const { createHash } = require("node:crypto");
const { createWriteStream } = require("node:fs");
const { rename, rm } = require("node:fs/promises");
const { join } = require("node:path");
const { Readable } = require("node:stream");
const { pipeline } = require("node:stream/promises");

const REPO = "LaskyWolf/tg-e621-favs";
const LATEST = `https://api.github.com/repos/${REPO}/releases/latest`;
const INSTALLER = "TelegramLikeBot-Setup.exe";

/** Whether `latest` is a higher MAJOR.MINOR.PATCH than `current`; a leading "v" is ignored, anything else is not newer. */
function isNewer(latest, current) {
  const parts = (version) => /^v?(\d+)\.(\d+)\.(\d+)$/.exec(version)?.slice(1).map(Number);
  const [a, b] = [parts(latest), parts(current)];
  if (!a || !b) return false;
  for (let i = 0; i < 3; i++) if (a[i] !== b[i]) return a[i] > b[i];
  return false;
}

/** The newer release as { version, page, installer: { url, sha256 } | null }, or null when this one is the latest. */
async function findUpdate(current, fetchJson = (url) => fetch(url, { headers: { Accept: "application/vnd.github+json" } })) {
  const response = await fetchJson(LATEST);
  if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
  const release = await response.json();
  if (!isNewer(release.tag_name, current)) return null;
  const asset = release.assets?.find((item) => item.name === INSTALLER);
  const sha256 = /^sha256:([0-9a-f]{64})$/.exec(asset?.digest ?? "")?.[1];
  const trusted = asset?.browser_download_url?.startsWith(`https://github.com/${REPO}/releases/download/`);
  return {
    version: release.tag_name.replace(/^v/, ""),
    page: `https://github.com/${REPO}/releases/tag/${release.tag_name}`,
    installer: trusted && sha256 ? { url: asset.browser_download_url, sha256 } : null,
  };
}

/** Downloads the installer into `folder` and returns its path; the file only gets its name once its SHA-256 matches. */
async function download({ url, sha256 }, folder, get = fetch) {
  const response = await get(url);
  if (!response.ok) throw new Error(`The download failed (${response.status}).`);
  const part = join(folder, `${INSTALLER}.part`);
  const hash = createHash("sha256");
  try {
    await pipeline(Readable.fromWeb(response.body), async function* (chunks) {
      for await (const chunk of chunks) {
        hash.update(chunk);
        yield chunk;
      }
    }, createWriteStream(part));
    if (hash.digest("hex") !== sha256) throw new Error("The downloaded installer does not match the release's checksum, so it was not run.");
  } catch (error) {
    await rm(part, { force: true });
    throw error;
  }
  const done = join(folder, INSTALLER);
  await rename(part, done);
  return done;
}

module.exports = { isNewer, findUpdate, download };
