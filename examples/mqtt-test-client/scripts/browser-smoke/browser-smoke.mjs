// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// Runs iot-aws-js and iot-mqtt-js in headless Chrome: opens an AwsSession (with a fake fetch),
// presigns a WebSocket URL, and connects, subscribes, publishes, and receives over the
// browser's WebSocket against a local fake broker. Everything listens on 127.0.0.1 and stops
// when the test ends.
//
//   npm run test:browser   (in examples/mqtt-test-client; builds the packages first)
//
// Set CHROME to the browser binary if it isn't in the usual place, and CHROME_ARGS for extra
// flags (CI passes --no-sandbox, which runners' AppArmor settings may need).

import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, normalize } from "node:path";
import { fileURLToPath } from "node:url";

import { webSocketBroker } from "../../../../crates/iot-mqtt-js/js/fake-broker.mjs";

const here = fileURLToPath(new URL(".", import.meta.url));
const repo = join(here, "..", "..", "..", "..");
const chrome =
  process.env.CHROME ??
  ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium"].find(existsSync);
if (!chrome) {
  console.log("Skipped: no Chrome found (set CHROME).");
  process.exit(0);
}

const types = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm" };
const roots = {
  "/wasm/iot-aws-js/": join(repo, "dist", "js", "iot-aws-js", "web"),
  "/wasm/iot-mqtt-js/": join(repo, "dist", "js", "iot-mqtt-js", "web"),
};
let reportResult;
const reported = new Promise((resolve) => (reportResult = resolve));
const files = createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://localhost").pathname);
  if (req.method === "POST" && path === "/result") {
    let body = "";
    req.on("data", (chunk) => (body += chunk));
    req.on("end", () => {
      res.writeHead(204).end();
      reportResult(JSON.parse(body));
    });
    return;
  }
  let file = path === "/" ? join(here, "page.html") : undefined;
  for (const [prefix, dir] of Object.entries(roots)) {
    if (path.startsWith(prefix)) {
      const candidate = normalize(join(dir, path.slice(prefix.length)));
      if (candidate.startsWith(dir)) file = candidate;
    }
  }
  if (!file || !existsSync(file)) {
    res.writeHead(404).end();
    return;
  }
  res.writeHead(200, { "content-type": types[extname(file)] ?? "application/octet-stream" });
  res.end(readFileSync(file));
});
await new Promise((resolve) => files.listen(0, "127.0.0.1", resolve));
const broker = await webSocketBroker();
const profile = mkdtempSync(join(tmpdir(), "wasm-smoke-"));
const page = `http://127.0.0.1:${files.address().port}/?ws=${encodeURIComponent(broker.url)}`;

let failed = false;
// Its own process group, so stopping it also stops its helper processes.
const extra = (process.env.CHROME_ARGS ?? "").split(" ").filter(Boolean);
const args = ["--headless=new", "--disable-gpu", "--no-first-run", `--user-data-dir=${profile}`, ...extra, page];
const browser = spawn(chrome, args, {
  stdio: "ignore",
  detached: process.platform !== "win32",
});
const stopBrowser = () => {
  try {
    if (process.platform === "win32") browser.kill();
    else process.kill(-browser.pid, "SIGTERM");
  } catch {
    // Already gone.
  }
};
try {
  const result = await Promise.race([
    reported,
    new Promise((_, reject) => setTimeout(() => reject(new Error("no result from the browser within 60 s")), 60000)),
  ]);
  const want = ["loaded", "aws session", "presigned", "connected", "echo", "disconnected"];
  const missing = want.filter((s) => !result.steps.includes(s));
  console.log(`Browser: ${result.userAgent ?? "?"}`);
  console.log(`Steps: ${result.steps.join(", ")}`);
  if (!result.ok || missing.length) {
    failed = true;
    console.error(`FAILED: missing ${missing.join(", ") || "-"} ${result.error ?? ""}`);
  } else {
    console.log("Browser smoke test passed.");
  }
} catch (e) {
  failed = true;
  console.error(`FAILED: ${e.message}`);
} finally {
  stopBrowser();
  await new Promise((r) => setTimeout(r, 500));
  broker.close();
  files.close();
  rmSync(profile, { recursive: true, force: true, maxRetries: 5 });
}
process.exit(failed ? 1 : 0);
