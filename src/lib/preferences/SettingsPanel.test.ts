import { describe, it, expect, vi } from "vitest";
import { render, screen } from "@testing-library/svelte";
import userEvent from "@testing-library/user-event";
import SettingsPanel from "./SettingsPanel.svelte";
import type { PreferencesStore } from "./store.svelte";
import type { ShelfPreferencesDto } from "$lib/ipc/types";

const SAMPLE: ShelfPreferencesDto = {
  schemaVersion: 1,
  corner: "bottom_right",
  targetMonitorId: null,
  marginPx: 24,
  autoDismissEnabled: true,
  lifetimeSeconds: 60,
  visibleCardCount: 4,
  showCountdown: true,
};

function fakeStore(
  value: ShelfPreferencesDto = SAMPLE,
  error: string | null = null,
): {
  store: PreferencesStore;
  applyPatch: ReturnType<typeof vi.fn>;
  commitPreferences: ReturnType<typeof vi.fn>;
} {
  const applyPatch = vi.fn(async () => {});
  const commitPreferences = vi.fn(async () => {});
  const store = {
    get value() {
      return value;
    },
    get loading() {
      return false;
    },
    get error() {
      return error;
    },
    refresh: vi.fn(async () => {}),
    applyPatch,
    commitPreferences,
  } as unknown as PreferencesStore;
  return { store, applyPatch, commitPreferences };
}

describe("SettingsPanel", () => {
  it("renders all four corner buttons", () => {
    const { store } = fakeStore();
    render(SettingsPanel, { store });
    expect(screen.getByTestId("corner-top_left")).toBeTruthy();
    expect(screen.getByTestId("corner-top_right")).toBeTruthy();
    expect(screen.getByTestId("corner-bottom_left")).toBeTruthy();
    expect(screen.getByTestId("corner-bottom_right")).toBeTruthy();
  });

  it("marks the current corner as pressed", () => {
    const { store } = fakeStore();
    render(SettingsPanel, { store });
    const br = screen.getByTestId("corner-bottom_right") as HTMLButtonElement;
    expect(br.getAttribute("aria-pressed")).toBe("true");
    const tl = screen.getByTestId("corner-top_left") as HTMLButtonElement;
    expect(tl.getAttribute("aria-pressed")).toBe("false");
  });

  it("clicking a corner patch fires applyPatch", async () => {
    const user = userEvent.setup();
    const { store, applyPatch } = fakeStore();
    render(SettingsPanel, { store });
    await user.click(screen.getByTestId("corner-top_left"));
    expect(applyPatch).toHaveBeenCalledWith({ corner: "top_left" });
  });

  it("applies changes immediately and offers no Apply button", async () => {
    const user = userEvent.setup();
    const { store, applyPatch } = fakeStore();
    render(SettingsPanel, { store });
    expect(screen.queryByTestId("apply-button")).toBeNull();
    await user.click(screen.getByTestId("corner-top_right"));
    expect(applyPatch).toHaveBeenCalledWith({ corner: "top_right" });
  });

  it("shows lifetime presets when auto-dismiss is enabled", () => {
    const { store } = fakeStore();
    render(SettingsPanel, { store });
    const chip = screen.getByTestId("lifetime-preset-30") as HTMLButtonElement;
    expect(chip).toBeTruthy();
    expect(chip.disabled).toBe(false);
    expect((screen.getByTestId("lifetime-slider") as HTMLInputElement).disabled).toBe(false);
  });

  it("keeps lifetime presets visible but disabled when auto-dismiss is disabled", () => {
    const off = { ...SAMPLE, autoDismissEnabled: false };
    const { store } = fakeStore(off);
    render(SettingsPanel, { store });
    const chip = screen.getByTestId("lifetime-preset-30") as HTMLButtonElement;
    expect(chip).toBeTruthy();
    expect(chip.disabled).toBe(true);
    expect((screen.getByTestId("lifetime-slider") as HTMLInputElement).disabled).toBe(true);
  });

  it("clicking a lifetime preset patch fires applyPatch", async () => {
    const user = userEvent.setup();
    const { store, applyPatch } = fakeStore();
    render(SettingsPanel, { store });
    await user.click(screen.getByTestId("lifetime-preset-30"));
    expect(applyPatch).toHaveBeenCalledWith({ lifetimeSeconds: 30 });
  });

  it("renders margin, visible-card, and countdown controls", () => {
    const { store } = fakeStore();
    render(SettingsPanel, { store });
    expect(screen.getByTestId("margin-slider")).toBeTruthy();
    expect(screen.getByTestId("visible-card-stepper")).toBeTruthy();
    expect(screen.getByTestId("countdown-toggle")).toBeTruthy();
    expect(screen.getByTestId("auto-dismiss-toggle")).toBeTruthy();
  });

  it("offers a cursor-monitor option in the display picker", () => {
    const { store } = fakeStore();
    render(SettingsPanel, { store });
    const option = screen.getByTestId("display-option-cursor") as HTMLOptionElement;
    expect(option.value).toBe("cursor");
  });

  it("selecting the cursor option patches targetMonitorId to 'cursor'", async () => {
    const user = userEvent.setup();
    const { store, applyPatch } = fakeStore();
    render(SettingsPanel, { store });
    await user.selectOptions(screen.getByTestId("display-picker"), "cursor");
    expect(applyPatch).toHaveBeenCalledWith({ targetMonitorId: "cursor" });
  });

  it("renders a placement preview whose shelf rect sits at the chosen corner", () => {
    const { store } = fakeStore();
    render(SettingsPanel, { store });
    const preview = screen.getByTestId("placement-preview");
    expect(preview).toBeTruthy();
    const rect = screen.getByTestId("placement-rect");
    expect(rect.getAttribute("data-corner")).toBe("bottom_right");
    expect(rect.getAttribute("data-margin")).toBe("24");
  });

  it("moves the preview shelf rect when the corner changes in prefs", () => {
    const { store } = fakeStore({ ...SAMPLE, corner: "top_left" });
    render(SettingsPanel, { store });
    expect(screen.getByTestId("placement-rect").getAttribute("data-corner")).toBe("top_left");
  });

  it("names the lifetime slider for assistive technology", () => {
    const { store } = fakeStore();
    render(SettingsPanel, { store });
    expect(screen.getByRole("slider", { name: /lifetime/i })).toBeTruthy();
  });

  it("shows a preferences error banner when the store reports a failure", () => {
    const { store } = fakeStore(SAMPLE, "Could not save preferences");
    render(SettingsPanel, { store });
    const alert = screen.getByTestId("settings-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("Could not save preferences");
  });

  it("shows no preferences error banner while the store is healthy", () => {
    const { store } = fakeStore();
    render(SettingsPanel, { store });
    expect(screen.queryByTestId("settings-error")).toBeNull();
  });
});
