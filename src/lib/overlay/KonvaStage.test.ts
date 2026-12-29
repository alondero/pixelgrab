import { describe, it, expect, vi, beforeEach } from "vitest";

const stageSize = vi.hoisted(() => vi.fn());
const callOrder = vi.hoisted(() => [] as string[]);
const drawnImageSizes = vi.hoisted(() => [] as Array<{ width: number; height: number }>);
const pointer = vi.hoisted(() => ({ x: 0, y: 0 }));
const fakeImage = vi.hoisted(() => ({ current: null as unknown }));
const rects = vi.hoisted(
  () => [] as Array<{ attrs: { stroke?: string }; shown: boolean; strokeColor: string }>,
);
const layers = vi.hoisted(() => [] as Array<{ shown: boolean }>);
const stageEvents = vi.hoisted(
  () =>
    new Map<
      string,
      (event: {
        target?: unknown;
        evt: { ctrlKey?: boolean; metaKey?: boolean; shiftKey?: boolean };
      }) => void
    >(),
);

vi.mock("konva", () => {
  class FakeStage {
    layers: FakeLayer[] = [];
    currentWidth = 100;
    currentHeight = 100;
    constructor(config?: { width?: number; height?: number }) {
      this.currentWidth = config?.width ?? 100;
      this.currentHeight = config?.height ?? 100;
    }
    add(layer: FakeLayer) {
      this.layers.push(layer);
    }
    on(
      name: string,
      handler: (event: {
        target?: unknown;
        evt: { ctrlKey?: boolean; metaKey?: boolean; shiftKey?: boolean };
      }) => void,
    ) {
      stageEvents.set(name, handler);
    }
    destroy() {}
    width() {
      return this.currentWidth;
    }
    height() {
      return this.currentHeight;
    }
    size(value: { width: number; height: number }) {
      this.currentWidth = value.width;
      this.currentHeight = value.height;
      callOrder.push("stage.size");
      stageSize(value);
      for (const layer of this.layers) {
        layer.draw();
      }
    }
    getPointerPosition() {
      return { ...pointer };
    }
    batchDraw() {}
  }
  class FakeLayer {
    children: unknown[] = [];
    shown = true;
    constructor() {
      layers.push(this);
    }
    visible(value?: boolean) {
      if (value !== undefined) this.shown = value;
      return this.shown;
    }
    add(child: unknown) {
      this.children.push(child);
    }
    draw() {
      for (const child of this.children) {
        if (child instanceof FakeImage) {
          drawnImageSizes.push({ ...child.currentSize });
        }
      }
    }
    batchDraw() {
      this.draw();
    }
    destroy() {}
    destroyChildren() {
      this.children = [];
    }
    position(_v?: { x: number; y: number }) {}
    scale(_v?: { x: number; y: number }) {}
  }
  class FakeImage {
    currentSize: { width: number; height: number };
    constructor(config?: { width?: number; height?: number }) {
      this.currentSize = { width: config?.width ?? 0, height: config?.height ?? 0 };
      fakeImage.current = this;
    }
    _set = vi.fn();
    on() {}
    width() {
      return this.currentSize.width;
    }
    height() {
      return this.currentSize.height;
    }
    size(value: { width: number; height: number }) {
      callOrder.push("image.size");
      this.currentSize = { ...value };
    }
  }
  class FakeRect {
    rect = { x: 0, y: 0, width: 0, height: 0 };
    shown = false;
    attrs: { stroke?: string };
    strokeColor: string;
    constructor(config?: { stroke?: string }) {
      this.attrs = { ...config };
      this.strokeColor = config?.stroke ?? "";
      rects.push(this);
    }
    stroke(value?: string) {
      if (value !== undefined) this.strokeColor = value;
      return this.strokeColor;
    }
    strokeWidth(_v?: number) {}
    x(_v?: number) {
      return this.rect.x;
    }
    y(_v?: number) {
      return this.rect.y;
    }
    width(_v?: number) {
      return this.rect.width;
    }
    height(_v?: number) {
      return this.rect.height;
    }
    position(value: { x: number; y: number }) {
      Object.assign(this.rect, value);
    }
    size(value: { width: number; height: number }) {
      Object.assign(this.rect, value);
    }
    visible(value?: boolean) {
      if (value !== undefined) this.shown = value;
      return this.shown;
    }
    points(_v?: number[]) {}
  }
  class FakeLine {
    points(_v?: number[]) {}
    visible(_v?: boolean) {}
  }
  class FakeGroup {
    add() {}
  }
  class FakeCircle {}
  class FakeText {}
  return {
    default: {
      Stage: FakeStage,
      Layer: FakeLayer,
      Image: FakeImage,
      Rect: FakeRect,
      Line: FakeLine,
      Group: FakeGroup,
      Circle: FakeCircle,
      Text: FakeText,
    },
  };
});

import { render, screen, fireEvent } from "@testing-library/svelte";
import KonvaStage from "./KonvaStage.svelte";
import { annotationStore } from "$lib/annotation/store.svelte";
import { readyPlayback } from "$lib/video/testing";

describe("KonvaStage", () => {
  beforeEach(() => {
    stageEvents.clear();
    callOrder.length = 0;
    drawnImageSizes.length = 0;
    fakeImage.current = null;
    rects.length = 0;
    layers.length = 0;
    annotationStore.reset();
  });
  it("offers a way out when the frozen image cannot load", async () => {
    const images: { onload?: () => void; onerror?: () => void; src?: string }[] = [];
    vi.stubGlobal(
      "Image",
      class {
        constructor() {
          images.push(this);
        }
      },
    );
    const onCancel = vi.fn();
    render(KonvaStage, {
      assetUrl: "data:image/png;base64,broken",
      bounds: { origin: { x: 0, y: 0 }, size: { width: 100, height: 100 } },
      stageWidth: 100,
      stageHeight: 100,
      onSelectionChange: vi.fn(),
      onCancel,
    });
    images[0].onerror?.();
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load the screenshot");
    await fireEvent.click(screen.getByRole("button", { name: "Close screenshot" }));
    expect(onCancel).toHaveBeenCalledOnce();
    vi.unstubAllGlobals();
  });
  it("renders the stage container", () => {
    const { container } = render(KonvaStage, {
      props: {
        assetUrl: "data:image/png;base64,AAAA",
        bounds: { origin: { x: 0, y: 0 }, size: { width: 1920, height: 1080 } },
        stageWidth: 960,
        stageHeight: 540,
        onSelectionChange: () => {},
      },
    });
    const stage = container.querySelector('[data-testid="konva-stage"]');
    expect(stage).toBeInTheDocument();
  });

  it("resizes the Konva canvas when the native viewport changes", async () => {
    stageSize.mockClear();
    const props = {
      assetUrl: "data:image/png;base64,AAAA",
      bounds: { origin: { x: 0, y: 0 }, size: { width: 2560, height: 1440 } },
      stageWidth: 1280,
      stageHeight: 720,
      onSelectionChange: () => {},
    };
    const { rerender } = render(KonvaStage, { props });
    await rerender({ ...props, stageWidth: 1600, stageHeight: 900 });
    expect(stageSize).toHaveBeenLastCalledWith({ width: 1600, height: 900 });
  });

  it("resizes imageNode before stage.size redraws the image layer on zoom or resize", async () => {
    const images: { onload?: () => void; onerror?: () => void; src?: string }[] = [];
    vi.stubGlobal(
      "Image",
      class {
        constructor() {
          images.push(this);
        }
      },
    );
    try {
      const props = {
        assetUrl: "data:image/png;base64,AAAA",
        bounds: { origin: { x: 0, y: 0 }, size: { width: 1600, height: 1200 } },
        stageWidth: 800,
        stageHeight: 600,
        fixedSelection: true,
        onSelectionChange: () => {},
      };
      const { rerender } = render(KonvaStage, { props });
      images[0].onload?.();
      expect(drawnImageSizes.at(-1)).toEqual({ width: 800, height: 600 });

      callOrder.length = 0;
      drawnImageSizes.length = 0;

      await rerender({ ...props, stageWidth: 1200, stageHeight: 900 });

      expect(callOrder.indexOf("image.size")).toBeGreaterThanOrEqual(0);
      expect(callOrder.indexOf("stage.size")).toBeGreaterThanOrEqual(0);
      expect(callOrder.indexOf("image.size")).toBeLessThan(callOrder.indexOf("stage.size"));
      expect(drawnImageSizes.at(-1)).toEqual({ width: 1200, height: 900 });
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it.each([false, true])(
    "finishes a real crop gesture with physical bounds and edit modifier %s",
    (ctrlKey) => {
      const onSelectionComplete = vi.fn();
      render(KonvaStage, {
        assetUrl: "data:image/png;base64,AAAA",
        bounds: { origin: { x: -100, y: 20 }, size: { width: 200, height: 200 } },
        stageWidth: 100,
        stageHeight: 100,
        onSelectionChange: vi.fn(),
        onSelectionComplete,
      });
      Object.assign(pointer, { x: 10, y: 10 });
      stageEvents.get("mousedown")!({ target: fakeImage.current, evt: {} });
      Object.assign(pointer, { x: 80, y: 60 });
      stageEvents.get("mousemove")!({ evt: {} });
      expect(onSelectionComplete).not.toHaveBeenCalled();
      stageEvents.get("mouseup")!({ evt: { ctrlKey, metaKey: false } });
      expect(onSelectionComplete).toHaveBeenCalledWith(
        { origin: { x: -80, y: 40 }, size: { width: 140, height: 100 } },
        ctrlKey,
      );
    },
  );
  it("pauses a playing recording and only touches annotations on screen at that time", () => {
    const duration = 25_000;
    const { playback } = readyPlayback(duration, () => [
      { startMs: 0, endMs: duration, removed: false },
    ]);
    try {
      render(KonvaStage, {
        assetUrl: "",
        bounds: { origin: { x: 0, y: 0 }, size: { width: 100, height: 100 } },
        stageWidth: 100,
        stageHeight: 100,
        fixedSelection: true,
        onSelectionChange: vi.fn(),
        playback,
      });
      annotationStore.timeNewAnnotations(() => ({ startMs: 5_000, endMs: 8_000 }));
      annotationStore.beginDraft("line", { x: 10, y: 50 });
      annotationStore.updateDraft({ x: 90, y: 50 });
      annotationStore.commitDraft();
      annotationStore.setTool("select");
      Object.assign(pointer, { x: 50, y: 50 });
      const click = () => {
        stageEvents.get("mousedown")!({ evt: {} });
        stageEvents.get("mouseup")!({ evt: {} });
      };
      playback.play();
      click();
      expect(playback.playing).toBe(false);
      expect(annotationStore.selection.size).toBe(0);
      playback.seek(6_000);
      click();
      expect(annotationStore.selection.size).toBe(1);
      const before = JSON.stringify(annotationStore.annotations);
      playback.seek(12_000);
      for (const init of [
        { key: "Delete" },
        { key: "Backspace" },
        { key: "ArrowLeft" },
        { key: "d", ctrlKey: true },
        { key: "[", ctrlKey: true },
        { key: "]", ctrlKey: true },
        { key: "{", ctrlKey: true, shiftKey: true },
        { key: "}", ctrlKey: true, shiftKey: true },
      ]) {
        fireEvent.keyDown(window, init);
      }
      expect(JSON.stringify(annotationStore.annotations)).toBe(before);
      playback.seek(6_000);
      fireEvent.keyDown(window, { key: "]", ctrlKey: true });
      expect(JSON.stringify(annotationStore.annotations)).not.toBe(before);
      annotationStore.undo();
      expect(JSON.stringify(annotationStore.annotations)).toBe(before);
      playback.seek(12_000);
      annotationStore.timeNewAnnotations(() => ({ startMs: 11_000, endMs: 13_000 }));
      annotationStore.beginDraft("line", { x: 10, y: 20 });
      annotationStore.updateDraft({ x: 90, y: 20 });
      annotationStore.commitDraft();
      fireEvent.keyDown(window, { key: "a", ctrlKey: true });
      fireEvent.keyDown(window, { key: "Delete" });
      expect(annotationStore.annotations.map((annotation) => annotation.span?.startMs)).toEqual([
        5_000,
      ]);
      playback.seek(6_000);
      annotationStore.selectAll();
      fireEvent.keyDown(window, { key: "Delete" });
      expect(annotationStore.annotations).toHaveLength(0);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  describe("record mode", () => {
    const bounds = { origin: { x: 0, y: 0 }, size: { width: 100, height: 100 } };

    function dragArea() {
      Object.assign(pointer, { x: 10, y: 10 });
      stageEvents.get("mousedown")!({ target: fakeImage.current, evt: {} });
      Object.assign(pointer, { x: 80, y: 60 });
      stageEvents.get("mousemove")!({ evt: {} });
      stageEvents.get("mouseup")!({ evt: {} });
    }

    const frame = () =>
      rects.find((r) => r.attrs.stroke === "white" || r.attrs.stroke === "#ff4d5e");

    it("moves the area instead of drawing when pressed inside it", () => {
      const onSelectionChange = vi.fn();
      render(KonvaStage, {
        assetUrl: "data:image/png;base64,AAAA",
        bounds,
        stageWidth: 100,
        stageHeight: 100,
        onSelectionChange,
        recordMode: true,
      });
      annotationStore.setTool("rectangle");
      dragArea();
      expect(onSelectionChange).toHaveBeenLastCalledWith({
        origin: { x: 10, y: 10 },
        size: { width: 70, height: 50 },
      });
      Object.assign(pointer, { x: 40, y: 30 });
      stageEvents.get("mousedown")!({ target: fakeImage.current, evt: {} });
      expect(annotationStore.draft).toBeNull();
      Object.assign(pointer, { x: 45, y: 35 });
      stageEvents.get("mousemove")!({ evt: {} });
      stageEvents.get("mouseup")!({ evt: {} });
      expect(annotationStore.annotations).toHaveLength(0);
      expect(onSelectionChange).toHaveBeenLastCalledWith({
        origin: { x: 15, y: 15 },
        size: { width: 70, height: 50 },
      });
    });

    it("starts the recording with Enter and ignores annotation shortcuts", async () => {
      const onCommit = vi.fn();
      const onSaveAs = vi.fn();
      render(KonvaStage, {
        assetUrl: "data:image/png;base64,AAAA",
        bounds,
        stageWidth: 100,
        stageHeight: 100,
        onSelectionChange: vi.fn(),
        onCommit,
        onSaveAs,
        recordMode: true,
      });
      dragArea();
      await fireEvent.keyDown(window, { key: "r" });
      expect(annotationStore.tool).not.toBe("rectangle");
      await fireEvent.keyDown(window, { key: "s", ctrlKey: true });
      await fireEvent.keyDown(window, { key: "c", ctrlKey: true });
      expect(onSaveAs).not.toHaveBeenCalled();
      expect(onCommit).not.toHaveBeenCalled();
      await fireEvent.keyDown(window, { key: "Enter" });
      expect(onCommit).toHaveBeenCalledExactlyOnceWith("shelf");
    });

    it("clears the framed area and its hidden annotations on the first Escape", async () => {
      const onSelectionChange = vi.fn();
      const onCancel = vi.fn();
      render(KonvaStage, {
        assetUrl: "data:image/png;base64,AAAA",
        bounds,
        stageWidth: 100,
        stageHeight: 100,
        onSelectionChange,
        onCancel,
        recordMode: true,
      });
      dragArea();
      annotationStore.beginDraft("rectangle", { x: 2, y: 2 });
      annotationStore.updateDraft({ x: 20, y: 20 });
      annotationStore.commitDraft();
      annotationStore.selectAll();
      await fireEvent.keyDown(window, { key: "Escape" });
      expect(onSelectionChange).toHaveBeenLastCalledWith(null);
      expect(onCancel).not.toHaveBeenCalled();
      expect(annotationStore.annotations).toHaveLength(0);
    });

    it("draws a red frame and hides a still's annotations until switched back", async () => {
      const props = {
        assetUrl: "data:image/png;base64,AAAA",
        bounds,
        stageWidth: 100,
        stageHeight: 100,
        onSelectionChange: vi.fn(),
        recordMode: false,
      };
      const { rerender } = render(KonvaStage, { props });
      expect(frame()?.strokeColor).toBe("white");
      const annotationLayers = [layers[1], layers[3], layers[4]];
      expect(annotationLayers.every((l) => l.shown)).toBe(true);

      await rerender({ ...props, recordMode: true });
      expect(frame()?.strokeColor).toBe("#ff4d5e");
      expect(annotationLayers.every((l) => !l.shown)).toBe(true);

      await rerender({ ...props, recordMode: false });
      expect(frame()?.strokeColor).toBe("white");
      expect(annotationLayers.every((l) => l.shown)).toBe(true);
    });
  });
});
