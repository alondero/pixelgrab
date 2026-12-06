import { render, screen, waitFor, fireEvent } from "@testing-library/svelte";
import { describe, expect, it, vi, beforeEach } from "vitest";
import RevisionEditor from "./RevisionEditor.svelte";
import type { RevisionContext } from "$lib/ipc/types";
vi.mock("$lib/overlay/KonvaStage.svelte", () => ({ default: () => {} }));

vi.mock("$lib/ipc/commands", () => ({
  saveCaptureAs: vi
    .fn()
    .mockResolvedValue({ status: "ok", data: { path: "capture.png", pngBytes: 10 } }),
  updateRevision: vi.fn().mockResolvedValue({
    status: "ok",
    data: { revision: {} },
  }),
  commitRevision: vi.fn().mockResolvedValue({
    status: "ok",
    data: {
      outcome: {
        captureId: "new-capture",
        shelfId: "new-shelf",
        pngBytes: 10,
        sizeBytes: 10,
        createdAtMs: 1,
      },
    },
  }),
  cancelRevision: vi.fn().mockResolvedValue({
    status: "ok",
    data: { cancelled: true, reason: "cancelled" },
  }),
}));

import { updateRevision, commitRevision, cancelRevision, saveCaptureAs } from "$lib/ipc/commands";
import { annotationStore } from "$lib/annotation/store.svelte";

function makeContext(): RevisionContext {
  return {
    shelfId: "shelf-1",
    captureId: "capture-1",
    pngPath: "/cache/shelf-1/capture.png",
    locks: ["shelf"],
    loaderStatus: "full",
    revision: {
      schemaVersion: 1,
      sourceShelfId: "shelf-1",
      sourceCaptureId: "capture-1",
      crop: { origin: { x: 0, y: 0 }, size: { width: 100, height: 80 } },
      size: { width: 100, height: 80 },
      annotations: [],
      badgeCounter: 3,
      activeTool: "arrow",
      activeColor: "red",
      activeStroke: "medium",
      metadata: { title: "Old title", note: "", tags: [] },
    },
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  // `vi.clearAllMocks` wipes the resolved values, so re-prime them.
  vi.mocked(updateRevision).mockResolvedValue({
    status: "ok",
    data: { revision: {} as RevisionContext["revision"] },
  });
  vi.mocked(commitRevision).mockResolvedValue({
    status: "ok",
    data: {
      outcome: {
        captureId: "new-capture",
        shelfId: "new-shelf",
        pngBytes: 10,
        sizeBytes: 10,
        createdAtMs: 1,
      },
    },
  });
  vi.mocked(cancelRevision).mockResolvedValue({
    status: "ok",
    data: { cancelled: true, reason: "cancelled" },
  });
});

describe("RevisionEditor", () => {
  it("saves the editable source without committing or closing the editor", async () => {
    const onClosed = vi.fn();
    render(RevisionEditor, { scene: makeContext(), onClosed });
    await fireEvent.click(screen.getByRole("button", { name: /Save as/ }));
    await waitFor(() =>
      expect(saveCaptureAs).toHaveBeenCalledWith(
        expect.objectContaining({ sourceShelfId: "shelf-1", annotations: [] }),
      ),
    );
    // Revision saves export the whole source; a crop would be rejected by the backend.
    const [request] = vi.mocked(saveCaptureAs).mock.calls[0];
    expect(request).not.toHaveProperty("crop");
    expect(await screen.findByRole("status")).toHaveTextContent("Screenshot saved");
    expect(commitRevision).not.toHaveBeenCalled();
    expect(onClosed).not.toHaveBeenCalled();
  });
  it("renders the reopened scene with toolbar and restores details in the popover", async () => {
    render(RevisionEditor, { scene: makeContext() });
    expect(screen.getByRole("toolbar")).toBeInTheDocument();
    expect(screen.queryByTestId("revision-title")).not.toBeInTheDocument();
    await fireEvent.click(screen.getByTestId("revision-details-toggle"));
    const title = screen.getByTestId("revision-title") as HTMLInputElement;
    expect(title.value).toBe("Old title");
    await fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByTestId("revision-title")).not.toBeInTheDocument();
    expect(cancelRevision).not.toHaveBeenCalled();
  });

  it("does not autosave an unchanged reopened scene", async () => {
    vi.useFakeTimers();
    try {
      render(RevisionEditor, { scene: makeContext() });
      await vi.advanceTimersByTimeAsync(700);
      expect(updateRevision).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("autosaves editor state changes after a short pause", async () => {
    vi.useFakeTimers();
    try {
      render(RevisionEditor, { scene: makeContext() });
      await fireEvent.click(screen.getByTestId("color-green"));
      expect(updateRevision).not.toHaveBeenCalled();

      await vi.advanceTimersByTimeAsync(650);

      expect(updateRevision).toHaveBeenCalledTimes(1);
      const request = vi.mocked(updateRevision).mock.calls[0][0];
      expect(request.revision.activeColor).toBe("green");
    } finally {
      vi.useRealTimers();
    }
  });

  it("autosaves completed annotation changes", async () => {
    vi.useFakeTimers();
    try {
      render(RevisionEditor, { scene: makeContext() });
      annotationStore.beginDraft("arrow", { x: 4, y: 4 });
      annotationStore.updateDraft({ x: 40, y: 30 });
      annotationStore.commitDraft();

      await vi.advanceTimersByTimeAsync(650);

      expect(updateRevision).toHaveBeenCalledTimes(1);
      const request = vi.mocked(updateRevision).mock.calls[0][0];
      expect(request.revision.annotations).toHaveLength(1);
      expect(request.revision.annotations[0].geometry.kind).toBe("arrow");
    } finally {
      vi.useRealTimers();
    }
  });

  it("serialises revision writes so a close cannot overwrite a newer edit with an older one", async () => {
    vi.useFakeTimers();
    try {
      const updated = {
        status: "ok" as const,
        data: { revision: makeContext().revision },
      };
      let resolveFirst!: (value: typeof updated) => void;
      vi.mocked(updateRevision)
        .mockImplementationOnce(
          () =>
            new Promise((resolve) => {
              resolveFirst = resolve;
            }),
        )
        .mockResolvedValue(updated);
      render(RevisionEditor, { scene: makeContext() });
      await fireEvent.click(screen.getByTestId("color-green"));
      await vi.advanceTimersByTimeAsync(650);
      expect(updateRevision).toHaveBeenCalledTimes(1);

      await fireEvent.click(screen.getByTestId("color-blue"));
      (screen.getByTestId("revision-cancel") as HTMLButtonElement).click();

      expect(updateRevision).toHaveBeenCalledTimes(1);
      resolveFirst(updated);
      await vi.waitFor(() => expect(updateRevision).toHaveBeenCalledTimes(2));
      expect(vi.mocked(updateRevision).mock.calls[1][0].revision.activeColor).toBe("blue");
    } finally {
      vi.useRealTimers();
    }
  });

  it("persists pending edits before closing the editor", async () => {
    const onClosed = vi.fn();
    render(RevisionEditor, { scene: makeContext(), onClosed });
    await fireEvent.click(screen.getByTestId("revision-details-toggle"));
    const title = screen.getByTestId("revision-title") as HTMLInputElement;
    title.value = "Recovered title";
    title.dispatchEvent(new Event("input", { bubbles: true }));

    (screen.getByTestId("revision-cancel") as HTMLButtonElement).click();

    await waitFor(() => expect(updateRevision).toHaveBeenCalledTimes(1));
    const request = vi.mocked(updateRevision).mock.calls[0][0];
    expect(request.shelfId).toBe("shelf-1");
    expect(request.revision.metadata.title).toBe("Recovered title");
    expect(request.revision.activeTool).toBe("arrow");
    await waitFor(() => expect(cancelRevision).toHaveBeenCalledWith({ shelfId: "shelf-1" }));
    await waitFor(() => expect(onClosed).toHaveBeenCalled());
  });

  it("keeps the editor open when pending edits cannot be persisted", async () => {
    vi.mocked(updateRevision).mockResolvedValue({
      status: "err",
      error: { kind: "io", message: "write failed" },
    });
    const onClosed = vi.fn();
    render(RevisionEditor, { scene: makeContext(), onClosed });
    await fireEvent.click(screen.getByTestId("color-green"));

    (screen.getByTestId("revision-cancel") as HTMLButtonElement).click();

    await waitFor(() => expect(updateRevision).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save your edit");
    expect(cancelRevision).not.toHaveBeenCalled();
    expect(onClosed).not.toHaveBeenCalled();
  });

  it("persists pending edits when the native window close is requested", async () => {
    const onClosed = vi.fn();
    const scene = makeContext();
    const { rerender } = render(RevisionEditor, { scene, onClosed, closeRequest: 0 });
    await fireEvent.click(screen.getByTestId("color-green"));

    await rerender({ scene, onClosed, closeRequest: 1 });

    await waitFor(() => expect(updateRevision).toHaveBeenCalledTimes(1));
    expect(vi.mocked(updateRevision).mock.calls[0][0].revision.activeColor).toBe("green");
    await waitFor(() => expect(cancelRevision).toHaveBeenCalledWith({ shelfId: "shelf-1" }));
    await waitFor(() => expect(onClosed).toHaveBeenCalled());
  });

  it("commits the revised scene with the edited metadata", async () => {
    const onCommitted = vi.fn();
    const onClosed = vi.fn();
    render(RevisionEditor, {
      scene: makeContext(),
      onCommitted,
      onClosed,
    });
    await fireEvent.click(screen.getByTestId("revision-details-toggle"));
    const title = screen.getByTestId("revision-title") as HTMLInputElement;
    title.value = "New title";
    title.dispatchEvent(new Event("input", { bubbles: true }));
    (screen.getByTestId("revision-commit") as HTMLButtonElement).click();
    await waitFor(() => expect(commitRevision).toHaveBeenCalledTimes(1));
    const intent = vi.mocked(commitRevision).mock.calls[0][0];
    expect(intent.shelfId).toBe("shelf-1");
    expect(intent.metadata.title).toBe("New title");
    await waitFor(() => expect(onCommitted).toHaveBeenCalledWith("new-shelf"));
    expect(onClosed).toHaveBeenCalled();
  });

  it("every button in the editor exposes visible text or an aria-label", async () => {
    const { container } = render(RevisionEditor, { scene: makeContext() });
    const buttons = container.querySelectorAll("button");
    expect(buttons.length).toBeGreaterThan(0);
    for (const button of buttons) {
      const text = (button.textContent ?? "").trim();
      const ariaLabel = button.getAttribute("aria-label")?.trim() ?? "";
      expect(text.length + ariaLabel.length).toBeGreaterThan(0);
    }
  });

  it("updates stage dimensions and zoom readout across zoom, 100%, Fit, and Ctrl+wheel", async () => {
    const context = makeContext();
    context.revision.size = { width: 1600, height: 1200 };
    context.revision.crop.size = { width: 1600, height: 1200 };
    const { container } = render(RevisionEditor, { scene: context });

    const fitButton = screen.getByRole("button", { name: "Fit" });
    const actualButton = screen.getByRole("button", { name: "Actual size 100%" });
    const zoomInButton = screen.getByRole("button", { name: "Zoom in" });
    const zoomOutButton = screen.getByRole("button", { name: "Zoom out" });
    const stageFrame = container.querySelector(".stage-frame") as HTMLElement;

    expect(fitButton).toHaveAttribute("aria-pressed", "true");
    const fitWidth = parseInt(stageFrame.style.width, 10);
    expect(fitWidth).toBeLessThan(1600);

    await fireEvent.click(actualButton);
    expect(actualButton).toHaveAttribute("aria-pressed", "true");
    expect(actualButton).toHaveTextContent("100%");
    expect(stageFrame.style.width).toBe("1600px");
    expect(stageFrame.style.height).toBe("1200px");

    await fireEvent.click(zoomInButton);
    expect(actualButton).toHaveTextContent("125%");
    expect(stageFrame.style.width).toBe("2000px");
    expect(stageFrame.style.height).toBe("1500px");

    await fireEvent.click(zoomOutButton);
    expect(actualButton).toHaveTextContent("100%");
    expect(stageFrame.style.width).toBe("1600px");

    const workspace = container.querySelector(".workspace") as HTMLElement;
    await fireEvent.wheel(workspace, { ctrlKey: true, deltaY: -100 });
    expect(actualButton).toHaveTextContent("115%");
    expect(stageFrame.style.width).toBe("1840px");

    await fireEvent.click(fitButton);
    expect(fitButton).toHaveAttribute("aria-pressed", "true");
    expect(parseInt(stageFrame.style.width, 10)).toBe(fitWidth);
  });

  it("cancels without mutating anything and notifies the parent", async () => {
    const onClosed = vi.fn();
    render(RevisionEditor, { scene: makeContext(), onClosed });
    (screen.getByTestId("revision-cancel") as HTMLButtonElement).click();
    await waitFor(() => expect(cancelRevision).toHaveBeenCalledWith({ shelfId: "shelf-1" }));
    expect(commitRevision).not.toHaveBeenCalled();
    await waitFor(() => expect(onClosed).toHaveBeenCalled());
  });
});
