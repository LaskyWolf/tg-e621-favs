const assert = require("node:assert/strict");
const test = require("node:test");
const { submissionState } = require("./submission.cjs");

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
