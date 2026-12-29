import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const name = "sudo-mudo-apt-opt-gop-stop-remove";
const scope = "@archhaze24";
const tag = "v0.0.0";
const platforms = [
  ["linux-x64", "x86_64-unknown-linux-gnu", "linux", "x64", "glibc"],
  ["linux-x64-musl", "x86_64-unknown-linux-musl", "linux", "x64"],
  ["linux-arm64", "aarch64-unknown-linux-gnu", "linux", "arm64", "glibc"],
  ["linux-arm64-musl", "aarch64-unknown-linux-musl", "linux", "arm64"],
  ["darwin-x64", "x86_64-apple-darwin", "darwin", "x64"],
  ["darwin-arm64", "aarch64-apple-darwin", "darwin", "arm64"],
  ["win32-x64", "x86_64-pc-windows-msvc", "win32", "x64"],
];
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "npm-packaging-test-"));
const assets = path.join(tmp, "assets");
const out = path.join(tmp, "dist");
const fake = '#!/usr/bin/env node\nconsole.log(JSON.stringify(process.argv.slice(1)));\nprocess.exitCode = 37;\n';
const linuxOnly = { skip: process.platform !== "linux" || !["x64", "arm64"].includes(process.arch) };
after(() => fs.rmSync(tmp, { recursive: true, force: true }));

function runBuild(output = out, input = assets, releaseTag = tag) {
  const result = spawnSync(process.execPath, [path.join(root, "npm/build.mjs"), releaseTag, "--assets", input, "--out", output], { encoding: "utf8", timeout: 30000, killSignal: "SIGKILL" });
  assert.ifError(result.error);
  return result;
}

function json(file) {
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

before(() => {
  fs.mkdirSync(assets);
  const source = path.join(tmp, "source");
  fs.mkdirSync(source);
  for (const [, target, platform] of platforms) {
    const windows = platform === "win32";
    const executable = `mudo${windows ? ".exe" : ""}`;
    fs.writeFileSync(path.join(source, executable), fake);
    const archive = path.join(assets, `${name}-${tag}-${target}.${windows ? "zip" : "tar.gz"}`);
    if (windows) execFileSync("python3", ["-m", "zipfile", "-c", archive, executable], { cwd: source, timeout: 30000 });
    else execFileSync("tar", ["-czf", archive, executable], { cwd: source, timeout: 30000 });
    fs.writeFileSync(`${archive}.sha256`, `${createHash("sha256").update(fs.readFileSync(archive)).digest("hex")}  ${path.basename(archive)}\n`);
    fs.unlinkSync(path.join(source, executable));
  }
  const result = runBuild();
  assert.equal(result.status, 0, result.stderr);
});

test("builds packages from verified local release archives", () => {
  const dependencies = {};
  for (const [suffix, , platform, cpu, libc] of platforms) {
    const packageName = `${scope}/${name}-${suffix}`;
    const dir = path.join(out, `${name}-${suffix}`);
    const manifest = json(path.join(dir, "package.json"));
    assert.equal(manifest.name, packageName);
    assert.equal(manifest.version, "0.0.0");
    assert.deepEqual(manifest.os, [platform]);
    assert.deepEqual(manifest.cpu, [cpu]);
    assert.deepEqual(manifest.libc, libc ? [libc] : undefined);
    assert.equal(fs.readFileSync(path.join(dir, "bin", `mudo${platform === "win32" ? ".exe" : ""}`), "utf8"), fake);
    assert.deepEqual(fs.readFileSync(path.join(dir, "LICENSE")), fs.readFileSync(path.join(root, "LICENSE")));
    dependencies[packageName] = "0.0.0";
  }
  const launcher = path.join(out, name);
  const manifest = json(path.join(launcher, "package.json"));
  assert.deepEqual(manifest.optionalDependencies, dependencies);
  assert.deepEqual(manifest.bin, { mudo: "bin/mudo.js" });
  assert.deepEqual(fs.readFileSync(path.join(launcher, "LICENSE")), fs.readFileSync(path.join(root, "LICENSE")));
});

function installLauncher() {
  const modules = path.join(fs.mkdtempSync(path.join(tmp, "install-")), "node_modules");
  const launcher = path.join(modules, name);
  fs.cpSync(path.join(out, name), launcher, { recursive: true });
  const gnu = path.join(modules, scope, `${name}-linux-${process.arch}`);
  const musl = `${gnu}-musl`;
  for (const dir of [gnu, musl]) {
    fs.cpSync(path.join(out, path.basename(dir)), dir, { recursive: true });
  }
  return { script: path.join(launcher, "bin", "mudo.js"), gnu, musl };
}

function launch(script, glibcVersionRuntime, args = []) {
  const header = JSON.stringify({ glibcVersionRuntime });
  const load = `process.report.getReport = () => ({ header: ${header} }); require(process.argv[1])`;
  const result = spawnSync(process.execPath, ["-e", load, script, ...args], {
    encoding: "utf8", timeout: 5000, killSignal: "SIGKILL",
  });
  assert.ifError(result.error);
  return result;
}

test("launcher forwards arguments and exit status", linuxOnly, () => {
  const { script, gnu } = installLauncher();
  const args = ["space in argument", "--example", "", "quoted'argument"];
  const result = launch(script, "2.39", args);
  assert.equal(result.status, 37, result.stderr);
  assert.deepEqual(JSON.parse(result.stdout), [path.join(gnu, "bin", "mudo"), ...args]);
});

test("only a known compatible glibc can select the dynamic build", linuxOnly, () => {
  const { script, gnu, musl } = installLauncher();
  for (const version of ["2.35", "2.38", "2.9", "2.39", "2.100", "3.0", "unknown", undefined, 2.39]) {
    const result = launch(script, version);
    const dir = ["2.39", "2.100", "3.0"].includes(version) ? gnu : musl;
    assert.equal(result.status, 37, result.stderr);
    assert.deepEqual(JSON.parse(result.stdout), [path.join(dir, "bin", "mudo")], version);
  }
  fs.unlinkSync(path.join(musl, "bin", "mudo"));
  const result = launch(script, "2.35");
  assert.equal(result.status, 1);
  assert.equal(result.stdout, "");
  assert.match(result.stderr, /musl/);
});

test("a stale hoisted package cannot run, even as the static fallback", linuxOnly, () => {
  const { script, gnu, musl } = installLauncher();
  for (const dir of [gnu, musl]) {
    const file = path.join(dir, "package.json");
    fs.writeFileSync(file, JSON.stringify({ ...json(file), version: "0.2.1" }));
    const result = launch(script, "2.39");
    if (dir === gnu) {
      assert.equal(result.status, 37, result.stderr);
      assert.deepEqual(JSON.parse(result.stdout), [path.join(musl, "bin", "mudo")]);
    } else {
      assert.equal(result.status, 1);
      assert.equal(result.stdout, "");
      assert.match(result.stderr, /0\.0\.0/);
    }
  }
});

for (const check of ["argv", "signals"]) {
  test(`unix launcher preserves ${check}`, linuxOnly, () => {
    const { script, gnu, musl } = installLauncher();
    const recorder = path.join(root, "npm", "test_unix.py");
    for (const dir of [gnu, musl]) {
      const binary = path.join(dir, "bin", "mudo");
      fs.copyFileSync(recorder, binary);
      fs.chmodSync(binary, 0o755);
    }
    const run = (...args) => execFileSync("python3", ["-B", recorder, check, process.execPath, ...args, script], {
      timeout: 30000,
    });
    run();
    if (typeof process.execve === "function" || check === "signals") {
      run("-e", "process.execve = undefined; require(process.argv[1])");
    }
  });
}

test("refuses an unmarked nonempty output directory", () => {
  const guarded = path.join(tmp, "guarded");
  fs.mkdirSync(guarded);
  const sentinel = path.join(guarded, "sentinel");
  fs.writeFileSync(sentinel, "keep");
  const result = runBuild(guarded);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /refusing to overwrite non-empty/);
  assert.equal(fs.readFileSync(sentinel, "utf8"), "keep");
});

test("rejects a checksum mismatch", () => {
  const invalid = path.join(tmp, "invalid-assets");
  fs.cpSync(assets, invalid, { recursive: true });
  const archive = path.join(invalid, `${name}-${tag}-${platforms[0][1]}.tar.gz`);
  fs.writeFileSync(`${archive}.sha256`, `${"0".repeat(64)}  ${path.basename(archive)}\n`);
  const result = runBuild(path.join(tmp, "bad-checksum"), invalid);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /checksum mismatch/);
});

test("rejects malformed tags before clearing a previous build", () => {
  const guarded = path.join(tmp, "previous-build");
  fs.mkdirSync(guarded);
  fs.writeFileSync(path.join(guarded, `.${name}-npm-dist`), "previous build");
  const sentinel = path.join(guarded, "sentinel");
  fs.writeFileSync(sentinel, "keep");
  for (const invalid of ["v0.0.0/other", "v0.0.0suffix", "v0.0.0 ", "v0.0.0\n"]) {
    const result = runBuild(guarded, assets, invalid);
    assert.notEqual(result.status, 0);
    assert.match(result.stderr, /unexpected argument/);
    assert.equal(fs.readFileSync(sentinel, "utf8"), "keep");
  }
});

test("accepts prerelease tags with build metadata", () => {
  const releaseTag = "v0.0.0-rc.1+build.2";
  const input = path.join(tmp, "prerelease-assets");
  fs.mkdirSync(input);
  for (const file of fs.readdirSync(assets)) {
    fs.copyFileSync(path.join(assets, file), path.join(input, file.replace(tag, releaseTag)));
  }
  const output = path.join(tmp, "prerelease-dist");
  const result = runBuild(output, input, releaseTag);
  assert.equal(result.status, 0, result.stderr);
  assert.equal(json(path.join(output, name, "package.json")).version, releaseTag.slice(1));
});
