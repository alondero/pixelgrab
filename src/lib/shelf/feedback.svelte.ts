export type FeedbackKind = "success" | "error" | "info";

export interface FeedbackEntry {
  /** Monotonic ms when the entry was created. */
  at: number;
  /** Stable string label for the message; no PII or paths. */
  text: string;
  /** Visual / aural emphasis. */
  kind: FeedbackKind;
}

export function createFeedbackStore(): {
  readonly message: FeedbackEntry | null;
  flash(text: string, kind: FeedbackKind): void;
  clear(): void;
} {
  let message = $state<FeedbackEntry | null>(null);
  let timer: ReturnType<typeof setTimeout> | null = null;

  function clear() {
    if (timer !== null) {
      clearTimeout(timer);
      timer = null;
    }
    message = null;
  }

  function flash(text: string, kind: FeedbackKind) {
    if (timer !== null) {
      clearTimeout(timer);
    }
    const at = Date.now();
    message = { at, text, kind };
    timer = setTimeout(() => {
      message = null;
      timer = null;
    }, 3_500);
  }

  return {
    get message() {
      return message;
    },
    flash,
    clear,
  };
}
