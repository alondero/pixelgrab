import { afterEach, describe, expect, it } from "vitest";
import type { HotkeyBindingsDto } from "$lib/ipc/types";
import modifierAliases from "$contracts/data/hotkey_modifiers.json";
import {
  actionBinding,
  canonicaliseChord,
  displayChord,
  HOTKEY_ACTIONS,
  HOTKEY_LABELS,
  setActionBinding,
} from "./store.svelte";

const SAMPLE: HotkeyBindingsDto = {
  schemaVersion: 1,
  regionCapture: "CommandOrControl+Shift+S",
  fullScreenCapture: "CommandOrControl+Shift+F",
  shelfToggle: "CommandOrControl+Shift+L",
  paused: false,
};

describe("hotkey store helpers", () => {
  it("lists the three canonical actions in order", () => {
    expect(HOTKEY_ACTIONS).toEqual(["region_capture", "full_screen_capture", "shelf_toggle"]);
  });

  it("exposes a label for every action", () => {
    for (const action of HOTKEY_ACTIONS) {
      expect(HOTKEY_LABELS[action]).toBeTruthy();
    }
  });

  it("reads and writes a single action binding", () => {
    expect(actionBinding(SAMPLE, "region_capture")).toBe("CommandOrControl+Shift+S");
    const next = setActionBinding(SAMPLE, "full_screen_capture", "F12");
    expect(actionBinding(next, "full_screen_capture")).toBe("F12");
    expect(actionBinding(next, "region_capture")).toBe("CommandOrControl+Shift+S");
  });

  it("treats an unset binding as undefined", () => {
    const empty: HotkeyBindingsDto = { schemaVersion: 1 };
    expect(actionBinding(empty, "shelf_toggle")).toBeUndefined();
  });

  it("clears an action binding when the new value is null", () => {
    const cleared = setActionBinding(SAMPLE, "shelf_toggle", null);
    expect(actionBinding(cleared, "shelf_toggle")).toBeUndefined();
    expect(actionBinding(cleared, "region_capture")).toBe("CommandOrControl+Shift+S");
  });
});

describe("canonicaliseChord", () => {
  it("canonicalises modifier aliases", () => {
    expect(canonicaliseChord(["Ctrl", "S"])).toBe("CommandOrControl+S");
    expect(canonicaliseChord(["cmd", "shift", "s"])).toBe("CommandOrControl+Shift+S");
    expect(canonicaliseChord(["alt", "f4"])).toBe("Alt+F4");
    expect(canonicaliseChord(["Meta", "Win"])).toBeNull();
    expect(canonicaliseChord(["Meta", "Tab"])).toBe("Super+TAB");
  });

  it("sorts modifiers in canonical order", () => {
    expect(canonicaliseChord(["Shift", "Ctrl", "Alt", "S"])).toBe("CommandOrControl+Alt+Shift+S");
  });

  it("rejects bare main keys without a modifier", () => {
    expect(canonicaliseChord(["S"])).toBeNull();
  });

  it("accepts function keys without a modifier", () => {
    expect(canonicaliseChord(["F12"])).toBe("F12");
  });

  it("rejects two main keys", () => {
    expect(canonicaliseChord(["Ctrl", "A", "B"])).toBeNull();
  });

  it("rejects empty chord", () => {
    expect(canonicaliseChord([])).toBeNull();
  });

  it("deduplicates repeated modifiers", () => {
    expect(canonicaliseChord(["Ctrl", "Control", "S"])).toBe("CommandOrControl+S");
  });
});

describe("displayChord", () => {
  const originalUserAgent = navigator.userAgent;

  afterEach(() => {
    Object.defineProperty(navigator, "userAgent", {
      value: originalUserAgent,
      configurable: true,
    });
  });

  function useUserAgent(value: string) {
    Object.defineProperty(navigator, "userAgent", { value, configurable: true });
  }

  it("returns null for a missing chord", () => {
    expect(displayChord(null)).toBeNull();
    expect(displayChord(undefined)).toBeNull();
    expect(displayChord("")).toBeNull();
  });

  it("renders Windows chords with Ctrl and Win", () => {
    useUserAgent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(displayChord("CommandOrControl+Shift+S")).toBe("Ctrl+Shift+S");
    expect(displayChord("Super+TAB")).toBe("Win+Tab");
    expect(displayChord("Control+ESCAPE")).toBe("Ctrl+Esc");
  });

  it("renders Apple chords with Cmd", () => {
    useUserAgent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)");
    expect(displayChord("CommandOrControl+Shift+S")).toBe("Cmd+Shift+S");
    expect(displayChord("Super+TAB")).toBe("Cmd+Tab");
  });

  it("keeps the legacy Meta alias mapped", () => {
    useUserAgent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    expect(displayChord("Meta+S")).toBe("Win+S");
  });

  it("renders the canonical Super chord produced by the canonicaliser", () => {
    useUserAgent("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
    const chord = canonicaliseChord(["Meta", "Tab"]);
    expect(chord).toBe("Super+TAB");
    expect(displayChord(chord)).toBe("Win+Tab");
  });
});

describe("modifier alias round-trip via shared JSON", () => {
  type ModifierAliasTable = {
    modifiers: Array<{ canonical: string; aliases: string[] }>;
    rank: string[];
  };

  it("resolves every alias in the shared JSON to its canonical name", () => {
    const table = modifierAliases as ModifierAliasTable;
    expect(table.modifiers.length).toBeGreaterThan(0);
    for (const entry of table.modifiers) {
      for (const alias of entry.aliases) {
        const chord = canonicaliseChord([alias, "S"]);
        expect(
          chord,
          `alias ${alias} must canonicalise to ${entry.canonical}, got ${chord}`,
        ).toMatch(new RegExp(`^${entry.canonical}\\+S$`));
      }
    }
  });

  it("respects the rank order declared in the shared JSON", () => {
    const table = modifierAliases as ModifierAliasTable;
    const canonicals = table.modifiers.map((m) => m.canonical);
    const reverseInput = [...canonicals].reverse().concat(["S"]);
    const chord = canonicaliseChord(reverseInput);
    expect(chord).not.toBeNull();
    const parts = chord!.split("+");
    const expected = [...table.rank, "S"];
    expect(parts).toEqual(expected);
  });
});
