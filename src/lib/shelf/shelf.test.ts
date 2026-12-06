import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import ShelfCard from "./ShelfCard.svelte";
import ShelfQueue from "./ShelfQueue.svelte";
import type { ShelfQueueCard, ShelfQueueSnapshot, ShelfTimerState } from "$lib/ipc/types";

function makeCard(shelfId: string, title = "Example"): ShelfQueueCard {
  return {
    shelfId,
    captureId: `capture-${shelfId}`,
    pngPath: `/cache/${shelfId}/capture.png`,
    sizeBytes: 2048,
    createdAtMs: 1_700_000_000_000,
    bounds: {
      origin: { x: 0, y: 0 },
      size: { width: 320, height: 240 },
    },
    metadata: { title, note: "", tags: [] },
    timer: {
      addedAtElapsedMs: 0,
      deadlineAtElapsedMs: 60_000,
    } satisfies ShelfTimerState,
  };
}

function makeSnapshot(
  cards: ShelfQueueCard[],
  overflow: ShelfQueueCard[] = [],
): ShelfQueueSnapshot {
  return {
    cards,
    overflow,
    snapshotAtMs: 0,
  };
}

describe("ShelfCard", () => {
  it("renders the title and size when a card is supplied", () => {
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-1"),
      nowMs: 1_000,
    });
    const card = getByTestId("shelf-card");
    expect(card.getAttribute("data-shelf-id")).toBe("shelf-1");
    expect(getByTestId("shelf-title").textContent).toBe("Example");
    expect(getByTestId("shelf-size").textContent).toContain("2 KB");
  });

  it("falls back to 'Untitled capture' when title is empty", () => {
    const card = makeCard("shelf-1", "");
    const { getByTestId } = render(ShelfCard, { card, nowMs: 0 });
    expect(getByTestId("shelf-title").textContent).toBe("Untitled capture");
  });

  it("hides countdown text when the shelf preference disables it", () => {
    const { queryByTestId } = render(ShelfCard, {
      card: makeCard("shelf-1"),
      nowMs: 0,
      showCountdown: false,
    });
    expect(queryByTestId("shelf-countdown")).toBeNull();
  });

  it("invokes the dismiss callback with the shelf id", async () => {
    const onDismiss = vi.fn();
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-1"),
      nowMs: 0,
      onDismiss,
    });
    const button = getByTestId("shelf-dismiss") as HTMLButtonElement;
    button.click();
    expect(onDismiss).toHaveBeenCalledWith("shelf-1");
  });

  it("invokes the copy and save-as callbacks", () => {
    const onCopy = vi.fn();
    const onSaveAs = vi.fn();
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-2"),
      nowMs: 0,
      onCopy,
      onSaveAs,
    });
    (getByTestId("shelf-copy") as HTMLButtonElement).click();
    (getByTestId("shelf-save-as") as HTMLButtonElement).click();
    expect(onCopy).toHaveBeenCalledWith("shelf-2");
    expect(onSaveAs).toHaveBeenCalledWith("shelf-2");
  });

  it("invokes hover and unhover callbacks on mouse enter and leave", () => {
    const onHover = vi.fn();
    const onUnhover = vi.fn();
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-3"),
      nowMs: 0,
      onHover,
      onUnhover,
    });
    const card = getByTestId("shelf-card") as HTMLElement;
    card.dispatchEvent(new MouseEvent("mouseenter", { bubbles: true }));
    card.dispatchEvent(new MouseEvent("mouseleave", { bubbles: true }));
    expect(onHover).toHaveBeenCalledWith("shelf-3");
    expect(onUnhover).toHaveBeenCalledWith("shelf-3");
  });

  it("supports the documented focused-card keyboard actions", () => {
    const onCopy = vi.fn();
    const onSaveAs = vi.fn();
    const onPin = vi.fn();
    const onDismiss = vi.fn();
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-keyboard"),
      nowMs: 0,
      onCopy,
      onSaveAs,
      onPin,
      onDismiss,
    });
    const card = getByTestId("shelf-card");
    card.dispatchEvent(new KeyboardEvent("keydown", { key: "c", bubbles: true }));
    card.dispatchEvent(new KeyboardEvent("keydown", { key: "c", ctrlKey: true, bubbles: true }));
    card.dispatchEvent(new KeyboardEvent("keydown", { key: "s", ctrlKey: true, bubbles: true }));
    card.dispatchEvent(new KeyboardEvent("keydown", { key: "p", bubbles: true }));
    card.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true }));
    expect(onCopy).toHaveBeenCalledTimes(2);
    expect(onSaveAs).toHaveBeenCalledWith("shelf-keyboard");
    expect(onPin).toHaveBeenCalledWith("shelf-keyboard");
    expect(onDismiss).toHaveBeenCalledWith("shelf-keyboard");
  });

  it("releases pointer capture on click completion and cancellation", () => {
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-pointer"),
      nowMs: 0,
    });
    const surface = getByTestId("shelf-drag-surface");
    const hasPointerCapture = vi.fn().mockReturnValue(true);
    const releasePointerCapture = vi.fn();
    Object.defineProperty(surface, "hasPointerCapture", { value: hasPointerCapture });
    Object.defineProperty(surface, "releasePointerCapture", { value: releasePointerCapture });

    const pointerDown = new MouseEvent("pointerdown", { button: 0, bubbles: true });
    Object.defineProperty(pointerDown, "pointerId", { value: 7 });
    surface.dispatchEvent(pointerDown);
    const pointerUp = new MouseEvent("pointerup", { bubbles: true });
    Object.defineProperty(pointerUp, "pointerId", { value: 7 });
    surface.dispatchEvent(pointerUp);
    const pointerCancel = new MouseEvent("pointercancel", { bubbles: true });
    Object.defineProperty(pointerCancel, "pointerId", { value: 8 });
    surface.dispatchEvent(pointerCancel);

    expect(hasPointerCapture).toHaveBeenCalledTimes(2);
    expect(releasePointerCapture).toHaveBeenCalledTimes(2);
  });

  it("renders the countdown text driven by `nowMs`", () => {
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-4"),
      nowMs: 35_000,
    });
    // 60s - 35s = 25s remaining.
    expect(getByTestId("shelf-countdown").textContent).toBe("25s");
  });

  it("renders 'expired' when remaining time is zero", () => {
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-5"),
      nowMs: 120_000,
    });
    expect(getByTestId("shelf-countdown").textContent).toBe("expired");
  });

  it("renders paused countdown when pausedRemainingMs is set", () => {
    const card = makeCard("shelf-6");
    card.timer = {
      addedAtElapsedMs: 0,
      deadlineAtElapsedMs: 60_000,
      pausedAtElapsedMs: 5_000,
      pausedRemainingMs: 12_000,
    };
    const { getByTestId } = render(ShelfCard, { card, nowMs: 99_999 });
    // While paused, the remaining is the captured value, not
    // deadline - now (which would be negative).
    expect(getByTestId("shelf-countdown").textContent).toBe("12s");
  });

  it("invokes the pin callback with the shelf id", () => {
    const onPin = vi.fn();
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-7"),
      nowMs: 0,
      onPin,
    });
    (getByTestId("shelf-pin") as HTMLButtonElement).click();
    expect(onPin).toHaveBeenCalledWith("shelf-7");
  });

  it("invokes the edit callback with the card", () => {
    const onEdit = vi.fn();
    const card = makeCard("shelf-8");
    const { getByTestId } = render(ShelfCard, {
      card,
      nowMs: 0,
      onEdit,
    });
    (getByTestId("shelf-edit") as HTMLButtonElement).click();
    expect(onEdit).toHaveBeenCalledTimes(1);
    expect(onEdit.mock.calls[0][0].shelfId).toBe("shelf-8");
  });

  it("fires the drag callback once when the pointer moves past the threshold", () => {
    const onDrag = vi.fn();
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-9"),
      nowMs: 0,
      onDrag,
    });
    const surface = getByTestId("shelf-drag-surface") as HTMLElement;
    surface.dispatchEvent(
      new MouseEvent("pointerdown", { button: 0, clientX: 10, clientY: 10, bubbles: true }),
    );
    surface.dispatchEvent(
      new MouseEvent("pointermove", { clientX: 40, clientY: 10, bubbles: true }),
    );
    surface.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    expect(onDrag).toHaveBeenCalledTimes(1);
    expect(onDrag.mock.calls[0][0].shelfId).toBe("shelf-9");
  });

  it("does not fire the drag callback for small pointer movements", () => {
    const onDrag = vi.fn();
    const { getByTestId } = render(ShelfCard, {
      card: makeCard("shelf-10"),
      nowMs: 0,
      onDrag,
    });
    const surface = getByTestId("shelf-drag-surface") as HTMLElement;
    surface.dispatchEvent(
      new MouseEvent("pointerdown", { button: 0, clientX: 10, clientY: 10, bubbles: true }),
    );
    surface.dispatchEvent(
      new MouseEvent("pointermove", { clientX: 14, clientY: 12, bubbles: true }),
    );
    surface.dispatchEvent(new MouseEvent("pointerup", { bubbles: true }));
    expect(onDrag).not.toHaveBeenCalled();
  });
});

describe("ShelfQueue", () => {
  it("renders nothing when snapshot is null", () => {
    const { queryByTestId } = render(ShelfQueue, { snapshot: null });
    expect(queryByTestId("shelf-queue")).toBeNull();
  });

  it("renders nothing when snapshot is empty", () => {
    const { queryByTestId } = render(ShelfQueue, {
      snapshot: makeSnapshot([]),
    });
    expect(queryByTestId("shelf-queue")).toBeNull();
  });

  it("renders one card per visible slot", () => {
    const cards = [makeCard("a"), makeCard("b"), makeCard("c"), makeCard("d")];
    const { queryAllByTestId } = render(ShelfQueue, {
      snapshot: makeSnapshot(cards),
    });
    expect(queryAllByTestId("shelf-card")).toHaveLength(4);
    expect(queryAllByTestId("shelf-card").map((el) => el.getAttribute("data-shelf-id"))).toEqual([
      "a",
      "b",
      "c",
      "d",
    ]);
  });

  it("renders an overflow toggle when overflow has cards", () => {
    const visible = [makeCard("a"), makeCard("b"), makeCard("c"), makeCard("d")];
    const overflow = [makeCard("e"), makeCard("f")];
    const { getByTestId } = render(ShelfQueue, {
      snapshot: makeSnapshot(visible, overflow),
    });
    const toggle = getByTestId("shelf-overflow");
    expect(toggle).toBeTruthy();
    // Overflow cards are not rendered until the toggle is clicked.
    expect(toggle.querySelectorAll('[data-testid="shelf-card"]')).toHaveLength(0);
  });

  it("keeps expanded overflow cards in a reachable bounded panel", async () => {
    const { getByTestId } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a")], [makeCard("b"), makeCard("c")]),
    });
    (getByTestId("shelf-overflow").querySelector("button") as HTMLButtonElement).click();
    const panel = await waitFor(() => getByTestId("shelf-overflow-panel"));
    expect(panel.getAttribute("role")).toBe("region");
    expect(panel.querySelectorAll('[data-testid="shelf-card"]')).toHaveLength(2);
  });

  it("does not render an overflow toggle when there is no overflow", () => {
    const { queryByTestId } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a")]),
    });
    expect(queryByTestId("shelf-overflow")).toBeNull();
  });

  it("renders an aria-live feedback region", () => {
    const { getByTestId } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a")]),
    });
    const status = getByTestId("shelf-feedback");
    expect(status.getAttribute("role")).toBe("status");
    expect(status.getAttribute("aria-live")).toBe("polite");
    expect(status.textContent?.trim()).toBe("");
  });

  it("surfaces the feedback prop in the aria-live region", () => {
    const { getByTestId } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a")]),
      feedback: { at: 0, text: "Copied to clipboard", kind: "success" },
    });
    const status = getByTestId("shelf-feedback");
    expect(status.textContent).toBe("Copied to clipboard");
    expect(status.getAttribute("data-kind")).toBe("success");
  });

  it("forwards pin, edit, and drag callbacks to every card", () => {
    const onPin = vi.fn();
    const onEdit = vi.fn();
    const onDrag = vi.fn();
    const { getAllByTestId } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a"), makeCard("b")]),
      onPin,
      onEdit,
      onDrag,
    });
    const pins = getAllByTestId("shelf-pin") as HTMLButtonElement[];
    const edits = getAllByTestId("shelf-edit") as HTMLButtonElement[];
    expect(pins).toHaveLength(2);
    expect(edits).toHaveLength(2);
    pins[1].click();
    edits[0].click();
    expect(onPin).toHaveBeenCalledWith("b");
    expect(onEdit.mock.calls[0][0].shelfId).toBe("a");
  });

  it("asks for confirmation before permanently deleting one sticky", async () => {
    const onDismiss = vi.fn();
    const { getByTestId, getByRole, findByRole, queryByRole } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a")]),
      onDismiss,
    });

    (getByTestId("shelf-dismiss") as HTMLButtonElement).click();

    expect(onDismiss).not.toHaveBeenCalled();
    const dialog = await findByRole("alertdialog");
    expect(dialog.textContent).toContain("permanently delete");
    (getByRole("button", { name: "Delete" }) as HTMLButtonElement).click();
    expect(onDismiss).toHaveBeenCalledWith("a");
    await waitFor(() => expect(queryByRole("alertdialog")).toBeNull());
  });

  it("returns focus to the dismissal control when deletion is cancelled", async () => {
    const { getByTestId, findByRole, getByRole } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a")]),
    });
    const dismiss = getByTestId("shelf-dismiss") as HTMLButtonElement;
    dismiss.focus();
    dismiss.click();
    await findByRole("alertdialog");
    (getByRole("button", { name: "Keep" }) as HTMLButtonElement).click();

    await waitFor(() => expect(dismiss).toHaveFocus());
  });

  it("keeps Tab within the deletion confirmation dialog", async () => {
    const { getByTestId, findByRole, getByRole } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a")]),
    });
    (getByTestId("shelf-dismiss") as HTMLButtonElement).click();
    const dialog = await findByRole("alertdialog");
    const keep = getByRole("button", { name: "Keep" }) as HTMLButtonElement;
    const deleteButton = getByRole("button", { name: "Delete" }) as HTMLButtonElement;

    deleteButton.focus();
    await fireEvent.keyDown(dialog, { key: "Tab" });
    expect(keep).toHaveFocus();
    await fireEvent.keyDown(dialog, { key: "Tab", shiftKey: true });
    expect(deleteButton).toHaveFocus();
  });

  it("asks for confirmation before clearing every sticky", async () => {
    const onDismissAll = vi.fn();
    const { getByTestId, getByRole, findByRole, queryByRole } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a"), makeCard("b")], [makeCard("c")]),
      onDismissAll,
    });

    (getByTestId("shelf-clear-all") as HTMLButtonElement).click();

    expect(onDismissAll).not.toHaveBeenCalled();
    const dialog = await findByRole("alertdialog");
    expect(dialog.textContent).toContain("3 stickies");
    (getByRole("button", { name: "Keep" }) as HTMLButtonElement).click();
    await waitFor(() => expect(queryByRole("alertdialog")).toBeNull());
    expect(onDismissAll).not.toHaveBeenCalled();
  });

  it("uses singular sticky wording in the clear confirmation", async () => {
    const { getByTestId, findByRole } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a")]),
    });

    (getByTestId("shelf-clear-all") as HTMLButtonElement).click();

    const dialog = await findByRole("alertdialog");
    expect(dialog.textContent).toContain("Delete 1 sticky?");
    expect(dialog.textContent).toContain("all 1 sticky");
  });

  it("renders the sticky dock header with total count and clears all stickies after confirmation", async () => {
    const onDismissAll = vi.fn();
    const { getByTestId, findByRole } = render(ShelfQueue, {
      snapshot: makeSnapshot([makeCard("a"), makeCard("b")], [makeCard("c")]),
      onDismissAll,
    });
    const header = getByTestId("shelf-dock-header");
    expect(header.textContent).toContain("Stickies");
    expect(header.textContent).toContain("3");
    (getByTestId("shelf-clear-all") as HTMLButtonElement).click();
    ((await findByRole("button", { name: "Delete" })) as HTMLButtonElement).click();
    expect(onDismissAll).toHaveBeenCalledTimes(1);
  });
});
