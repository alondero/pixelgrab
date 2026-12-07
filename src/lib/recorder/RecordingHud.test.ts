import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { tick } from "svelte";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { RecordingStatus } from "$lib/ipc/types";
import RecordingHud from "./RecordingHud.svelte";

const ipc = vi.hoisted(() => ({
  getRegionRecordingStatus: vi.fn(),
  pauseRegionRecording: vi.fn(),
  resumeRegionRecording: vi.fn(),
  stopRegionRecording: vi.fn(),
  cancelRegionRecording: vi.fn(),
}));
const closeWindow = vi.hoisted(() => vi.fn());
const events = vi.hoisted(() => ({
  handlers: new Map<string, (event: { payload: unknown }) => void>(),
}));

vi.mock("$lib/ipc/commands", () => ipc);
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, handler: (event: { payload: unknown }) => void) => {
    events.handlers.set(name, handler);
    return Promise.resolve(() => events.handlers.delete(name));
  },
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ close: closeWindow }),
}));

function status(state: RecordingStatus["state"], durationMs = 3_000): RecordingStatus {
  return {
    recordingId: "rec-1",
    state,
    region: { origin: { x: 0, y: 0 }, size: { width: 320, height: 180 } },
    monitorId: "65537",
    durationMs,
  };
}

describe("RecordingHud", () => {
  beforeEach(() => {
    for (const mock of Object.values(ipc)) mock.mockReset();
    closeWindow.mockReset();
    ipc.getRegionRecordingStatus.mockResolvedValue({ status: "ok", data: status("recording") });
  });

  it("names the recording state in text, not only colour", async () => {
    const { getByTestId, getByRole } = render(RecordingHud);
    await waitFor(() => expect(getByTestId("recording-time").textContent).toBe("0:03"));
    expect(getByTestId("recording-state").textContent).toBe("REC");

    ipc.pauseRegionRecording.mockResolvedValue({ status: "ok", data: status("paused") });
    await fireEvent.click(getByRole("button", { name: "Pause" }));
    await waitFor(() => expect(getByTestId("recording-state").textContent).toBe("PAUSED"));
  });

  it("shows a capture rejected while recording without interrupting the controls", async () => {
    const { getByTestId, getByRole, queryByTestId } = render(RecordingHud);
    await waitFor(() => expect(getByTestId("recording-state").textContent).toBe("REC"));
    await waitFor(() => expect(events.handlers.has("pixelgrab://recording-notice")).toBe(true));
    // Fake only the notice's own timer; Testing Library polls with real ones.
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      events.handlers.get("pixelgrab://recording-notice")?.({
        payload: "Recording in progress — stop or cancel first",
      });
      await tick();
      const notice = getByTestId("recording-notice");
      expect(notice.textContent).toBe("Recording in progress — stop or cancel first");
      expect(notice.getAttribute("role")).toBe("status");
      expect(getByRole("button", { name: "Stop" })).toBeTruthy();
      vi.advanceTimersByTime(4_000);
    } finally {
      vi.useRealTimers();
    }
    await tick();
    expect(queryByTestId("recording-notice")).toBeNull();
    expect(getByTestId("recording-state").textContent).toBe("REC");
  });

  it("discards the recording with Cancel", async () => {
    ipc.cancelRegionRecording.mockResolvedValue({ status: "ok", data: null });
    const { getByRole } = render(RecordingHud);
    await fireEvent.click(getByRole("button", { name: "Cancel recording" }));
    expect(ipc.cancelRegionRecording).toHaveBeenCalledOnce();
    expect(ipc.stopRegionRecording).not.toHaveBeenCalled();
  });

  it("keeps a failed stop visible until the user closes it", async () => {
    ipc.stopRegionRecording.mockResolvedValue({
      status: "err",
      error: { kind: "capture_unavailable", message: "encode failed" },
    });
    const { getByRole, getByTestId } = render(RecordingHud);
    await fireEvent.click(getByRole("button", { name: "Stop" }));

    const alert = await waitFor(() => getByRole("alert"));
    expect(alert.textContent).toContain("Recording failed");
    expect(getByTestId("recording-failed").getAttribute("title")).toBe("encode failed");

    // The recording is over, but the poll must not close the message.
    ipc.getRegionRecordingStatus.mockResolvedValue({ status: "ok", data: null });
    await new Promise((done) => setTimeout(done, 300));
    expect(closeWindow).not.toHaveBeenCalled();

    await fireEvent.click(getByRole("button", { name: "Close" }));
    expect(closeWindow).toHaveBeenCalled();
  });

  it("collects the outcome when the recorder stops on its own", async () => {
    ipc.getRegionRecordingStatus.mockResolvedValue({ status: "ok", data: status("stopped") });
    ipc.stopRegionRecording.mockResolvedValue({
      status: "err",
      error: { kind: "monitor_query_failed", message: "monitor gone" },
    });
    const { getByRole } = render(RecordingHud);
    await waitFor(() => expect(ipc.stopRegionRecording).toHaveBeenCalledOnce());
    expect((await waitFor(() => getByRole("alert"))).textContent).toContain("Recording failed");
  });
});
