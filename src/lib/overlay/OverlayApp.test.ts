// Verify the overlay window's mount + live-capture behaviour.
//
// Issue #60 collapsed the reveal contract into one backend seam
// (`show_over_virtual_desktop` → `overlay_mounted`), so the frontend's
// only job on mount is to read the snapshot — it never has to drive a
// `Ready -> Selecting` transition.
//
// Issue #63 regression: the overlay webview is pre-allocated at boot
// and stays alive (hidden) between captures. A mount-time-only
// snapshot read means the SECOND capture never reaches the page — the
// window is revealed with stale "No capture yet" content and the
// session wedges in `Selecting`. The backend therefore emits
// `pixelgrab://capture-ready` with the fresh capture; these tests pin
// that contract.

import { describe, it, expect, vi, beforeEach } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import type { PhysicalBounds } from "$lib/ipc/types";
const stageProps = vi.hoisted(() => ({
  current: null as null | {
    assetUrl: string;
    recordMode?: boolean;
    onSelectionChange: (bounds: PhysicalBounds | null) => void;
    onSelectionComplete: (bounds: PhysicalBounds, editRequested: boolean) => void;
    onCommit: (target?: "shelf" | "clipboard") => void;
    onSaveAs: () => void;
  },
}));

// Track every IPC call so we can assert on the orchestration order.
const requestOverlay = vi.fn();
const getSessionSnapshot = vi.fn();
const requestCommit = vi.fn();
const requestCancel = vi.fn();
const saveCaptureAs = vi.fn();
const showMainWindow = vi.fn();
const getMonitorLayout = vi.fn();
const startRegionRecording = vi.fn();
const listen = vi.fn();

// The mock both records `listen` calls (for assertion) and registers
// handlers into a map so tests can fire backend events directly.
type Handler = (event: { payload: unknown }) => void;
const listeners = new Map<string, Handler[]>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: (...args: unknown[]) => listen(...args),
  emit: vi.fn().mockResolvedValue(undefined),
}));

vi.mock("$lib/ipc/commands", () => ({
  requestOverlay: (...args: unknown[]) => requestOverlay(...args),
  getSessionSnapshot: (...args: unknown[]) => getSessionSnapshot(...args),
  requestCommit: (...args: unknown[]) => requestCommit(...args),
  requestCancel: (...args: unknown[]) => requestCancel(...args),
  saveCaptureAs: (...args: unknown[]) => saveCaptureAs(...args),
  showMainWindow: (...args: unknown[]) => showMainWindow(...args),
  getMonitorLayout: (...args: unknown[]) => getMonitorLayout(...args),
  startRegionRecording: (...args: unknown[]) => startRegionRecording(...args),
}));

// Konva requires an HTMLCanvasElement.getContext that jsdom does not
// implement. Stub the stage out so the overlay mount still exercises
// the lifecycle above the canvas.
vi.mock("$lib/overlay/KonvaStage.svelte", () => ({
  default: (_anchor: unknown, props: NonNullable<typeof stageProps.current>) => {
    stageProps.current = props;
  },
}));

import OverlayApp from "./OverlayApp.svelte";
import { annotationStore } from "$lib/annotation/store.svelte";

const REGION = { origin: { x: 100, y: 60 }, size: { width: 320, height: 240 } };

/// Deliver a native capture-ready event, as a hotkey, tray or companion
/// capture would.
function publishCapture(captureId: string, mode?: "image" | "video") {
  listeners.get("pixelgrab://capture-ready")?.[0]({
    payload: {
      capture: {
        captureId,
        assetUrl: "data:image/png;base64,AAAA",
        bounds: { origin: { x: 0, y: 0 }, size: { width: 1920, height: 1080 } },
        format: "virtual_desktop",
        capturedAtMs: 0,
        ...(mode ? { mode } : {}),
      },
    },
  });
}

async function renderWithCapture(mode?: "image" | "video") {
  const view = render(OverlayApp);
  await waitFor(() => expect(getSessionSnapshot).toHaveBeenCalled());
  publishCapture(`capture-${Math.random()}`, mode);
  await waitFor(() => expect(stageProps.current).not.toBeNull());
  return view;
}

function modeRadio(name: "Screenshot" | "Video") {
  return screen.getByRole("radio", { name: new RegExp(`^${name}`) });
}

describe("OverlayApp", () => {
  beforeEach(() => {
    listeners.clear();
    stageProps.current = null;
    annotationStore.reset();
    requestOverlay.mockReset();
    getSessionSnapshot.mockReset();
    requestCommit.mockReset();
    requestCommit.mockResolvedValue({ status: "ok", data: { outcome: {} } });
    requestCancel.mockReset();
    saveCaptureAs.mockReset();
    showMainWindow.mockReset().mockResolvedValue({ status: "ok", data: null });
    getMonitorLayout.mockReset().mockResolvedValue({
      status: "ok",
      data: {
        monitors: [
          {
            id: "m1",
            label: "m1",
            isPrimary: true,
            bounds: { origin: { x: 0, y: 0 }, size: { width: 1920, height: 1080 } },
            scaleFactor: 1,
            workArea: { origin: { x: 0, y: 0 }, size: { width: 1920, height: 1080 } },
          },
        ],
      },
    });
    startRegionRecording
      .mockReset()
      .mockResolvedValue({ status: "ok", data: { recordingId: "r1" } });
    listen.mockReset().mockImplementation((name: string, handler: Handler) => {
      const list = listeners.get(name) ?? [];
      list.push(handler);
      listeners.set(name, list);
      return Promise.resolve(() => {});
    });
    // Boot-time snapshot: no capture has happened yet.
    getSessionSnapshot.mockResolvedValue({
      status: "ok",
      data: { state: "idle", lastCapture: undefined, selection: null },
    });
  });

  it("shows a readable preparing message before the first capture arrives", async () => {
    // Review finding: the placeholder once read "Preparing screenshot? …",
    // which asks the user a question instead of describing the state.
    render(OverlayApp);
    const status = await screen.findByRole("status");
    expect(status.textContent?.trim()).toBe("Preparing screenshot… Press Esc to cancel.");
  });

  it("reads the session snapshot on mount without driving the state machine", async () => {
    render(OverlayApp);
    await waitFor(() => {
      expect(getSessionSnapshot).toHaveBeenCalled();
    });
    // Issue #60 acceptance criterion: the overlay must not call
    // `requestOverlay`. The backend's `show_over_virtual_desktop`
    // seam advances the session before the webview mounts.
    expect(requestOverlay).not.toHaveBeenCalled();
  });

  it("hydrates a pre-mounted overlay when native capture-ready arrives", async () => {
    render(OverlayApp);
    await waitFor(() => {
      expect(listen).toHaveBeenCalledWith("pixelgrab://capture-ready", expect.any(Function));
    });
    const handler = listen.mock.calls[0][1] as (event: {
      payload: {
        capture: {
          format: "virtual_desktop";
          bounds: { origin: { x: number; y: number }; size: { width: number; height: number } };
          assetUrl: string;
          captureId: string;
          capturedAtMs: number;
        };
      };
    }) => void;
    handler({
      payload: {
        capture: {
          format: "virtual_desktop",
          bounds: { origin: { x: 0, y: 0 }, size: { width: 800, height: 600 } },
          assetUrl: "data:image/png;base64,AAAA",
          captureId: "event-capture",
          capturedAtMs: 2,
        },
      },
    });
    await waitFor(() => {
      expect(stageProps.current?.assetUrl).toBe("data:image/png;base64,AAAA");
    });
  });

  it("commits a completed region immediately and accepts the next capture", async () => {
    render(OverlayApp);
    await waitFor(() => expect(getSessionSnapshot).toHaveBeenCalled());
    const bounds = { origin: { x: -50, y: 20 }, size: { width: 320, height: 240 } };
    const publish = (id: string) =>
      listeners.get("pixelgrab://capture-ready")?.[0]({
        payload: {
          capture: {
            captureId: id,
            assetUrl: "data:image/png;base64,AAAA",
            bounds,
            format: "virtual_desktop",
            capturedAtMs: 0,
          },
        },
      });
    publish("first");
    await waitFor(() => expect(stageProps.current).not.toBeNull());
    stageProps.current!.onSelectionComplete(bounds, false);
    await waitFor(() =>
      expect(requestCommit).toHaveBeenCalledWith({
        crop: bounds,
        annotations: [],
        toShelf: true,
        toClipboard: true,
        saveAs: false,
      }),
    );
    publish("second");
    await new Promise((resolve) => setTimeout(resolve, 0));
    stageProps.current!.onSelectionComplete(bounds, false);
    await waitFor(() => expect(requestCommit).toHaveBeenCalledTimes(2));
  });

  it("frames a region in video mode and records it only when Record is pressed", async () => {
    await renderWithCapture("video");
    expect(document.body.textContent).toContain("Drag to record");
    expect(modeRadio("Video")).toHaveAttribute("aria-checked", "true");
    expect(stageProps.current!.recordMode).toBe(true);

    stageProps.current!.onSelectionChange(REGION);
    stageProps.current!.onSelectionComplete(REGION, false);
    // Ready-to-record: nothing starts on release, the area can still move.
    const record = await screen.findByTestId("start-recording");
    expect(startRegionRecording).not.toHaveBeenCalled();
    expect(screen.queryByRole("toolbar")).not.toBeInTheDocument();

    await fireEvent.click(record);
    await waitFor(() =>
      expect(startRegionRecording).toHaveBeenCalledWith({ monitorId: "m1", region: REGION }),
    );
    expect(requestCommit).not.toHaveBeenCalled();
  });

  it("starts a framed recording with Enter but ignores still-only shortcuts", async () => {
    await renderWithCapture("video");
    stageProps.current!.onSelectionChange(REGION);
    stageProps.current!.onSelectionComplete(REGION, true);
    // Ctrl+C (clipboard) and Ctrl+S (save) have no video meaning.
    stageProps.current!.onCommit("clipboard");
    stageProps.current!.onSaveAs();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(startRegionRecording).not.toHaveBeenCalled();
    expect(saveCaptureAs).not.toHaveBeenCalled();
    // The stage reports Enter as a shelf commit.
    stageProps.current!.onCommit("shelf");
    await waitFor(() => expect(startRegionRecording).toHaveBeenCalledTimes(1));
    expect(requestCommit).not.toHaveBeenCalled();
  });

  it("offers a Screenshot / Video switch on every region capture", async () => {
    await renderWithCapture();
    const group = screen.getByRole("radiogroup", { name: "What to capture" });
    expect(group).toBeInTheDocument();
    expect(modeRadio("Screenshot")).toHaveAttribute("aria-checked", "true");
    expect(modeRadio("Video")).toHaveAttribute("aria-checked", "false");
    expect(stageProps.current!.recordMode).toBe(false);
    // Only the chosen mode is a tab stop; arrows move within the group.
    expect(modeRadio("Screenshot")).toHaveAttribute("tabindex", "0");
    expect(modeRadio("Video")).toHaveAttribute("tabindex", "-1");

    await fireEvent.click(modeRadio("Video"));
    expect(modeRadio("Video")).toHaveAttribute("aria-checked", "true");
    expect(modeRadio("Video")).toHaveAttribute("tabindex", "0");
    expect(stageProps.current!.recordMode).toBe(true);
    expect(document.body.textContent).toContain("Drag to record");
    // Edit before sharing is a still-only option.
    expect(screen.queryByRole("button", { name: /Edit before sharing/ })).not.toBeInTheDocument();
    expect(screen.getByTestId("mode-announcement").textContent).toContain("Video");

    // Releasing after switching frames the area instead of committing a still.
    stageProps.current!.onSelectionChange(REGION);
    stageProps.current!.onSelectionComplete(REGION, false);
    expect(await screen.findByTestId("start-recording")).toBeInTheDocument();
    expect(requestCommit).not.toHaveBeenCalled();
  });

  it("switches mode with 1, 2 and M but not while typing or with a modifier", async () => {
    await renderWithCapture();
    await fireEvent.keyDown(window, { key: "2" });
    expect(modeRadio("Video")).toHaveAttribute("aria-checked", "true");
    await fireEvent.keyDown(window, { key: "1" });
    expect(modeRadio("Screenshot")).toHaveAttribute("aria-checked", "true");
    await fireEvent.keyDown(window, { key: "m" });
    expect(modeRadio("Video")).toHaveAttribute("aria-checked", "true");
    await fireEvent.keyDown(window, { key: "M" });
    expect(modeRadio("Screenshot")).toHaveAttribute("aria-checked", "true");

    await fireEvent.keyDown(window, { key: "2", ctrlKey: true });
    expect(modeRadio("Screenshot")).toHaveAttribute("aria-checked", "true");
    const field = document.createElement("textarea");
    document.body.appendChild(field);
    await fireEvent.keyDown(field, { key: "2" });
    expect(modeRadio("Screenshot")).toHaveAttribute("aria-checked", "true");
    field.remove();
  });

  it("moves between modes with the arrow keys without nudging the area", async () => {
    await renderWithCapture();
    const onWindowKey = vi.fn();
    window.addEventListener("keydown", onWindowKey);
    modeRadio("Screenshot").focus();
    await fireEvent.keyDown(modeRadio("Screenshot"), { key: "ArrowRight" });
    expect(modeRadio("Video")).toHaveAttribute("aria-checked", "true");
    expect(document.activeElement).toBe(modeRadio("Video"));
    // The stage listens on the window; the arrow must not reach it.
    expect(onWindowKey).not.toHaveBeenCalled();
    window.removeEventListener("keydown", onWindowKey);
  });

  it("records with Enter while the clicked mode switch still has focus", async () => {
    await renderWithCapture();
    stageProps.current!.onSelectionChange(REGION);
    stageProps.current!.onSelectionComplete(REGION, true);
    await fireEvent.click(modeRadio("Video"));
    modeRadio("Video").focus();
    // The stage ignores Enter on a button, so the switch must handle it.
    await fireEvent.keyDown(modeRadio("Video"), { key: "Enter" });
    await waitFor(() =>
      expect(startRegionRecording).toHaveBeenCalledWith({ monitorId: "m1", region: REGION }),
    );
    expect(requestCommit).not.toHaveBeenCalled();
  });

  it("finishes a screenshot with Enter while the mode switch has focus", async () => {
    await renderWithCapture("video");
    stageProps.current!.onSelectionChange(REGION);
    stageProps.current!.onSelectionComplete(REGION, false);
    await fireEvent.click(modeRadio("Screenshot"));
    expect(screen.getByTestId("mode-announcement").textContent).toBe(
      "Screenshot. Press Enter or Done to copy this area.",
    );
    modeRadio("Screenshot").focus();
    await fireEvent.keyDown(modeRadio("Screenshot"), { key: "Enter" });
    await waitFor(() => expect(requestCommit).toHaveBeenCalledTimes(1));
    expect(startRegionRecording).not.toHaveBeenCalled();
  });

  it("does nothing on Enter or Ctrl+Arrow at the switch without a reason to", async () => {
    await renderWithCapture();
    modeRadio("Screenshot").focus();
    // No area yet: nothing to record or copy.
    await fireEvent.keyDown(modeRadio("Screenshot"), { key: "Enter" });
    await fireEvent.keyDown(modeRadio("Screenshot"), { key: "ArrowRight", ctrlKey: true });
    expect(modeRadio("Screenshot")).toHaveAttribute("aria-checked", "true");
    expect(requestCommit).not.toHaveBeenCalled();
    expect(startRegionRecording).not.toHaveBeenCalled();
  });

  it("warns that reselecting a video area drops the screenshot's hidden annotations", async () => {
    await renderWithCapture();
    stageProps.current!.onSelectionChange(REGION);
    stageProps.current!.onSelectionComplete(REGION, true);
    annotationStore.beginDraft("rectangle", { x: 4, y: 4 });
    annotationStore.updateDraft({ x: 40, y: 40 });
    annotationStore.commitDraft();
    await fireEvent.keyDown(window, { key: "2" });
    expect((await screen.findByTestId("reselect-discards")).textContent).toContain(
      "discards the screenshot's 1 annotation",
    );
  });

  it("keeps the selection and annotations when switching to video and back", async () => {
    await renderWithCapture();
    stageProps.current!.onSelectionChange(REGION);
    stageProps.current!.onSelectionComplete(REGION, true);
    expect(await screen.findByRole("toolbar")).toBeInTheDocument();
    annotationStore.setTool("rectangle");
    annotationStore.beginDraft("rectangle", { x: 4, y: 4 });
    annotationStore.updateDraft({ x: 40, y: 40 });
    annotationStore.commitDraft();
    expect(annotationStore.annotations).toHaveLength(1);

    await fireEvent.keyDown(window, { key: "2" });
    // The selected area is now ready to record; the still's tools are gone
    // but its annotations are only hidden.
    expect(await screen.findByTestId("start-recording")).toBeInTheDocument();
    expect(screen.queryByRole("toolbar")).not.toBeInTheDocument();
    expect(stageProps.current!.recordMode).toBe(true);
    expect(annotationStore.annotations).toHaveLength(1);

    await fireEvent.keyDown(window, { key: "1" });
    expect(await screen.findByRole("toolbar")).toBeInTheDocument();
    expect(screen.queryByTestId("start-recording")).not.toBeInTheDocument();
    expect(annotationStore.annotations).toHaveLength(1);
    expect(requestCommit).not.toHaveBeenCalled();
    expect(startRegionRecording).not.toHaveBeenCalled();
  });

  it("starts each new capture in the mode its entrypoint asked for", async () => {
    await renderWithCapture();
    await fireEvent.click(modeRadio("Video"));
    publishCapture("next-hotkey-capture");
    await waitFor(() => expect(modeRadio("Screenshot")).toHaveAttribute("aria-checked", "true"));
    publishCapture("tray-record", "video");
    await waitFor(() => expect(modeRadio("Video")).toHaveAttribute("aria-checked", "true"));
  });

  it("centres the mode switch on the primary display", async () => {
    getMonitorLayout.mockResolvedValue({
      status: "ok",
      data: {
        monitors: [
          {
            id: "left",
            label: "left",
            isPrimary: false,
            bounds: { origin: { x: -1920, y: 0 }, size: { width: 1920, height: 1080 } },
            scaleFactor: 1,
            workArea: { origin: { x: -1920, y: 0 }, size: { width: 1920, height: 1080 } },
          },
          {
            id: "primary",
            label: "primary",
            isPrimary: true,
            bounds: { origin: { x: 0, y: 0 }, size: { width: 1920, height: 1080 } },
            scaleFactor: 1,
            workArea: { origin: { x: 0, y: 0 }, size: { width: 1920, height: 1080 } },
          },
        ],
      },
    });
    window.innerWidth = 1920;
    window.innerHeight = 540;
    render(OverlayApp);
    await waitFor(() => expect(getSessionSnapshot).toHaveBeenCalled());
    listeners.get("pixelgrab://capture-ready")?.[0]({
      payload: {
        capture: {
          captureId: "two-monitors",
          assetUrl: "data:image/png;base64,AAAA",
          bounds: { origin: { x: -1920, y: 0 }, size: { width: 3840, height: 1080 } },
          format: "virtual_desktop",
          capturedAtMs: 0,
        },
      },
    });
    // The overlay is 1920 CSS px wide over 3840 physical px, so the
    // primary display's centre is at 1440 CSS px, not the seam at 960.
    await waitFor(() => expect(screen.getByTestId("mode-bar").style.left).toBe("1440px"));
  });

  it("keeps the annotation tools available when Ctrl is held on release", async () => {
    render(OverlayApp);
    await waitFor(() => expect(getSessionSnapshot).toHaveBeenCalled());
    const bounds = { origin: { x: 0, y: 0 }, size: { width: 320, height: 240 } };
    listeners.get("pixelgrab://capture-ready")?.[0]({
      payload: {
        capture: {
          captureId: "edit",
          assetUrl: "data:image/png;base64,AAAA",
          bounds,
          format: "virtual_desktop",
          capturedAtMs: 0,
        },
      },
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    stageProps.current!.onSelectionComplete(bounds, true);
    expect(await screen.findByRole("toolbar")).toBeInTheDocument();
    expect(requestCommit).not.toHaveBeenCalled();
  });
});
