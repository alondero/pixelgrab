#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync, mkdirSync, existsSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { createHash } from "node:crypto";

const __dirname = dirname(fileURLToPath(import.meta.url));
const repoRoot = join(__dirname, "..");
const outDir = join(repoRoot, "fixtures", "local");
const scratchDir = join(repoRoot, "fixtures", "local", "trace");

if (!existsSync(outDir)) {
  mkdirSync(outDir, { recursive: true });
}
if (!existsSync(scratchDir)) {
  mkdirSync(scratchDir, { recursive: true });
}

console.info("Running synthetic end-to-end capture trace...");
console.info("→ Scratch dir :", scratchDir);

const result = spawnSync(
  "cargo",
  [
    "run",
    "--quiet",
    "-p",
    "pixelgrab-test-support",
    "--bin",
    "trace",
    "--",
    "--scratch-dir",
    scratchDir,
  ],
  {
    cwd: repoRoot,
    stdio: "inherit",
  },
);

if (result.status !== 0) {
  console.error("Synthetic trace failed with status", result.status);
  process.exit(result.status ?? 1);
}

const pngPath = join(scratchDir, "capture.png");
if (!existsSync(pngPath)) {
  console.error("Trace succeeded but did not produce", pngPath);
  process.exit(1);
}
const bytes = readFileSync(pngPath);
const hash = createHash("sha256").update(bytes).digest("hex");
writeFileSync(join(outDir, "trace.sha256"), `${hash}  capture.png\n`, "utf8");
console.info("→ PNG SHA-256 :", hash);
console.info("→ PNG bytes   :", bytes.length);
console.info("Synthetic end-to-end capture trace complete.");
