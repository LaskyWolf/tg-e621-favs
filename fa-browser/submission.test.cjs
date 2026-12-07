const assert = require("node:assert/strict");
const test = require("node:test");
const { nextStep, submissionState } = require("./submission.cjs");

test("a keyed favorite link identifies the action even without a logout link", () => {
  const base = "https://www.furaffinity.net";
  const page = { url: `${base}/view/42/`, links: [], users: "15,200" };
  assert.deepEqual(submissionState(page, "42"), {});
  page.links = [
    "https://example.org/fav/42/?key=outside",
    `${base}/fav/420/?key=wrong-post`,
    `${base}/fav/42/?key=`,
    `${base}/fav/42?key=valid-key`,
  ];
  assert.deepEqual(submissionState(page, "42"), {
    link: page.links.at(-1), favorited: false, users: 15200,
  });
  page.links[3] = `${base}/unfav/42/?key=valid-key`;
  assert.equal(submissionState(page, "42").favorited, true);
  page.url = `${base}/`;
  assert.deepEqual(submissionState(page, "42"), { returnToPost: false });
  page.links.push(`${base}/logout/?key=session`);
  assert.deepEqual(submissionState(page, "42"), { returnToPost: true });
});

test("a submission Fur Affinity no longer has is reported as missing", () => {
  const base = "https://www.furaffinity.net";
  const page = { url: `${base}/view/42/`, links: [`${base}/logout/?key=session`],
                 text: "System Error The submission you are trying to find is not in our database." };
  assert.deepEqual(submissionState(page, "42"), { missing: true });
  page.text = "";
  assert.deepEqual(submissionState(page, "42"), { signedIn: true });
});

test("the window favorites once, then reports what Fur Affinity shows", () => {
  const start = { sent: false, returned: false };
  const unfavorited = { link: "https://www.furaffinity.net/fav/42/?key=k", favorited: false, users: 900 };
  const step = nextStep(unfavorited, "favorite", start);
  assert.deepEqual(step, { go: unfavorited.link, progress: { sent: true, returned: false } });
  assert.deepEqual(nextStep({ ...unfavorited, favorited: true }, "favorite", step.progress), { done: "favorited" });
  assert.deepEqual(nextStep({ ...unfavorited, favorited: true }, "favorite", start), { done: "already" });
  assert.throws(() => nextStep(unfavorited, "favorite", step.progress), /did not confirm/);
  assert.throws(() => nextStep({ ...unfavorited, users: 15000 }, "favorite", start), /15,000/);
  assert.deepEqual(nextStep(unfavorited, "undo", start), { done: "undone" });
});

test("the window goes back to the post once, and waits on pages it can't read yet", () => {
  const start = { sent: false, returned: false };
  const back = nextStep({ returnToPost: true }, "favorite", start);
  assert.deepEqual(back, { go: "post", progress: { sent: false, returned: true } });
  assert.throws(() => nextStep({ returnToPost: true }, "favorite", back.progress), /redirected away/);
  assert.deepEqual(nextStep({ missing: true }, "favorite", start), { done: "gone" });
  assert.deepEqual(nextStep({ missing: true }, "undo", start), { done: "undone" });
  assert.throws(() => nextStep({ signedIn: true }, "favorite", start), /no favorite button/);
  assert.deepEqual(nextStep({}, "favorite", start), { wait: true });
});
