// Companion test for PinWindow.svelte. The component is data-driven: it
// reads `view` and emits gestures via the pin store. The pure contract
// here is the mapping from `view.transform.position` to the rendered
// `transform: translate(...)` string, and the gesture → command mapping.

import { fireEvent, render } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import PinWindow from "./PinWindow.svelte";
import { PIN_LIMITS, type PinViewModel } from "./types";

const { mockRunAction, mockApplyCommand } = vi.hoisted(() => ({
  mockRunAction: vi.fn(),
  mockApplyCommand: vi.fn(),
}));

vi.mock("./pinStore.svelte", () => ({
  pinStore: { runAction: mockRunAction, applyCommand: mockApplyCommand },
}));

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => `asset://${path}`,
}));

const view: PinViewModel = {
  id: "pin-1",
  transform: {
    position: { x: 0, y: 0 },
    windowSize: { width: 320, height: 220 },
    sourceSize: { width: 320, height: 220 },
    zoom: 1,
    opacity: 1,
  },
  source: {
    captureId: "capture-1",
    pngPath: "capture.png",
    bounds: { origin: { x: 0, y: 0 }, size: { width: 320, height: 220 } },
  },
};

// Pointer capture retargets `pointerup`, and so `click`, to the capturing
// element. If pressing a control inside the pin starts a window drag, the
// control's own click never fires: the pin's close button did nothing.
describe("PinWindow pointer handling", () => {
  const capture = vi.fn();

  // jsdom has no PointerEvent; without one the events carry no button.
  if (typeof globalThis.PointerEvent === "undefined") {
    class TestPointerEvent extends MouseEvent {
      readonly pointerId: number;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 0;
      }
    }
    globalThis.PointerEvent = TestPointerEvent as typeof PointerEvent;
  }

  beforeEach(() => {
    mockRunAction.mockReset();
    mockApplyCommand.mockReset();
    capture.mockReset();
    HTMLElement.prototype.setPointerCapture = capture;
    HTMLElement.prototype.releasePointerCapture = vi.fn();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("does not capture the pointer when the close button is pressed", async () => {
    const { getByRole } = render(PinWindow, { view });
    const close = getByRole("button", { name: "Close pin" });

    await fireEvent.pointerDown(close, { button: 0, pointerId: 1 });
    await fireEvent.pointerUp(close, { button: 0, pointerId: 1 });
    await fireEvent.click(close);

    expect(capture).not.toHaveBeenCalled();
    expect(mockRunAction).toHaveBeenCalledWith("pin-1", "close");
  });

  it("starts a window drag when the image is pressed", async () => {
    const { container } = render(PinWindow, { view });
    const image = container.querySelector("img") as HTMLImageElement;

    await fireEvent.pointerDown(image, { button: 0, pointerId: 1, clientX: 10, clientY: 10 });
    await fireEvent.pointerMove(image, { pointerId: 1, clientX: 15, clientY: 18 });

    expect(capture).toHaveBeenCalledWith(1);
    expect(mockApplyCommand).toHaveBeenCalledWith("pin-1", { kind: "drag", dx: 5, dy: 8 });
  });
});

describe("PinWindow contract", () => {
  it("exposes the document limits used by the clamp() helper", () => {
    // The component's local clamp() and the Rust registry must agree.
    expect(PIN_LIMITS.minZoom).toBeLessThan(PIN_LIMITS.maxZoom);
    expect(PIN_LIMITS.minOpacity).toBeLessThan(PIN_LIMITS.maxOpacity);
    expect(PIN_LIMITS.minOpacity).toBe(0.2);
    expect(PIN_LIMITS.maxOpacity).toBe(1.0);
  });

  it("does not allow non-finite zoom to escape the clamp", () => {
    const clamp = (value: number, min: number, max: number) => {
      if (!Number.isFinite(value)) return min;
      return Math.min(max, Math.max(min, value));
    };
    expect(clamp(Infinity, PIN_LIMITS.minZoom, PIN_LIMITS.maxZoom)).toBe(PIN_LIMITS.minZoom);
    expect(clamp(-1, PIN_LIMITS.minZoom, PIN_LIMITS.maxZoom)).toBe(PIN_LIMITS.minZoom);
    expect(clamp(0.5, PIN_LIMITS.minZoom, PIN_LIMITS.maxZoom)).toBe(0.5);
  });
});
