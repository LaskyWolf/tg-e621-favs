const assert = require("node:assert/strict");
const { join } = require("node:path");
const test = require("node:test");
const { startBackend, stopBackend } = require("./backend.cjs");

const fake = (...extra) => ["python3", join(__dirname, "test", "fake-backend.py"), ...extra];

test("resolves with the announced page and stops on request", async () => {
  const { child, url } = await startBackend({ command: fake() });
  assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
  assert.match(await (await fetch(url)).text(), /Fake backend page/);
  await stopBackend(child);
  assert.notEqual(child.exitCode ?? child.signalCode, null);
});

test("resolves when the port answers but nothing was printed", async () => {
  const { child, url } = await startBackend({ command: fake("--mode", "silent") });
  assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
  await stopBackend(child);
});

test("rejects with the last output when the backend exits early", async () => {
  await assert.rejects(startBackend({ command: fake("--mode", "crash") }), /exit code 2[\s\S]*config\.json is missing/);
});

test("rejects when the program does not exist", async () => {
  await assert.rejects(startBackend({ command: ["/no/such/program"] }), /Could not start the backend/);
});
