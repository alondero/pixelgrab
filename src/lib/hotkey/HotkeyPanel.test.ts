import { fireEvent, render, waitFor } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import HotkeyPanel from "./HotkeyPanel.svelte";
import type { HotkeyStore } from "./store.svelte";
import type { HotkeyBindingsDto } from "$lib/ipc/types";

function makeStore() {
  const bindings: HotkeyBindingsDto = {
    schemaVersion: 1,
    regionCapture: "CommandOrControl+Shift+S",
    fullScreenCapture: "CommandOrControl+Shift+F",
    shelfToggle: "CommandOrControl+Shift+L",
    paused: false,
  };
  const setBinding = vi.fn().mockResolvedValue(undefined);
  const store = {
    get value() {
      return bindings;
    },
    get status() {
      return { active: true, paused: false };
    },
    get loading() {
      return false;
    },
    get error() {
      return null;
    },
    refresh: vi.fn(),
    setBinding,
    togglePaused: vi.fn(),
  } as HotkeyStore;
  return { store, setBinding };
}

describe("HotkeyPanel capture", () => {
  it("shows the platform chord in the rebind preview", async () => {
    const originalUserAgent = navigator.userAgent;
    Object.defineProperty(navigator, "userAgent", {
      value: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
      configurable: true,
    });
    try {
      const { store } = makeStore();
      const { getByTestId } = render(HotkeyPanel, { store });

      await fireEvent.click(getByTestId("hotkey-rebind-region_capture"));
      expect(getByTestId("hotkey-preview").textContent?.trim()).toContain("Listening");

      await fireEvent.keyDown(window, { key: "s", ctrlKey: true, shiftKey: true });
      expect(getByTestId("hotkey-preview").textContent?.trim()).toBe("Ctrl+Shift+S");
    } finally {
      Object.defineProperty(navigator, "userAgent", {
        value: originalUserAgent,
        configurable: true,
      });
    }
  });

  it("does not overwrite the captured chord when Enter confirms it", async () => {
    const { store, setBinding } = makeStore();
    const { getByTestId } = render(HotkeyPanel, { store });

    (getByTestId("hotkey-rebind-region_capture") as HTMLButtonElement).click();
    await fireEvent.keyDown(window, { key: "s", ctrlKey: true, shiftKey: true });
    await fireEvent.keyUp(window, { key: "s", ctrlKey: true, shiftKey: true });
    await fireEvent.keyDown(window, { key: "Enter" });
    await fireEvent.keyUp(window, { key: "Enter" });

    await waitFor(() => expect(setBinding).toHaveBeenCalledTimes(1));
    expect(setBinding).toHaveBeenCalledWith("region_capture", "CommandOrControl+Shift+S");
  });

  it("stops intercepting keys when it unmounts during a capture", async () => {
    const { store } = makeStore();
    const { getByTestId, unmount } = render(HotkeyPanel, { store });
    await fireEvent.click(getByTestId("hotkey-rebind-region_capture"));
    unmount();

    const event = new KeyboardEvent("keydown", { key: "a", cancelable: true });
    window.dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
  });
});
