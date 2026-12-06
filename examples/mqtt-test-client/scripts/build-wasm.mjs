// Copyright 2026 Nick Volgas
// SPDX-License-Identifier: Apache-2.0

// Builds the WebAssembly packages this example uses (scripts/wasm.sh pack web) and copies
// them into src/wasm/. Needs Rust with the wasm32-unknown-unknown target and wasm-bindgen-cli
// (see DEVELOPMENT.md in the repository root).

import { execFileSync } from "node:child_process";
import { cpSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..", "..");
const packages = ["iot-aws-js", "iot-mqtt-js"];

execFileSync(join(repo, "scripts", "wasm.sh"), ["pack", "web"], { cwd: repo, stdio: "inherit" });
const out = join(here, "..", "src", "wasm");
rmSync(out, { recursive: true, force: true });
for (const name of packages) {
  cpSync(join(repo, "dist", "js", name, "web"), join(out, name), { recursive: true });
}
console.log(`Copied ${packages.join(", ")} to src/wasm/`);
