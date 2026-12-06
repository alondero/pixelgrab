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
});
