import { beforeEach, describe, expect, it, vi } from "vitest";
import { getShelfPreferences, updateShelfPreferences } from "$lib/ipc/commands";
import { createPreferencesStore, sanitizeClient } from "./store.svelte";
import {
  MAX_LIFETIME_SECONDS,
  MAX_MARGIN_PX,
  MAX_VISIBLE_CARDS,
  MIN_LIFETIME_SECONDS,
  MIN_MARGIN_PX,
  MIN_VISIBLE_CARDS,
} from "./constants";
import type { ShelfPreferencesDto } from "$lib/ipc/types";

vi.mock("$lib/ipc/commands", () => ({
  getShelfPreferences: vi.fn(),
  updateShelfPreferences: vi.fn(),
}));

const mockedGet = vi.mocked(getShelfPreferences);
const mockedUpdate = vi.mocked(updateShelfPreferences);

function okResponse(data: ShelfPreferencesDto) {
  return { status: "ok" as const, data };
}

function errResponse(message: string) {
  return { status: "err" as const, error: { kind: "io" as const, message } };
}

const BASE: ShelfPreferencesDto = {
  schemaVersion: 1,
  corner: "bottom_right",
  targetMonitorId: null,
  marginPx: 24,
  autoDismissEnabled: true,
  lifetimeSeconds: 60,
  visibleCardCount: 4,
  showCountdown: true,
};

describe("sanitizeClient", () => {
  it("returns defaults for the canonical input", () => {
    const out = sanitizeClient(BASE);
    expect(out.corner).toBe("bottom_right");
    expect(out.marginPx).toBe(24);
    expect(out.lifetimeSeconds).toBe(60);
    expect(out.visibleCardCount).toBe(4);
  });

  it("clamps oversized margins down to MAX_MARGIN_PX", () => {
    const out = sanitizeClient({ ...BASE, marginPx: 9999 });
    expect(out.marginPx).toBe(MAX_MARGIN_PX);
  });

  it("clamps negative margins up to MIN_MARGIN_PX", () => {
    const out = sanitizeClient({ ...BASE, marginPx: -50 });
    expect(out.marginPx).toBe(MIN_MARGIN_PX);
  });

  it("clamps lifetimes to documented seconds range", () => {
    const tooShort = sanitizeClient({ ...BASE, lifetimeSeconds: 1 });
    expect(tooShort.lifetimeSeconds).toBe(MIN_LIFETIME_SECONDS);
    const tooLong = sanitizeClient({ ...BASE, lifetimeSeconds: 999_999 });
    expect(tooLong.lifetimeSeconds).toBe(MAX_LIFETIME_SECONDS);
  });

  it("clamps visible-card count to documented range", () => {
    const tooSmall = sanitizeClient({ ...BASE, visibleCardCount: 0 });
    expect(tooSmall.visibleCardCount).toBe(MIN_VISIBLE_CARDS);
    const tooLarge = sanitizeClient({ ...BASE, visibleCardCount: 99 });
    expect(tooLarge.visibleCardCount).toBe(MAX_VISIBLE_CARDS);
  });

  it("treats NaN as the minimum", () => {
    const out = sanitizeClient({ ...BASE, marginPx: Number.NaN });
    expect(out.marginPx).toBe(MIN_MARGIN_PX);
  });

  it("coerces booleans from truthy/falsy values", () => {
    const on = sanitizeClient({ ...BASE, autoDismissEnabled: 1 as unknown as boolean });
    expect(on.autoDismissEnabled).toBe(true);
    const off = sanitizeClient({ ...BASE, autoDismissEnabled: 0 as unknown as boolean });
    expect(off.autoDismissEnabled).toBe(false);
  });

  it("passes the corner enum through unchanged", () => {
    for (const corner of ["top_left", "top_right", "bottom_left", "bottom_right"] as const) {
      const out = sanitizeClient({ ...BASE, corner });
      expect(out.corner).toBe(corner);
    }
  });
});

describe("preferences store failures", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    mockedGet.mockResolvedValue(okResponse(BASE));
  });

  it("surfaces a failed write", async () => {
    mockedUpdate.mockResolvedValue(errResponse("could not save preferences"));
    const store = createPreferencesStore();
    await store.refresh();
    expect(store.error).toBeNull();
    await store.applyPatch({ marginPx: 30 });
    expect(store.error).toBe("could not save preferences");
  });

  it("surfaces a failed load", async () => {
    mockedGet.mockResolvedValue(errResponse("could not read preferences"));
    const store = createPreferencesStore();
    await store.refresh();
    expect(store.error).toBe("could not read preferences");
  });

  it("clears the error after a later successful write", async () => {
    mockedUpdate.mockResolvedValue(errResponse("could not save preferences"));
    const store = createPreferencesStore();
    await store.refresh();
    await store.applyPatch({ marginPx: 30 });
    expect(store.error).toBe("could not save preferences");
    mockedUpdate.mockResolvedValue(okResponse({ ...BASE, marginPx: 31 }));
    await store.applyPatch({ marginPx: 31 });
    expect(store.error).toBeNull();
  });

  it("clears the error after a successful commit", async () => {
    mockedUpdate.mockResolvedValue(errResponse("could not save preferences"));
    const store = createPreferencesStore();
    await store.refresh();
    await store.commitPreferences();
    expect(store.error).toBe("could not save preferences");
    mockedUpdate.mockResolvedValue(okResponse(BASE));
    await store.commitPreferences();
    expect(store.error).toBeNull();
  });
});
