import { spawn } from "node:child_process";
import { mkdtemp, mkdir, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { chromium } from "playwright";

const binary = process.argv[2];
if (!binary || process.platform !== "win32") {
  throw new Error("Usage: node tests/native/settings-layout.mjs <pixelgrab.exe> [options]");
}

const option = (name, fallback) => {
  const found = process.argv.find((arg) => arg.startsWith(`--${name}=`));
  return found ? found.slice(name.length + 3) : fallback;
};

const width = Number(option("width", "1080"));
const height = Number(option("height", "740"));
const fontScale = Number(option("font-scale", "100"));
const dark = process.argv.includes("--dark");
const outDir = resolve(option("out", join(tmpdir(), "pixelgrab-layout")));
const port = 9250;

const delay = (ms) => new Promise((done) => setTimeout(done, ms));
async function until(check, message) {
  for (let attempt = 0; attempt < 200; attempt += 1) {
    if (await check().catch(() => false)) return;
    await delay(100);
  }
  throw new Error(message);
}

await mkdir(outDir, { recursive: true });
const profile = await mkdtemp(join(tmpdir(), "pixelgrab-layout-profile-"));
const app = spawn(resolve(binary), [], {
  windowsHide: true,
  stdio: "ignore",
  env: {
    ...process.env,
    LOCALAPPDATA: profile,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
  },
});

let browser;
let failure = null;
try {
  await until(async () => {
    if (app.exitCode !== null) throw new Error("the app exited before its webview started");
    const targets = await fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json());
    return targets.some((target) => target.url.includes("tauri.localhost"));
  }, "the production webview never started");

  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const context = browser.contexts()[0];
  let main = context.pages().find((page) => page.url() === "http://tauri.localhost/");
  if (!main) {
    await until(async () => {
      main = context.pages().find((page) => page.url() === "http://tauri.localhost/");
      return Boolean(main);
    }, "the main window never navigated");
  }

  await main.setViewportSize({ width, height });
  await main.evaluate((scale) => {
    document.documentElement.style.fontSize = `${(16 * scale) / 100}px`;
  }, fontScale);
  if (dark) await main.emulateMedia({ colorScheme: "dark" });
  await main.evaluate(() =>
    window.__TAURI_INTERNALS__.invoke("plugin:window|show", { label: "main" }),
  );
  await delay(400);

  await main.evaluate(() =>
    window.__TAURI_INTERNALS__.invoke("plugin:event|emit", {
      event: "pixelgrab://secondary-launch",
      payload: { kind: "open_settings" },
    }),
  );
  await delay(700);

  const opened = await main.evaluate(() =>
    Boolean(document.querySelector("[data-testid=settings-page]")),
  );
  if (!opened) failure = "the tray settings intent did not open the settings surface";

  const report = await main.evaluate(() => {
    const doc = document.documentElement;
    const pane = document.querySelector(".content");
    const grid = document.querySelector("[data-testid=settings-grid]");
    const cards = grid ? [...grid.querySelectorAll("section")] : [];
    const paneTop = pane ? pane.getBoundingClientRect().top : 0;
    const overflowing = [...document.querySelectorAll("*")].filter(
      (element) =>
        element !== pane &&
        element.scrollHeight > element.clientHeight + 1 &&
        element.clientHeight > 0,
    );
    return {
      viewport: { width: window.innerWidth, height: window.innerHeight },
      contentHeight: pane?.clientHeight ?? null,
      lastCardBottom: cards.length
        ? Math.round(
            Math.max(...cards.map((card) => card.getBoundingClientRect().bottom)) - paneTop,
          )
        : null,
      paneOverflows: pane ? pane.scrollHeight > pane.clientHeight + 1 : null,
      horizontalOverflow: doc.scrollWidth > window.innerWidth + 1,
      overflowingElements: overflowing.map((element) => ({
        tag: element.tagName.toLowerCase(),
        className: element.className?.toString().slice(0, 60) ?? "",
      })),
    };
  });

  const shot = resolve(
    outDir,
    `settings-${width}x${height}-${fontScale}${dark ? "-dark" : ""}.png`,
  );
  await main.screenshot({ path: shot });

  if (report.horizontalOverflow) failure = "the settings surface overflows horizontally";
  if (report.overflowingElements.length > 0) {
    failure = "an element inside the settings surface overflows its box";
  }
  if (fontScale === 100 && width === 1080 && height === 740 && report.paneOverflows) {
    failure = "the settings surface scrolls at the default window size";
  }

  await writeFile(resolve(outDir, "report.json"), JSON.stringify(report, null, 2));
  console.info(JSON.stringify(report, null, 2));
  console.info(`SCREENSHOT ${shot}`);
} finally {
  if (browser) await browser.close().catch(() => {});
  app.kill();
}

if (failure) {
  console.error(`FAIL: ${failure}`);
  process.exitCode = 1;
}
