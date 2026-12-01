/** Commit destinations exposed by the overlay keyboard shortcuts. */
export type CommitTarget = "shelf" | "clipboard";

/** Map a keyboard destination to the wire flags consumed by request_commit.
 * Both Done (Enter) and Copy (Ctrl+C) publish to the corner sticky dock and
 * copy to the clipboard so finishing editing always makes the image draggable. */
export function commitOptions(_target: CommitTarget): {
  toShelf: boolean;
  toClipboard: boolean;
} {
  return { toShelf: true, toClipboard: true };
}
