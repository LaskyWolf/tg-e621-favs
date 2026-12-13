// One program, three jobs: the backend starts this same executable with --fa-window to favorite on Fur Affinity,
// or --x-window to like on X.
const { app } = require("electron");
const { join } = require("node:path");
if (process.argv.includes("--fa-window")) {
  require(join(__dirname, app.isPackaged ? "fa-browser" : "../fa-browser", "main.cjs"));
} else if (process.argv.includes("--x-window")) {
  require(join(__dirname, app.isPackaged ? "x-browser" : "../x-browser", "main.cjs"));
} else {
  require("./app.cjs");
}
