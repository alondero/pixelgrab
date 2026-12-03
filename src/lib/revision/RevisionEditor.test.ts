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

  it("cancels without mutating anything and notifies the parent", async () => {
    const onClosed = vi.fn();
    render(RevisionEditor, { scene: makeContext(), onClosed });
    (screen.getByTestId("revision-cancel") as HTMLButtonElement).click();
    await waitFor(() => expect(cancelRevision).toHaveBeenCalledWith({ shelfId: "shelf-1" }));
    expect(commitRevision).not.toHaveBeenCalled();
    await waitFor(() => expect(onClosed).toHaveBeenCalled());
  });
});
