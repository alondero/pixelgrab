import { fireEvent, render } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";

import type { ShelfQueueCard } from "$lib/ipc/types";
import ShelfCard from "./ShelfCard.svelte";

vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: (path: string) => `asset://${path}`,
}));

// The shape the Rust shelf queue serialises (camelCase, media fields only
// present on a video card).
function card(extra: Partial<ShelfQueueCard> = {}): ShelfQueueCard {
  return {
    shelfId: "shelf-1",
    captureId: "capture-1",
    pngPath: "thumb.png",
    sizeBytes: 1024,
    createdAtMs: 0,
    bounds: { origin: { x: 0, y: 0 }, size: { width: 320, height: 180 } },
    metadata: { title: "", note: "", tags: [] },
    timer: { addedAtElapsedMs: 0, deadlineAtElapsedMs: 60_000 },
    ...extra,
  };
}

describe("ShelfCard media badge", () => {
  it("marks a video card with its recorded duration", () => {
    const { getByTestId } = render(ShelfCard, {
      card: card({ mediaKind: "video", mediaPath: "capture.mp4", durationMs: 62_500 }),
      nowMs: 0,
    });
    const badge = getByTestId("shelf-video");
    expect(badge.textContent).toContain("1:02");
    expect(badge.getAttribute("aria-label")).toBe("Video recording, 1:02 long");
  });

  it("shows no video badge on a still capture", () => {
    const { queryByTestId } = render(ShelfCard, { card: card(), nowMs: 0 });
    expect(queryByTestId("shelf-video")).toBeNull();
  });
});

describe("ShelfCard video actions", () => {
  const video = () => card({ mediaKind: "video", mediaPath: "capture.mp4", durationMs: 3_000 });

  it("offers Open, Copy and Save as MP4 on a video card, without Pin or Edit", () => {
    const { getByTestId, queryByTestId } = render(ShelfCard, { card: video(), nowMs: 0 });
    expect(getByTestId("shelf-open").getAttribute("aria-label")).toBe(
      "Open video in default player",
    );
    expect(getByTestId("shelf-copy").getAttribute("aria-label")).toBe("Copy video file");
    expect(getByTestId("shelf-save-as").getAttribute("aria-label")).toBe("Save video as MP4");
    expect(queryByTestId("shelf-pin")).toBeNull();
    expect(queryByTestId("shelf-edit")).toBeNull();
  });

  it("keeps Pin and Edit on a still capture and offers no Open", () => {
    const { getByTestId, queryByTestId } = render(ShelfCard, { card: card(), nowMs: 0 });
    expect(getByTestId("shelf-pin")).toBeTruthy();
    expect(getByTestId("shelf-edit")).toBeTruthy();
    expect(queryByTestId("shelf-open")).toBeNull();
  });

  it("opens a video from its thumbnail and Open button instead of the editor", async () => {
    const onOpen = vi.fn();
    const onEdit = vi.fn();
    const { getByTestId } = render(ShelfCard, { card: video(), nowMs: 0, onOpen, onEdit });
    await fireEvent.click(getByTestId("shelf-drag-surface"));
    await fireEvent.click(getByTestId("shelf-open"));
    expect(onOpen).toHaveBeenCalledTimes(2);
    expect(onOpen).toHaveBeenCalledWith("shelf-1");
    expect(onEdit).not.toHaveBeenCalled();
  });

  it("opens a video with Enter and ignores the pin shortcut", async () => {
    const onOpen = vi.fn();
    const onPin = vi.fn();
    const onEdit = vi.fn();
    const { getByTestId } = render(ShelfCard, {
      card: video(),
      nowMs: 0,
      onOpen,
      onPin,
      onEdit,
    });
    const region = getByTestId("shelf-card");
    await fireEvent.keyDown(region, { key: "Enter" });
    await fireEvent.keyDown(region, { key: "p" });
    await fireEvent.keyDown(region, { key: "e" });
    expect(onOpen).toHaveBeenCalledTimes(2);
    expect(onPin).not.toHaveBeenCalled();
    expect(onEdit).not.toHaveBeenCalled();
  });
});
