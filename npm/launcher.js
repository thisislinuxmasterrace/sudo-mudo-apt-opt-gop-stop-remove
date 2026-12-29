#!/usr/bin/env node
// launcher: runs the native binary shipped by the matching platform package. build.mjs copies this
// script to bin/mudo.js of the launcher package.
"use strict";

const { spawn } = require("node:child_process");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");

const NAME = "sudo-mudo-apt-opt-gop-stop-remove";
// the prefix of the launcher's own errors, the same as the program's diagnostics.
const PROGRAM = "sudo mudo apt opt gop stop remove";
const SCOPE = "@archhaze24";
const WINDOWS = process.platform === "win32";

// candidate packages per platform, in order of preference. the musl build is fully static, so on
// linux (x64 and arm64) it is also a valid fallback when the glibc package was not installed.
const PLATFORMS = {
  "linux-x64": [`${SCOPE}/${NAME}-linux-x64`, `${SCOPE}/${NAME}-linux-x64-musl`],
  "linux-arm64": [`${SCOPE}/${NAME}-linux-arm64`, `${SCOPE}/${NAME}-linux-arm64-musl`],
  "darwin-x64": [`${SCOPE}/${NAME}-darwin-x64`],
  "darwin-arm64": [`${SCOPE}/${NAME}-darwin-arm64`],
  "win32-x64": [`${SCOPE}/${NAME}-win32-x64`],
};

// without a known compatible runtime, only the static build is safe to select.
function supportsGlibcBuild() {
  try {
    const report = process.report.getReport();
    const header = typeof report === "string" ? JSON.parse(report).header : report.header;
    if (typeof header.glibcVersionRuntime !== "string") return false;
    const version = /^(\d+)\.(\d+)(?:\.\d+)?$/.exec(header.glibcVersionRuntime);
    if (!version) return false;
    const major = Number(version[1]);
    return major > 2 || (major === 2 && Number(version[2]) >= 39);
  } catch {
    return false;
  }
}

function binaryPath() {
  const key = `${process.platform}-${process.arch}`;
  const candidates = PLATFORMS[key];
  if (!candidates) {
    throw new Error(
      `there is no prebuilt binary for ${key}. supported: ${Object.keys(PLATFORMS).join(", ")}. ` +
        `build from source instead: cargo install ${NAME}`,
    );
  }
  const launcher = require("../package.json");
  if (typeof launcher.version !== "string" || !launcher.version) {
    throw new Error("the launcher manifest has no version");
  }
  const ordered = process.platform === "linux" && !supportsGlibcBuild() ? candidates.slice(1) : candidates;
  const exe = WINDOWS ? "mudo.exe" : "mudo";
  for (const pkg of ordered) {
    if (launcher.optionalDependencies?.[pkg] !== launcher.version) continue;
    try {
      const manifest = require.resolve(`${pkg}/package.json`);
      // resolution can reach a hoisted copy for another launcher. flags change between releases.
      const { name, version } = JSON.parse(fs.readFileSync(manifest, "utf8"));
      if (name !== pkg || version !== launcher.version) continue;
      const binary = path.join(path.dirname(manifest), "bin", exe);
      fs.accessSync(binary, fs.constants.X_OK);
      if (fs.statSync(binary).isFile()) return binary;
    } catch {
      // try the next compatible package if this installation is incomplete.
    }
  }
  throw new Error(
    `no usable platform package for version ${launcher.version} (expected ${ordered.join(" or ")}). ` +
      `reinstall without --omit=optional, or run: cargo install ${NAME}`,
  );
}

const args = process.argv.slice(2);
let binary;
try {
  // node decodes both invalid unix path bytes and a literal replacement character as U+FFFD.
  if (!WINDOWS && args.some((arg) => arg.includes("\ufffd"))) {
    throw new Error(
      "an argument contains U+FFFD and may have lost bytes. use the native binary " +
        "with -0 --files-from - and pass nul-separated paths on stdin",
    );
  }
  binary = binaryPath();
  // replace the launcher to keep terminal job control and a single signal recipient.
  // before node 26.1, a failed execve could abort the process instead of throwing.
  const [major, minor] = process.versions.node.split(".").map(Number);
  if (!WINDOWS && typeof process.execve === "function" && (major > 26 || (major === 26 && minor >= 1))) {
    process.execve(binary, [binary, ...args]);
  }
} catch (error) {
  console.error(`${PROGRAM}: ${error.message}`);
  process.exit(1);
}

// a second signal forces an immediate stop. on unix only the launcher receives group signals.
// the child still reads answers on the original terminal and the launcher waits for its exit.
const signals = WINDOWS ? ["SIGINT", "SIGBREAK", "SIGHUP"] : ["SIGINT", "SIGTERM", "SIGHUP"];
for (const signal of signals) {
  process.on(signal, () => {
    // the windows console already delivers each event to both processes. child.kill would
    // terminate mudo.exe before it could finish its clean stop on console close.
    if (!WINDOWS && child.exitCode === null && child.signalCode === null) child.kill(signal);
  });
}
const child = spawn(binary, args, { stdio: "inherit", detached: !WINDOWS });

// the detached child does not receive the terminal's ctrl+z. pause it before the shell
// sees a stopped launcher, then resume both jobs together.
if (!WINDOWS) {
  process.on("SIGTSTP", () => {
    if (child.exitCode === null && child.signalCode === null && child.kill("SIGSTOP")) {
      process.kill(process.pid, "SIGSTOP");
    }
  });
  process.on("SIGCONT", () => {
    if (child.exitCode === null && child.signalCode === null) child.kill("SIGCONT");
  });
}

child.on("error", (error) => {
  console.error(`${PROGRAM}: could not run ${binary}: ${error.message}`);
  process.exit(1);
});

child.on("exit", (code, signal) => {
  if (signal) {
    process.exit(128 + (os.constants.signals[signal] ?? 0));
  }
  process.exit(code ?? 1);
});
