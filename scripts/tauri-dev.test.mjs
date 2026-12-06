import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import {
  buildTauriDevLaunch,
  DEV_IDENTIFIER_PREFIX,
  devIdentifierFor,
  devLocalAppDataRoot,
  devPortsFor,
} from "./tauri-dev.mjs";

const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");

test("development launch uses a distinct identifier and isolated application data", () => {
  const productionConfig = JSON.parse(
    readFileSync(join(repositoryRoot, "src-tauri", "tauri.conf.json"), "utf8"),
  );
  const devIdentifier = devIdentifierFor(repositoryRoot);
  assert.notEqual(
    devIdentifier,
    productionConfig.identifier,
    "the development identifier must not collide with the resident production instance",
  );
  assert.match(devIdentifier, /^com\.alondero\.pixelgrab\.dev\.[0-9a-f]{8}$/u);
  assert.ok(devIdentifier.startsWith(`${DEV_IDENTIFIER_PREFIX}.`));
  assert.notEqual(
    devIdentifierFor(repositoryRoot),
    devIdentifierFor(join(repositoryRoot, "sibling-worktree")),
    "parallel worktrees must not collide on the development single-instance lock",
  );

  const launch = buildTauriDevLaunch(repositoryRoot, ["--no-watch"], {
    devPort: 2525,
    hmrPort: 2526,
  });
  assert.equal(launch.command, process.execPath);
  assert.ok(existsSync(launch.args[0]), "the Tauri CLI entrypoint must exist");
  assert.deepEqual(launch.args.slice(1, 3), ["dev", "--config"]);

  const override = JSON.parse(launch.args[3]);
  assert.equal(override.identifier, devIdentifier);
  assert.equal(override.build.devUrl, "http://localhost:2525");
  assert.equal(launch.env.PIXELGRAB_DEV_PORT, "2525");
  assert.equal(launch.env.PIXELGRAB_DEV_HMR_PORT, "2526");
  assert.equal(
    launch.env.LOCALAPPDATA,
    devLocalAppDataRoot(repositoryRoot),
    "the development instance must not share the production cache and settings root",
  );
  assert.ok(launch.env.LOCALAPPDATA.includes(".tmp_dev"));
  assert.equal(launch.args[4], "--no-watch");
  assert.equal(launch.args.at(-1), "--no-watch", "caller arguments must pass through");
});

test("development ports are stable for a worktree and honor explicit overrides", () => {
  const first = devPortsFor(repositoryRoot, {});
  const second = devPortsFor(repositoryRoot, {});
  assert.deepEqual(first, second, "a stable port avoids rebuilding Rust on every dev launch");
  assert.equal(first.hmrPort, first.devPort + 1);
  assert.ok(first.devPort >= 20000 && first.devPort < 40000);

  const overridden = devPortsFor(repositoryRoot, {
    PIXELGRAB_DEV_PORT: "27890",
    PIXELGRAB_DEV_HMR_PORT: "27891",
  });
  assert.deepEqual(overridden, { devPort: 27890, hmrPort: 27891 });
});

test("pnpm tauri:dev uses the isolated development launcher", () => {
  const packageJson = JSON.parse(readFileSync(join(repositoryRoot, "package.json"), "utf8"));
  assert.equal(packageJson.scripts["tauri:dev"], "node scripts/tauri-dev.mjs");
});
