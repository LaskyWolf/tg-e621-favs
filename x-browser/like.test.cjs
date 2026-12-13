const assert = require("node:assert/strict");
const test = require("node:test");
const { nextStep, sitePage } = require("./like.cjs");

const fresh = { sent: false, looks: 0 };

test("presses like once, then reports it liked", () => {
  const first = nextStep({ liked: false }, "like", fresh);
  assert.equal(first.click, true);
  assert.deepEqual(nextStep({ liked: true }, "like", first.progress), { done: "liked" });
});

test("a post you already liked is left alone", () => {
  assert.deepEqual(nextStep({ liked: true }, "like", fresh), { done: "already" });
});

test("waits while signed out or loading, and for a deleted post says gone", () => {
  assert.deepEqual(nextStep({ liked: null }, "like", fresh), { wait: true });
  assert.deepEqual(nextStep({ liked: false, signedOut: true }, "like", fresh), { wait: true });
  assert.deepEqual(nextStep({ missing: true }, "like", fresh), { done: "gone" });
});

test("gives up when pressing the button changes nothing", () => {
  assert.throws(() => nextStep({ liked: false }, "like", { sent: true, looks: 13 }), /did not confirm/);
});

test("only plain X pages count as the site", () => {
  assert.ok(sitePage("https://x.com/i/status/1"));
  assert.equal(sitePage("https://evil.example/x.com"), null);
  assert.equal(sitePage("https://user:pw@x.com/"), null);
});
