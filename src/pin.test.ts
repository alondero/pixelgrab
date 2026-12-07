// The pin window entrypoint must mount the pin image and follow pushed
// view-model updates. It once shipped as a plain `.ts` module, so its
// `$state` was never compiled: the window threw on load and stayed blank.

import { beforeEach, describe, expect, it, vi } from "vitest";

import type { PinViewModel } from "$lib/pin/types";

const mockGetPin = vi.fn();
const mockListen = vi.fn();

vi.mock("$lib/pin/commands", () => ({
  getPin: mockGetPin,
  applyPinCommand: vi.fn(),
  closePin: vi.fn(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: mockListen,
}));

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => `asset://${path}`,
  invoke: vi.fn(),
}));

function view(pngPath: string): PinViewModel {
  return {
    id: "pin-1",
    transform: {
      position: { x: 10, y: 20 },
      windowSize: { width: 320, height: 220 },
      sourceSize: { width: 320, height: 220 },
      zoom: 1,
      opacity: 1,
    },
    source: {
      captureId: "capture-1",
      pngPath,
      bounds: { origin: { x: 0, y: 0 }, size: { width: 320, height: 220 } },
    },
  };
}

describe("pin window entrypoint", () => {
  beforeEach(() => {
    vi.resetModules();
    mockGetPin.mockReset();
    mockListen.mockReset();
    mockListen.mockResolvedValue(() => {});
    document.body.innerHTML = '<div id="pin"></div>';
    window.history.replaceState({}, "", "/pin.html?id=pin-1");
  });

  it("renders the pinned capture and follows view-model updates", async () => {
    mockGetPin.mockResolvedValue({ status: "ok", data: view("first.png") });

    await import("./pin.svelte");
    // resetModules gives the entrypoint a fresh Svelte runtime; flush that one.
    const { flushSync } = await import("svelte");
    flushSync();

    expect(mockGetPin).toHaveBeenCalledWith("pin-1");
    expect(document.querySelector("img")?.getAttribute("src")).toBe("asset://first.png");

    const [event, handler] = mockListen.mock.calls[0] as [
      string,
      (event: { payload: PinViewModel }) => void,
    ];
    expect(event).toBe("pixelgrab://pin-viewmodel");
    handler({ payload: view("second.png") });
    flushSync();

    expect(document.querySelector("img")?.getAttribute("src")).toBe("asset://second.png");
  });
});
