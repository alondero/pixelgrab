import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const DEV_IDENTIFIER_PREFIX = "com.alondero.pixelgrab.dev";

const repositoryRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");

export function devLocalAppDataRoot(root = repositoryRoot) {
  return join(root, ".tmp_dev", "localappdata");
}

function validPort(value) {
  const port = Number(value);
  return Number.isInteger(port) && port > 0 && port < 65536 ? port : undefined;
}

function stableHash(root) {
  let hash = 2166136261;
  for (const character of root) {
    hash ^= character.codePointAt(0);
    hash = Math.imul(hash, 16777619) >>> 0;
  }
  return hash;
}

export function devIdentifierFor(root = repositoryRoot) {
  return `${DEV_IDENTIFIER_PREFIX}.${stableHash(root).toString(16).padStart(8, "0")}`;
}

function stableDevPort(root) {
  return 20000 + (stableHash(root) % 20000);
}

export function devPortsFor(root = repositoryRoot, env = process.env) {
  const devPort = validPort(env.PIXELGRAB_DEV_PORT) ?? stableDevPort(root);
  const fallbackHmrPort = devPort < 65535 ? devPort + 1 : devPort - 1;
  const explicitHmrPort = validPort(env.PIXELGRAB_DEV_HMR_PORT);
  const hmrPort =
    explicitHmrPort !== undefined && explicitHmrPort !== devPort
      ? explicitHmrPort
      : fallbackHmrPort;
  return { devPort, hmrPort };
}

export function buildTauriDevLaunch(
  root = repositoryRoot,
  passthroughArgs = [],
  ports = devPortsFor(root),
) {
  const localAppData = devLocalAppDataRoot(root);
  return {
    command: process.execPath,
    args: [
      join(root, "node_modules", "@tauri-apps", "cli", "tauri.js"),
      "dev",
      "--config",
      JSON.stringify({
        identifier: devIdentifierFor(root),
        build: { devUrl: `http://localhost:${ports.devPort}` },
      }),
      ...passthroughArgs,
    ],
    cwd: root,
    env: {
      ...process.env,
      LOCALAPPDATA: localAppData,
      PIXELGRAB_DEV_PORT: String(ports.devPort),
      PIXELGRAB_DEV_HMR_PORT: String(ports.hmrPort),
    },
    localAppData,
  };
}

function run() {
  const ports = devPortsFor(repositoryRoot);
  const launch = buildTauriDevLaunch(repositoryRoot, process.argv.slice(2), ports);
  mkdirSync(launch.localAppData, { recursive: true });
  console.info(
    `[pixelgrab-dev] Using ${devIdentifierFor(repositoryRoot)}, isolated application data, and dev server port ${ports.devPort}.`,
  );
  const child = spawn(launch.command, launch.args, {
    cwd: launch.cwd,
    env: launch.env,
    stdio: "inherit",
  });
  child.on("error", (error) => {
    console.error(`[pixelgrab-dev] Failed to start the Tauri CLI: ${error.message}`);
    process.exitCode = 1;
  });
  child.on("exit", (code, signal) => {
    process.exitCode = signal ? 1 : (code ?? 1);
  });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    run();
  } catch (error) {
    console.error(`[pixelgrab-dev] Failed to prepare the development launch: ${error.message}`);
    process.exitCode = 1;
  }
}
