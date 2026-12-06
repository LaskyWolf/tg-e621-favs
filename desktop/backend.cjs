const { spawn } = require("node:child_process");
const net = require("node:net");
const { setTimeout: wait } = require("node:timers/promises");

const LIVE_PAGE = /^Live page: (\S+)/m;
const TAIL_LINES = 15;
const START_TIMEOUT_MS = 120_000;
const STOP_GRACE_MS = 3000;

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

function portAnswers(port) {
  return new Promise((resolve) => {
    const socket = net.connect(port, "127.0.0.1");
    socket.once("connect", () => { socket.destroy(); resolve(true); });
    socket.once("error", () => resolve(false));
  });
}

/**
 * Starts the backend on a free port. Resolves with {child, url, tail} once it prints
 * "Live page: <url>" or its port answers; rejects with its last output lines if it exits first.
 * `tail()` returns the last lines the backend wrote, for error messages.
 */
async function startBackend({ command, env, timeoutMs = START_TIMEOUT_MS }) {
  const port = await freePort();
  const [file, ...args] = command;
  const child = spawn(file, [...args, "--ui", "--no-browser", "--port", String(port)], {
    env: { ...process.env, ...env, PYTHONUNBUFFERED: "1" },
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true, // the backend is a console program
  });
  let output = "";
  const tail = () => output.split(/\r?\n/).filter(Boolean).slice(-TAIL_LINES).join("\n");
  let announced;
  const live = new Promise((resolve) => { announced = resolve; });
  for (const stream of [child.stdout, child.stderr]) {
    stream.setEncoding("utf8");
    stream.on("data", (chunk) => {
      output += chunk;
      const found = LIVE_PAGE.exec(output);
      if (found) announced(found[1]);
    });
  }
  const exited = new Promise((_, reject) => {
    child.once("error", (error) => reject(new Error(`Could not start the backend: ${error.message}`)));
    child.once("exit", (code, signal) => reject(new Error(
      `The backend stopped (${signal ?? `exit code ${code}`}).\n\n${tail()}`.trim())));
  });
  // The page can be up before its line reaches us, so the port is asked too.
  let giveUp = false;
  const probing = (async () => {
    const deadline = Date.now() + timeoutMs;
    while (!giveUp && Date.now() < deadline) {
      if (await portAnswers(port)) return `http://127.0.0.1:${port}`;
      await wait(500);
    }
    throw new Error(`The backend did not answer within ${timeoutMs / 1000} seconds.\n\n${tail()}`.trim());
  })();
  try {
    const url = await Promise.race([live, probing, exited]);
    return { child, url, tail };
  } catch (error) {
    child.kill();
    throw error;
  } finally {
    giveUp = true;
    probing.catch(() => {});
    exited.catch(() => {});
  }
}

/** Asks the backend to quit like Ctrl+C would, and kills it if it has not exited after a few seconds. */
function stopBackend(child) {
  if (child.exitCode !== null || child.signalCode !== null) return Promise.resolve();
  return new Promise((resolve) => {
    const timer = setTimeout(() => child.kill("SIGKILL"), STOP_GRACE_MS);
    child.once("exit", () => { clearTimeout(timer); resolve(); });
    // Windows has no SIGINT for child processes: kill() ends it at once.
    child.kill(process.platform === "win32" ? undefined : "SIGINT");
  });
}

module.exports = { startBackend, stopBackend };
