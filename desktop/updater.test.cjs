const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const { mkdtemp, readdir, readFile } = require("node:fs/promises");
const { tmpdir } = require("node:os");
const { join } = require("node:path");
const test = require("node:test");
const { download, findUpdate, isNewer } = require("./updater.cjs");

const DIGEST = "a".repeat(64);
const release = (tag, asset = {}) => ({
  ok: true,
  json: async () => ({
    tag_name: tag,
    assets: [{ name: "TelegramLikeBot-Setup.exe", digest: `sha256:${DIGEST}`,
      browser_download_url: "https://github.com/LaskyWolf/tg-e621-favs/releases/download/x/TelegramLikeBot-Setup.exe", ...asset }],
  }),
});

test("compares versions by number, not by text", () => {
  assert.equal(isNewer("v1.10.0", "1.9.9"), true);
  assert.equal(isNewer("v1.2.0", "1.2.0"), false);
  assert.equal(isNewer("v1.1.9", "1.2.0"), false);
  assert.equal(isNewer("nightly", "1.2.0"), false);
});

test("offers a newer release with its checksummed installer", async () => {
  const update = await findUpdate("1.2.0", async () => release("v1.3.0"));
  assert.equal(update.version, "1.3.0");
  assert.equal(update.installer.sha256, DIGEST);
  assert.equal(await findUpdate("1.3.0", async () => release("v1.3.0")), null);
});

test("offers no installer without a checksum or from another address", async () => {
  assert.equal((await findUpdate("1.2.0", async () => release("v1.3.0", { digest: null }))).installer, null);
  assert.equal((await findUpdate("1.2.0", async () => release("v1.3.0", { browser_download_url: "https://evil.example/a.exe" }))).installer, null);
});

test("reports a GitHub failure instead of hiding it", async () => {
  await assert.rejects(findUpdate("1.2.0", async () => ({ ok: false, status: 403 })), /403/);
});

const body = (text) => ({ ok: true, body: new Response(text).body });

test("keeps a download only when its checksum matches", async () => {
  const folder = await mkdtemp(join(tmpdir(), "tlb-update-"));
  const sha256 = createHash("sha256").update("installer").digest("hex");
  const path = await download({ url: "u", sha256 }, folder, async () => body("installer"));
  assert.equal(await readFile(path, "utf8"), "installer");
  await assert.rejects(download({ url: "u", sha256 }, folder, async () => body("tampered")), /checksum/);
  assert.deepEqual(await readdir(folder), ["TelegramLikeBot-Setup.exe"]);
});
