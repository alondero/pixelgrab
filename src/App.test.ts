import { describe, it, expect, beforeEach, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/svelte";
import userEvent from "@testing-library/user-event";

vi.mock("$lib/ipc/commands", async () => {
  const shell = await import("$lib/ipc/shell.svelte");
  return {
    requestCapture: shell.mockRequestCapture,
    requestCommit: shell.mockRequestCommit,
    requestCancel: shell.mockRequestCancel,
    getSessionSnapshot: shell.mockGetSessionSnapshot,
    getShelfQueueSnapshot: vi
      .fn()
      .mockResolvedValue({ status: "ok", data: { cards: [], overflow: [], snapshotAtMs: 0 } }),
    showShelfQueue: vi.fn().mockResolvedValue({
      status: "ok",
      data: { cards: [], overflow: [], snapshotAtMs: 0 },
    }),
    getShelfPreferences: shell.mockGetShelfPreferences,
    updateShelfPreferences: vi.fn(shell.mockUpdateShelfPreferences),
    getHotkeyBindings: shell.mockGetHotkeyBindings,
    updateHotkeyBindings: shell.mockUpdateHotkeyBindings,
    getHotkeyStatus: shell.mockGetHotkeyStatus,
    setHotkeyPaused: shell.mockSetHotkeyPaused,
    updateRevision: vi.fn().mockResolvedValue({
      status: "ok",
      data: { revision: {} },
    }),
    cancelRevision: vi.fn().mockResolvedValue({
      status: "ok",
      data: { cancelled: true, reason: "cancelled" },
    }),
    commitRevision: vi.fn(),
    getActiveRevision: vi.fn().mockResolvedValue({ status: "ok", data: null }),
    saveCaptureAs: vi.fn(),
  };
});

const eventHandlers = new Map<string, (event: { payload: unknown }) => void>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, handler: (event: { payload: unknown }) => void) => {
    eventHandlers.set(name, handler);
    return Promise.resolve(() => {});
  }),
  emit: vi.fn().mockResolvedValue(undefined),
}));
vi.mock("$lib/overlay/KonvaStage.svelte", () => ({ default: () => {} }));

import App from "./App.svelte";
import type { IpcResponse, RevisionContext, RevisionMetadata } from "$lib/ipc/types";
import { __resetMock } from "$lib/ipc/shell.svelte";

describe("App", () => {
  beforeEach(async () => {
    eventHandlers.clear();
    __resetMock();
    const commands = await import("$lib/ipc/commands");
    vi.mocked(commands.getActiveRevision)
      .mockReset()
      .mockResolvedValue({ status: "ok", data: null });
    vi.mocked(commands.cancelRevision)
      .mockReset()
      .mockResolvedValue({ status: "ok", data: { cancelled: true, reason: "cancelled" } });
  });

  it("shows recent screenshots as the primary surface", () => {
    render(App);
    expect(screen.getByRole("region", { name: "Recent screenshots" })).toBeInTheDocument();
  });

  it("navigates between captures and settings from the side rail", async () => {
    const user = userEvent.setup();
    render(App);
    expect(screen.getByTestId("nav-captures")).toHaveAttribute("aria-current", "page");

    await user.click(screen.getByTestId("open-settings"));

    expect(await screen.findByTestId("settings-page")).toBeInTheDocument();
    expect(screen.getByTestId("shelf-settings-panel")).toBeInTheDocument();
    expect(screen.getByTestId("hotkey-settings-panel")).toBeInTheDocument();
    expect(screen.getByTestId("open-settings")).toHaveAttribute("aria-current", "page");
    expect(screen.getByTestId("nav-captures")).not.toHaveAttribute("aria-current");

    await user.click(screen.getByTestId("nav-captures"));

    expect(screen.getByRole("region", { name: "Recent screenshots" })).toBeInTheDocument();
    expect(screen.queryByTestId("settings-page")).not.toBeInTheDocument();
  });

  it("flushes preferences to disk when the settings view is left", async () => {
    const user = userEvent.setup();
    const commands = await import("$lib/ipc/commands");
    vi.mocked(commands.updateShelfPreferences).mockClear();
    render(App);

    await user.click(screen.getByTestId("open-settings"));
    await user.click(screen.getByTestId("nav-captures"));

    const committed = vi
      .mocked(commands.updateShelfPreferences)
      .mock.calls.some(([payload]) => payload.commit === true);
    expect(committed).toBe(true);
  });

  it("starts an area capture from the main window", async () => {
    const user = userEvent.setup();
    render(App);
    await user.click(screen.getByRole("button", { name: /capture area/i }));
    const shell = await import("$lib/ipc/shell.svelte");
    const response = await shell.mockGetSessionSnapshot();
    expect(response.status === "ok" && response.data.state).toBe("selecting");
  });

  it("shows persisted and newly captured images in newest-first order", async () => {
    const user = userEvent.setup();
    render(App);
    await user.click(screen.getByRole("button", { name: /capture area/i }));
    const handler = eventHandlers.get("pixelgrab://shelf-queue-updated");
    const card = (shelfId: string) => ({
      shelfId,
      captureId: shelfId,
      pngPath: "/cache/capture.png",
      sizeBytes: 1024,
      createdAtMs: 0,
      bounds: { origin: { x: 0, y: 0 }, size: { width: 320, height: 240 } },
      metadata: { title: shelfId, note: "", tags: [] },
      timer: { addedAtElapsedMs: 0, deadlineAtElapsedMs: Number.MAX_SAFE_INTEGER },
    });
    handler!({ payload: { cards: [card("newest")], overflow: [card("older")], snapshotAtMs: 0 } });
    expect(
      (await screen.findAllByTestId("shelf-card")).map((node) =>
        node.getAttribute("data-shelf-id"),
      ),
    ).toEqual(["newest", "older"]);
  });

  it("routes a native revision close request through edit preservation", async () => {
    const commands = await import("$lib/ipc/commands");
    vi.mocked(commands.updateRevision).mockClear();
    vi.mocked(commands.cancelRevision).mockClear();
    const scene = {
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
        badgeCounter: 1,
        activeTool: "arrow",
        activeColor: "red",
        activeStroke: "medium",
        metadata: { title: "", note: "", tags: [] },
      },
    };
    render(App);
    eventHandlers.get("pixelgrab://revision-opened")!({ payload: scene });
    await screen.findByTestId("revision-editor");
    await fireEvent.click(screen.getByTestId("color-green"));

    eventHandlers.get("pixelgrab://revision-close-requested")!({ payload: "shelf-1" });

    await waitFor(() => expect(commands.updateRevision).toHaveBeenCalledTimes(1));
    expect(vi.mocked(commands.updateRevision).mock.calls[0][0].revision.activeColor).toBe("green");
    await waitFor(() =>
      expect(commands.cancelRevision).toHaveBeenCalledWith({ shelfId: "shelf-1" }),
    );
    await waitFor(() => expect(screen.queryByTestId("revision-editor")).toBeNull());
  });

  it("restores the editor the backend still has open when the window reloads", async () => {
    const commands = await import("$lib/ipc/commands");
    const revision: RevisionMetadata = {
      schemaVersion: 1,
      sourceShelfId: "shelf-1",
      sourceCaptureId: "capture-1",
      crop: { origin: { x: 0, y: 0 }, size: { width: 100, height: 80 } },
      size: { width: 100, height: 80 },
      annotations: [],
      badgeCounter: 1,
      activeTool: "arrow",
      activeColor: "red",
      activeStroke: "medium",
      metadata: { title: "", note: "", tags: [] },
    };
    vi.mocked(commands.getActiveRevision).mockResolvedValueOnce({
      status: "ok",
      data: {
        shelfId: "shelf-1",
        captureId: "capture-1",
        pngPath: "/cache/shelf-1/capture.png",
        locks: ["editor"],
        loaderStatus: "full",
        revision,
      },
    });
    render(App);
    expect(await screen.findByTestId("revision-editor")).toBeInTheDocument();
  });

  it("retries a failed startup edit check without showing an error and restores the editor", async () => {
    const commands = await import("$lib/ipc/commands");
    const revision: RevisionMetadata = {
      schemaVersion: 1,
      sourceShelfId: "shelf-1",
      sourceCaptureId: "capture-1",
      crop: { origin: { x: 0, y: 0 }, size: { width: 100, height: 80 } },
      size: { width: 100, height: 80 },
      annotations: [],
      badgeCounter: 1,
      activeTool: "arrow",
      activeColor: "red",
      activeStroke: "medium",
      metadata: { title: "", note: "", tags: [] },
    };
    vi.mocked(commands.getActiveRevision)
      .mockRejectedValueOnce(new Error("backend state is not ready"))
      .mockResolvedValueOnce({
        status: "ok",
        data: {
          shelfId: "shelf-1",
          captureId: "capture-1",
          pngPath: "/cache/shelf-1/capture.png",
          locks: ["editor"],
          loaderStatus: "full",
          revision,
        },
      });
    render(App);
    expect(await screen.findByTestId("revision-editor")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("does not leave an error banner when every startup edit check attempt fails", async () => {
    const commands = await import("$lib/ipc/commands");
    vi.mocked(commands.getActiveRevision).mockRejectedValue(
      new Error("backend state is not ready"),
    );
    render(App);
    await waitFor(() =>
      expect(vi.mocked(commands.getActiveRevision).mock.calls.length).toBeGreaterThan(1),
    );
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("reconciles an open edit when the companion window is revealed", async () => {
    const commands = await import("$lib/ipc/commands");
    vi.mocked(commands.getActiveRevision).mockResolvedValueOnce({ status: "ok", data: null });
    render(App);
    await waitFor(() => expect(commands.getActiveRevision).toHaveBeenCalledTimes(1));
    vi.mocked(commands.getActiveRevision).mockResolvedValueOnce({
      status: "ok",
      data: {
        shelfId: "shelf-1",
        captureId: "capture-1",
        pngPath: "/cache/shelf-1/capture.png",
        locks: ["editor"],
        loaderStatus: "full",
        revision: {
          schemaVersion: 1,
          sourceShelfId: "shelf-1",
          sourceCaptureId: "capture-1",
          crop: { origin: { x: 0, y: 0 }, size: { width: 100, height: 80 } },
          size: { width: 100, height: 80 },
          annotations: [],
          badgeCounter: 1,
          activeTool: "arrow",
          activeColor: "red",
          activeStroke: "medium",
          metadata: { title: "", note: "", tags: [] },
        },
      },
    });
    eventHandlers.get("pixelgrab://companion-revealed")!({ payload: null });
    expect(await screen.findByTestId("revision-editor")).toBeInTheDocument();
  });

  it("cancels the backend edit immediately when closing before its scene was loaded", async () => {
    const commands = await import("$lib/ipc/commands");
    vi.mocked(commands.cancelRevision).mockClear();
    render(App);
    eventHandlers.get("pixelgrab://revision-close-requested")!({ payload: "shelf-1" });
    await waitFor(() =>
      expect(commands.cancelRevision).toHaveBeenCalledWith({ shelfId: "shelf-1" }),
    );
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByTestId("revision-editor")).not.toBeInTheDocument();
  });

  it("ignores a late edit check response after closing the backend edit", async () => {
    const commands = await import("$lib/ipc/commands");
    let resolveRevision!: (response: IpcResponse<RevisionContext | null>) => void;
    const pendingRevision = new Promise<IpcResponse<RevisionContext | null>>((resolve) => {
      resolveRevision = resolve;
    });
    vi.mocked(commands.getActiveRevision).mockReturnValueOnce(pendingRevision);
    render(App);
    await waitFor(() => expect(commands.getActiveRevision).toHaveBeenCalledTimes(1));
    eventHandlers.get("pixelgrab://revision-close-requested")!({ payload: "shelf-1" });
    await waitFor(() =>
      expect(commands.cancelRevision).toHaveBeenCalledWith({ shelfId: "shelf-1" }),
    );
    resolveRevision({
      status: "ok",
      data: {
        shelfId: "shelf-1",
        captureId: "capture-1",
        pngPath: "/cache/shelf-1/capture.png",
        locks: ["editor"],
        loaderStatus: "full",
        revision: {
          schemaVersion: 1,
          sourceShelfId: "shelf-1",
          sourceCaptureId: "capture-1",
          crop: { origin: { x: 0, y: 0 }, size: { width: 100, height: 80 } },
          size: { width: 100, height: 80 },
          annotations: [],
          badgeCounter: 1,
          activeTool: "arrow",
          activeColor: "red",
          activeStroke: "medium",
          metadata: { title: "", note: "", tags: [] },
        },
      },
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(screen.queryByTestId("revision-editor")).not.toBeInTheDocument();
  });

  it("cancels a scheduled edit check retry after closing the backend edit", async () => {
    const commands = await import("$lib/ipc/commands");
    vi.mocked(commands.getActiveRevision)
      .mockRejectedValueOnce(new Error("backend state is not ready"))
      .mockResolvedValueOnce({
        status: "ok",
        data: {
          shelfId: "shelf-1",
          captureId: "capture-1",
          pngPath: "/cache/shelf-1/capture.png",
          locks: ["editor"],
          loaderStatus: "full",
          revision: {
            schemaVersion: 1,
            sourceShelfId: "shelf-1",
            sourceCaptureId: "capture-1",
            crop: { origin: { x: 0, y: 0 }, size: { width: 100, height: 80 } },
            size: { width: 100, height: 80 },
            annotations: [],
            badgeCounter: 1,
            activeTool: "arrow",
            activeColor: "red",
            activeStroke: "medium",
            metadata: { title: "", note: "", tags: [] },
          },
        },
      });
    render(App);
    await waitFor(() => expect(commands.getActiveRevision).toHaveBeenCalledTimes(1));
    eventHandlers.get("pixelgrab://revision-close-requested")!({ payload: "shelf-1" });
    await waitFor(() =>
      expect(commands.cancelRevision).toHaveBeenCalledWith({ shelfId: "shelf-1" }),
    );
    await new Promise((resolve) => setTimeout(resolve, 150));
    expect(commands.getActiveRevision).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId("revision-editor")).not.toBeInTheDocument();
  });

  it("every button has either visible text or an aria-label", () => {
    const { container } = render(App);
    const buttons = container.querySelectorAll("button");
    expect(buttons.length).toBeGreaterThan(0);
    for (const button of buttons) {
      const text = (button.textContent ?? "").trim();
      const ariaLabel = button.getAttribute("aria-label")?.trim() ?? "";
      expect(text.length + ariaLabel.length).toBeGreaterThan(0);
    }
  });

  it("announces a commit failure forwarded from the hidden overlay", async () => {
    render(App);
    const handler = eventHandlers.get("pixelgrab://commit-failed");
    expect(handler).toBeTruthy();
    handler!({ payload: { message: "Clipboard unavailable" } });
    expect(await screen.findByRole("alert")).toHaveTextContent("Clipboard unavailable");
  });

  it("mounts the revision editor when a reopen event arrives", async () => {
    render(App);
    const handler = eventHandlers.get("pixelgrab://revision-opened");
    expect(handler).toBeTruthy();
    handler!({
      payload: {
        shelfId: "shelf-1",
        captureId: "capture-1",
        pngPath: "/cache/shelf-1/capture.png",
        locks: ["shelf"],
        loaderStatus: "full",
        revision: {
          schemaVersion: 1,
          sourceShelfId: "shelf-1",
          sourceCaptureId: "capture-1",
          crop: { origin: { x: 0, y: 0 }, size: { width: 10, height: 10 } },
          size: { width: 10, height: 10 },
          annotations: [],
          badgeCounter: 2,
          activeTool: "arrow",
          activeColor: "red",
          activeStroke: "medium",
          metadata: { title: "Reopened", note: "", tags: [] },
        },
      },
    });
    expect(await screen.findByTestId("revision-editor")).toBeTruthy();
    expect(screen.queryByTestId("open-settings")).not.toBeInTheDocument();
    await userEvent.click(screen.getByTestId("revision-details-toggle"));
    expect(screen.getByTestId("revision-title")).toHaveValue("Reopened");
    eventHandlers.get("pixelgrab://secondary-launch")!({ payload: { kind: "open_settings" } });
    expect(screen.getByTestId("revision-editor")).toBeInTheDocument();
    eventHandlers.get("pixelgrab://revision-closed")!({ payload: null });
    expect(await screen.findByRole("region", { name: "Recent screenshots" })).toBeInTheDocument();
    expect(screen.getByTestId("open-settings")).toBeEnabled();
  });

  it("shows the live capture shortcuts on the capture buttons", async () => {
    render(App);
    expect(await screen.findByTestId("region-hotkey")).toHaveTextContent("Ctrl+Shift+S");
    expect(screen.getByTestId("full-screen-hotkey")).toHaveTextContent("Ctrl+Shift+F");
  });
});
