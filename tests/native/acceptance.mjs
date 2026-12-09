// Opt-in Windows acceptance against the packaged production binary, real IPC,
// real capture, Windows clipboard/dialogs and OLE. Never run this in CI.
import assert from "node:assert/strict";
import { spawn, execFile } from "node:child_process";
import { promisify } from "node:util";
import { mkdir, mkdtemp, readFile, access, copyFile } from "node:fs/promises";
import { resolve, join, dirname } from "node:path";
import { chromium } from "playwright";

const exec = promisify(execFile);
const binary = process.argv[2];
if (
  process.env.CI ||
  process.platform !== "win32" ||
  !binary ||
  !process.argv.includes("--real-desktop")
) {
  throw new Error("Usage: node tests/native/acceptance.mjs <pixelgrab.exe> --real-desktop");
}
const fixture = resolve("tests/native/windows-fixture.ps1");
await mkdir("fixtures/local", { recursive: true });
const root = await mkdtemp(resolve("fixtures/local/native-"));
const port = 9248;
const children = [];
const delay = (ms) => new Promise((done) => setTimeout(done, ms));
async function until(check, message) {
  for (let i = 0; i < 150; i++) {
    if (await check().catch(() => false)) return;
    await delay(100);
  }
  throw new Error(message);
}
function helperArgs(mode, args) {
  return [
    "-NoProfile",
    "-STA",
    "-ExecutionPolicy",
    "Bypass",
    "-File",
    fixture,
    "-Mode",
    mode,
    ...args,
  ];
}
function startHelper(mode, args) {
  const child = spawn("powershell.exe", helperArgs(mode, args), {
    windowsHide: true,
    stdio: "ignore",
  });
  children.push(child);
  return child;
}
async function helper(mode, args) {
  await exec("powershell.exe", helperArgs(mode, args), { windowsHide: true, timeout: 20000 });
}
const app = spawn(resolve(binary), [], {
  windowsHide: true,
  stdio: "ignore",
  env: {
    ...process.env,
    LOCALAPPDATA: root,
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
  },
});
children.push(app);
let browser;
try {
  await until(async () => {
    assert.equal(
      app.exitCode,
      null,
      "Another resident PixelGrab may own the single-instance lock; exit it first.",
    );
    const response = await fetch(`http://127.0.0.1:${port}/json/list`);
    return (await response.json()).filter((p) => p.url.includes("tauri.localhost")).length === 3;
  }, "Production WebViews did not start");
  browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
  const context = browser.contexts()[0];
  const main = context.pages().find((p) => p.url() === "http://tauri.localhost/");
  const overlay = context.pages().find((p) => p.url().endsWith("/overlay.html"));
  const shelf = context.pages().find((p) => p.url().endsWith("/shelf.html"));
  const errors = [];
  context.on("page", (page) => page.on("pageerror", (error) => errors.push(error.message)));
  for (const page of context.pages()) page.on("pageerror", (error) => errors.push(error.message));
  const invoke = (page, command, args = {}) =>
    page.evaluate(({ command, args }) => window.__TAURI_INTERNALS__.invoke(command, args), {
      command,
      args,
    });
  const queue = async () => (await invoke(main, "get_shelf_queue_snapshot")).data;
  const cards = async () => {
    const q = await queue();
    return q.cards.concat(q.overflow);
  };
  const visible = (page, label) => invoke(page, "plugin:window|is_visible", { label });
  async function capture(full = false, hotkey = false) {
    const before = await overlay.locator("[data-testid=overlay]").getAttribute("data-capture-id");
    const count = (await cards()).length;
    const marker = join(root, `desktop-${count}-${Date.now()}`);
    const cover = startHelper("desktop", ["-OutputPath", marker, "-AppId", String(app.pid)]);
    try {
      await until(async () => {
        const ready = await access(`${marker}.ready`).then(
          () => true,
          () => false,
        );
        const unavailable = await access(`${marker}.unavailable`).then(
          () => true,
          () => false,
        );
        return ready || unavailable;
      }, "Desktop fixture did not start");
      const unavailable = await access(`${marker}.unavailable`).then(
        () => true,
        () => false,
      );
      assert.equal(
        unavailable,
        false,
        "Windows cannot read the controlled desktop; wake/connect the display before native acceptance",
      );
      if (hotkey) await helper("hotkey", []);
      else
        await main
          .getByRole("button", { name: full ? "Full screen" : "Capture area", exact: true })
          .evaluate((button) => button.click());
      if (full)
        await until(
          async () => (await cards()).length === count + 1,
          "Full-screen delivery failed",
        );
      else {
        await overlay.waitForFunction(
          (old) => {
            const current = document
              .querySelector("[data-testid=overlay]")
              ?.getAttribute("data-capture-id");
            return (
              current && current !== old && document.querySelector('[data-image-state="ready"]')
            );
          },
          before,
          { timeout: 15000 },
        );
      }
    } catch (error) {
      app.kill();
      await until(
        async () => app.exitCode !== null || app.signalCode !== null,
        "Test app did not stop after capture failure",
      );
      throw error;
    } finally {
      cover.kill();
    }
  }
  async function select(edit) {
    if (edit) await overlay.keyboard.down("Control");
    await overlay.mouse.move(100, 150);
    await overlay.mouse.down();
    await overlay.mouse.move(420, 370, { steps: 12 });
    await overlay.mouse.up();
    if (edit) await overlay.keyboard.up("Control");
  }
  async function compareImages(pathA, pathB) {
    const urls = await Promise.all(
      [pathA, pathB].map(
        async (path) => `data:image/png;base64,${(await readFile(path)).toString("base64")}`,
      ),
    );
    const result = await main.evaluate(async (sources) => {
      const decoded = await Promise.all(
        sources.map(async (src) => {
          const image = new Image();
          image.src = src;
          await image.decode();
          const canvas = document.createElement("canvas");
          canvas.width = image.width;
          canvas.height = image.height;
          const ctx = canvas.getContext("2d");
          ctx.drawImage(image, 0, 0);
          return {
            width: image.width,
            height: image.height,
            data: ctx.getImageData(0, 0, image.width, image.height).data,
          };
        }),
      );
      return (
        decoded[0].width === decoded[1].width &&
        decoded[0].height === decoded[1].height &&
        decoded[0].data.every((value, index) => value === decoded[1].data[index])
      );
    }, urls);
    assert.equal(result, true, "Exported image pixels differ");
  }

  async function checkFixture(path, annotated) {
    const src = `data:image/png;base64,${(await readFile(path)).toString("base64")}`;
    const pixels = await main.evaluate(async (source) => {
      const image = new Image();
      image.src = source;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.width;
      canvas.height = image.height;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(image, 0, 0);
      const data = ctx.getImageData(0, 0, image.width, image.height).data;
      let red = 0;
      for (let i = 0; i < data.length; i += 4) {
        if (data[i] === 229 && data[i + 1] === 59 && data[i + 2] === 59) red++;
      }
      return { width: image.width, height: image.height, first: [...data.slice(0, 4)], red };
    }, src);
    const scale = await overlay.evaluate(() => devicePixelRatio);
    assert.equal(pixels.width, Math.round(320 * scale));
    assert.equal(pixels.height, Math.round(220 * scale));
    assert.deepEqual(
      pixels.first,
      [255, 127, 80, 255],
      "Capture must contain the known coral desktop fixture",
    );
    assert.equal(pixels.red > 0, annotated, "Rectangle pixels must match the editable scene");
  }

  // --- native OLE drag into a controlled receiver ------------------------
  // Drags `surface` from the shelf onto a topmost WinForms receiver and
  // returns the first dropped file path.
  async function dragToReceiver(surface) {
    const dropResult = join(root, `drop-${Date.now()}.json`);
    const receiver = startHelper("receiver", ["-OutputPath", dropResult]);
    try {
      await until(async () => {
        await access(`${dropResult}.ready`);
        return true;
      }, "Drop receiver did not start");
      const position = await invoke(shelf, "plugin:window|outer_position", { label: "shelf" });
      const box = await surface.boundingBox();
      assert.ok(box, "The card to drag is not visible on the shelf");
      const dpr = await shelf.evaluate(() => devicePixelRatio);
      const fromX = String(Math.round(position.x + (box.x + box.width / 2) * dpr));
      const fromY = String(Math.round(position.y + (box.y + 40) * dpr));
      const ownerAt = async (x, y) => {
        const { stdout } = await exec("powershell.exe", helperArgs("owner", ["-X", x, "-Y", y]), {
          windowsHide: true,
        });
        return Number(stdout.trim());
      };
      // A Windows notification toast can sit over the shelf's corner; wait
      // for it to time out so the press reaches the shelf.
      try {
        await until(async () => (await ownerAt(fromX, fromY)) === app.pid, "covered");
      } catch {
        const owner = await ownerAt(fromX, fromY);
        const { stdout } = await exec(
          "powershell.exe",
          ["-NoProfile", "-Command", `(Get-Process -Id ${owner}).ProcessName`],
          { windowsHide: true },
        ).catch(() => ({ stdout: "unknown" }));
        throw new Error(
          `The shelf card at (${fromX}, ${fromY}) is covered by ${stdout.trim()} (pid ${owner}); ` +
            "dismiss any Windows notification and rerun",
        );
      }
      // Never drop into the user's own applications: the receiver must own the target.
      await until(
        async () => (await ownerAt("300", "220")) === receiver.pid,
        "The drop receiver is not the window under the drop point",
      );
      await helper("drag", ["-X", fromX, "-Y", fromY, "-ToX", "300", "-ToY", "220"]);
      await until(async () => {
        await access(dropResult);
        return true;
      }, "Native OLE drop did not deliver a file");
      const dropped = JSON.parse(await readFile(dropResult, "utf8"));
      return Array.isArray(dropped) ? dropped[0] : dropped;
    } finally {
      receiver.kill();
    }
  }

  // --- video delivery: Copy and drag hand over the MP4 itself -------------
  async function deliverRecordedVideo(card) {
    const sameFile = (a, b) =>
      a.replaceAll("/", "\\").toLowerCase() === b.replaceAll("/", "\\").toLowerCase();
    const copied = await invoke(main, "copy_shelf_card", { payload: { shelfId: card.shelfId } });
    assert.equal(copied.status, "ok", `Copy failed: ${JSON.stringify(copied)}`);
    const listing = join(root, `clipboard-files-${Date.now()}.json`);
    await helper("files", ["-OutputPath", listing]);
    const files = JSON.parse(await readFile(listing, "utf8"));
    const list = Array.isArray(files) ? files : [files];
    assert.equal(list.length, 1, "Copy must place exactly one file on the clipboard");
    assert.ok(sameFile(list[0], card.mediaPath), "Copy must place the MP4, not its thumbnail");

    const dropped = await dragToReceiver(
      shelf.locator(`[data-shelf-id="${card.shelfId}"]`).getByTestId("shelf-drag-surface"),
    );
    assert.ok(sameFile(dropped, card.mediaPath), "Dragging a video must drop its MP4 file");
    assert.equal((await readFile(dropped)).subarray(4, 8).toString("latin1"), "ftyp");
    console.info("PASS video card Copy and drag deliver the MP4 file to Windows applications");
  }

  // --- region video recording -------------------------------------------
  async function recordRegionVideo() {
    const existing = new Set((await cards()).map((c) => c.shelfId));
    const before = existing.size;
    const marker = join(root, `desktop-rec-${before}-${Date.now()}`);
    const cover = startHelper("desktop", ["-OutputPath", marker, "-AppId", String(app.pid)]);
    try {
      await until(async () => {
        const ready = await access(`${marker}.ready`).then(
          () => true,
          () => false,
        );
        const unavailable = await access(`${marker}.unavailable`).then(
          () => true,
          () => false,
        );
        return ready || unavailable;
      }, "Desktop fixture did not start");
      const unavailable = await access(`${marker}.unavailable`).then(
        () => true,
        () => false,
      );
      assert.equal(
        unavailable,
        false,
        "Windows cannot read the controlled desktop; wake/connect the display before native acceptance",
      );

      // Select a region in video mode; resolves with the recording controls.
      async function startRecording() {
        await main.getByTestId("record-area").evaluate((button) => button.click());
        await overlay.waitForFunction(() => document.body.textContent.includes("Drag to record"), {
          timeout: 20000,
        });
        assert.equal(
          await overlay.getByTestId("capture-mode-video").getAttribute("aria-checked"),
          "true",
          "Record video must open the overlay with Video chosen in the mode switch",
        );
        await overlay.mouse.move(120, 160);
        await overlay.mouse.down();
        await overlay.mouse.move(440, 380, { steps: 14 });
        await overlay.mouse.up();
        // Ready-to-record: the release frames the area; Record starts it.
        await overlay.getByTestId("start-recording").click();
        const live = () =>
          context.pages().find((p) => p.url().includes("recorder.html") && !p.isClosed());
        try {
          await until(async () => Boolean(live()), "Recording controls did not open");
        } catch (error) {
          // Report what the user would see; the overlay text carries any
          // start failure, and the status shows whether a recording began.
          const overlayText = await overlay
            .evaluate(() => document.body.innerText)
            .catch(() => "(overlay unavailable)");
          const status = await invoke(main, "get_region_recording_status").catch((e) => String(e));
          const pages = context.pages().map((p) => new URL(p.url()).pathname);
          throw new Error(
            `${error.message}; overlay: ${JSON.stringify(overlayText.slice(0, 300))}; ` +
              `status: ${JSON.stringify(status)}; pages: ${pages.join(", ")}`,
          );
        }
        const hud = live();
        await hud.getByTestId("recording-state").waitFor();
        return hud;
      }

      // Cancel discards the recording: no card, nothing left active.
      const cancelled = await startRecording();
      await delay(1000);
      await cancelled.getByTestId("recording-cancel").click();
      await until(async () => cancelled.isClosed(), "Cancel did not close the recording controls");
      assert.equal((await invoke(main, "get_region_recording_status")).data, null);
      await delay(1000);
      assert.equal(
        (await cards()).length,
        before,
        "A cancelled recording must not reach the shelf",
      );
      console.info("PASS cancelled region recording is discarded without a shelf card");

      // Record, pause, resume, stop: paused time must not reach the video.
      const hud = await startRecording();
      const started = Date.now();
      await delay(1200);
      await hud.getByTestId("recording-pause").click();
      await hud.waitForFunction(
        () => document.querySelector("[data-testid=recording-state]")?.textContent === "PAUSED",
      );
      const pausedAt = Date.now();
      await delay(1500);
      await hud.getByTestId("recording-pause").click();
      await hud.waitForFunction(
        () => document.querySelector("[data-testid=recording-state]")?.textContent === "REC",
      );
      const pausedMs = Date.now() - pausedAt;
      await delay(1200);
      await hud.getByTestId("recording-stop").click();
      const wallMs = Date.now() - started;
      await until(
        async () => (await cards()).length === before + 1,
        "Recorded video was not delivered",
      );

      // The shelf queue is newest-first, so select the card that is new.
      const card = (await cards()).find((c) => !existing.has(c.shelfId));
      assert.equal(card.mediaKind, "video", "Shelf card must be a video");
      assert.ok(card.durationMs >= 500, "Recorded video must have a real duration");
      assert.ok(card.mediaPath, "Video card must carry the MP4 path");

      const mp4 = await readFile(card.mediaPath);
      assert.ok(mp4.length > 1024, "Recorded MP4 is too small to hold real frames");
      assert.equal(
        mp4.subarray(4, 8).toString("latin1"),
        "ftyp",
        "MP4 must start with an ftyp box",
      );
      assert.ok(mp4.includes(Buffer.from("moov")), "MP4 must contain a moov box");
      assert.ok(mp4.includes(Buffer.from("avc1")), "MP4 must contain an H.264 sample entry");
      // A still screen must still record for its real duration: read the
      // playback length from the movie header rather than trusting the card.
      const mvhd = mp4.indexOf(Buffer.from("mvhd"));
      assert.ok(mvhd > 0, "MP4 must contain a movie header");
      const v1 = mp4[mvhd + 4] === 1;
      const timescale = mp4.readUInt32BE(mvhd + (v1 ? 24 : 16));
      const units = v1 ? Number(mp4.readBigUInt64BE(mvhd + 28)) : mp4.readUInt32BE(mvhd + 20);
      const playbackMs = (units / timescale) * 1000;
      assert.ok(playbackMs >= 1500, `MP4 must play for the recorded time, got ${playbackMs} ms`);
      assert.ok(
        playbackMs <= wallMs - pausedMs + 500,
        `Paused time must be excluded: plays ${playbackMs} ms of ${wallMs} ms with ${pausedMs} ms paused`,
      );
      await copyFile(card.mediaPath, join(root, "recording.mp4"));
      console.info(
        `recording: ${mp4.length} bytes, plays ${Math.round(playbackMs)} ms, card ${card.durationMs} ms, wall ${wallMs} ms, paused ${pausedMs} ms`,
      );

      // The thumbnail is a real PNG of the recorded screen content.
      const thumb = await readFile(card.pngPath);
      assert.equal(thumb.subarray(1, 4).toString("latin1"), "PNG", "Thumbnail must be a PNG");
      const coral = await main.evaluate(
        async (source) => {
          const image = new Image();
          image.src = source;
          await image.decode();
          const canvas = document.createElement("canvas");
          canvas.width = image.width;
          canvas.height = image.height;
          const ctx = canvas.getContext("2d");
          ctx.drawImage(image, 0, 0);
          const data = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
          let coralPixels = 0;
          let total = 0;
          for (let i = 0; i < data.length; i += 4) {
            total += 1;
            if (
              Math.abs(data[i] - 255) < 24 &&
              Math.abs(data[i + 1] - 127) < 24 &&
              Math.abs(data[i + 2] - 80) < 24
            ) {
              coralPixels += 1;
            }
          }
          return { ratio: total === 0 ? 0 : coralPixels / total, width: canvas.width };
        },
        `data:image/png;base64,${thumb.toString("base64")}`,
      );
      assert.ok(coral.ratio > 0.5, `Thumbnail must show the recorded desktop, got ${coral.ratio}`);
      console.info(
        "PASS region video recording produced a playable H.264 MP4 and a first-frame thumbnail of the recorded desktop",
      );
      return card;
    } finally {
      cover.kill();
    }
  }

  // `--only=recording` runs the self-contained video block on its own, so a
  // failure in an unrelated block cannot hide the recording result.
  if (process.argv.includes("--only=recording")) {
    await deliverRecordedVideo(await recordRegionVideo());
  } else {
    await capture();
    // Cross the actual display-watcher interval before selecting. This failed
    // in the original production adapter with "no frozen frame available".
    await delay(3500);
    await select(true);
    await overlay.getByTestId("tool-rectangle").click();
    await overlay.mouse.move(135, 185);
    await overlay.mouse.down();
    await overlay.mouse.move(350, 310, { steps: 8 });
    await overlay.mouse.up();
    await overlay.getByTestId("undo").click();
    await overlay.getByTestId("redo").click();
    assert.match(await overlay.getByTestId("selection").innerText(), /1 annotation/);
    await overlay.getByRole("button", { name: /^Save/ }).click();
    try {
      await helper("cancel", ["-AppId", String(app.pid)]);
    } catch (error) {
      console.info("Overlay Save As feedback:", await overlay.locator(".error").allTextContents());
      throw error;
    }
    await overlay.getByRole("button", { name: /^Save/ }).click();
    const overlaySaved = join(root, "overlay.png");
    await helper("save", ["-AppId", String(app.pid), "-OutputPath", overlaySaved]);
    await overlay.getByTestId("save-as-success").waitFor();
    await overlay.getByRole("button", { name: /Done/ }).click();
    await until(async () => (await cards()).length === 1, "Annotated capture was not delivered");
    assert.equal(await visible(overlay, "overlay"), false);
    assert.equal(await visible(main, "main"), false);
    assert.equal(await visible(shelf, "shelf"), true);
    await shelf.screenshot({ path: join(root, "floating-thumbnail.png") });
    const first = (await cards())[0];
    await checkFixture(first.pngPath, true);
    const original = await readFile(first.pngPath);
    await compareImages(overlaySaved, first.pngPath);
    const clipboard = join(root, "clipboard.png");
    await helper("clipboard", ["-OutputPath", clipboard]);
    await compareImages(clipboard, first.pngPath);
    console.info(
      "PASS delayed selection, annotation, undo/redo, Save As cancel/save, commit, clipboard pixels and floating thumbnail",
    );

    await shelf.getByTestId("shelf-edit").first().click();
    await main.locator('[data-image-state="ready"]').waitFor();
    await invoke(main, "plugin:window|set_size", {
      label: "main",
      value: { Logical: { width: 320, height: 680 } },
    });
    await main.waitForFunction(() => innerWidth <= 320);
    assert.equal(
      await main.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1),
      true,
      "Editor controls must fit a 320px window",
    );
    await invoke(main, "plugin:window|set_size", {
      label: "main",
      value: { Logical: { width: 840, height: 680 } },
    });
    await main.waitForFunction(() => innerWidth >= 830);
    // The canvas HUD replaced the old zoom buttons: "Actual size 100%"
    // sets an explicit zoom and Ctrl+0 returns to the fit-to-viewport
    // scale.
    await main.getByRole("button", { name: "Actual size 100%" }).click();
    await main.keyboard.press("Control+0");
    await main.keyboard.press("Control+a");
    await main.keyboard.press("Delete");
    await main.getByRole("button", { name: /Save as/ }).click();
    const revisionSaved = join(root, "revision.png");
    await helper("save", ["-AppId", String(app.pid), "-OutputPath", revisionSaved]);
    await until(async () => {
      await access(revisionSaved);
      return true;
    }, "Revision Save As failed");
    await checkFixture(revisionSaved, false);
    await compareImages(revisionSaved, join(dirname(first.pngPath), "source.png"));
    assert.deepEqual(
      await readFile(first.pngPath),
      original,
      "Editing must not mutate the original capture",
    );
    await main.getByRole("button", { name: /Copy and close/ }).click();
    await until(async () => (await cards()).length === 2, "Revision commit failed");
    assert.equal(await visible(main, "main"), false);
    console.info(
      "PASS thumbnail edit, editable-source round trip, zoom, editor Save As and copy/close",
    );

    await capture(false, true);
    await select(false);
    await until(async () => (await cards()).length === 3, "Subsequent area capture failed");
    await capture(true);
    assert.equal(await visible(overlay, "overlay"), false);
    console.info(
      "PASS subsequent area capture and full-screen capture deliver thumbnails without a main window",
    );

    await main
      .locator(`[data-shelf-id="${first.shelfId}"]`)
      .getByTestId("shelf-pin")
      .evaluate((button) => button.click());
    await until(
      async () => context.pages().some((p) => p.url().includes("pin.html")),
      "Pin window did not open",
    );
    const pin = context.pages().find((p) => p.url().includes("pin.html"));
    await pin.waitForSelector("img");
    await pin.getByRole("button", { name: "Close pin", exact: true }).click();
    await until(async () => pin.isClosed(), "Pin Close button did not close its native window");
    assert.deepEqual((await invoke(main, "list_pins")).data, []);
    console.info("PASS native pin window and close");

    const offered = await dragToReceiver(shelf.getByTestId("shelf-drag-surface").first());
    await access(offered);
    assert.equal((await cards()).length, 4, "Sharing must retain reusable thumbnails");
    assert.deepEqual(errors, []);
    console.info(
      "PASS real OLE drag to an external Windows drop target, readable PNG and retained thumbnails",
    );

    await deliverRecordedVideo(await recordRegionVideo());
  }
} finally {
  try {
    await browser?.close();
  } finally {
    app.kill();
    await until(
      async () => app.exitCode !== null || app.signalCode !== null,
      "Test app did not stop during cleanup",
    );
    for (const child of children.reverse()) child.kill();
  }
}
