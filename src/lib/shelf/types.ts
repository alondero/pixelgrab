import type {
  ShelfPosition,
  ShelfQueueCard,
  ShelfQueueSnapshot,
  ShelfTimerConfig,
  ShelfTimerState,
} from "$lib/ipc/types";

export type {
  ShelfPosition,
  ShelfQueueCard,
  ShelfQueueSnapshot,
  ShelfTimerConfig,
  ShelfTimerState,
};

export interface ShelfCardView {
  shelfId: string;
  captureId: string;
  pngPath: string;
  sizeBytes: number;
  createdAtMs: number;
  bounds: import("$lib/ipc/types").PhysicalBounds;
  metadata: import("$lib/ipc/types").CacheEntryMetadata;
}

export interface ShelfClearedEvent {
  /** Shelf id of the entry that was fully removed. */
  shelfId: string;
}
