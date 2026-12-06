// One program, two jobs: the backend starts this same executable with --fa-window to favorite on Fur Affinity.
if (process.argv.includes("--fa-window")) {
  const { app } = require("electron");
  require(require("node:path").join(__dirname, app.isPackaged ? "fa-browser" : "../fa-browser", "main.cjs"));
} else {
  require("./app.cjs");
}
