import { getShelfPreferences, updateShelfPreferences } from "$lib/ipc/commands";
import type { ShelfPreferencesDto } from "$lib/ipc/types";
import {
  MAX_LIFETIME_SECONDS,
  MAX_MARGIN_PX,
  MAX_VISIBLE_CARDS,
  MIN_LIFETIME_SECONDS,
  MIN_MARGIN_PX,
  MIN_VISIBLE_CARDS,
} from "./constants";

const DEFAULT_PREFS: ShelfPreferencesDto = {
  schemaVersion: 1,
  corner: "bottom_right",
  targetMonitorId: null,
  marginPx: 24,
  autoDismissEnabled: false,
  lifetimeSeconds: 60,
  visibleCardCount: 4,
  showCountdown: true,
};

function clamp(value: number, min: number, max: number): number {
  if (Number.isNaN(value)) return min;
  return Math.max(min, Math.min(max, value));
}

export function sanitizeClient(prefs: ShelfPreferencesDto): ShelfPreferencesDto {
  return {
    schemaVersion: 1,
    corner: prefs.corner,
    targetMonitorId: prefs.targetMonitorId ?? null,
    marginPx: clamp(prefs.marginPx, MIN_MARGIN_PX, MAX_MARGIN_PX),
    autoDismissEnabled: !!prefs.autoDismissEnabled,
    lifetimeSeconds: clamp(prefs.lifetimeSeconds, MIN_LIFETIME_SECONDS, MAX_LIFETIME_SECONDS),
    visibleCardCount: clamp(prefs.visibleCardCount, MIN_VISIBLE_CARDS, MAX_VISIBLE_CARDS),
    showCountdown: !!prefs.showCountdown,
  };
}

export function createPreferencesStore() {
  let current = $state<ShelfPreferencesDto>({ ...DEFAULT_PREFS });
  let loading = $state(false);
  let lastError = $state<string | null>(null);

  async function refresh(): Promise<void> {
    loading = true;
    lastError = null;
    const response = await getShelfPreferences();
    if (response.status === "ok") {
      current = response.data;
    } else {
      lastError = response.error.message;
    }
    loading = false;
  }

  async function applyPatch(patch: Partial<ShelfPreferencesDto>): Promise<void> {
    const next = sanitizeClient({ ...current, ...patch });
    current = next;
    const response = await updateShelfPreferences({
      preferences: next,
      commit: false,
    });
    if (response.status === "err") {
      lastError = response.error.message;
    } else {
      lastError = null;
    }
  }

  async function commitPreferences(): Promise<void> {
    const sanitized = sanitizeClient(current);
    current = sanitized;
    const response = await updateShelfPreferences({
      preferences: sanitized,
      commit: true,
    });
    if (response.status === "ok") {
      current = response.data;
      lastError = null;
    } else {
      lastError = response.error.message;
    }
  }

  return {
    get value() {
      return current;
    },
    get loading() {
      return loading;
    },
    get error() {
      return lastError;
    },
    refresh,
    applyPatch,
    commitPreferences,
  };
}

export type PreferencesStore = ReturnType<typeof createPreferencesStore>;
