import { describe, expect, it } from "vitest";
import { commitOptions } from "./commitIntent";

describe("overlay commit destinations", () => {
  it("publishes Enter to the shelf dock and clipboard", () => {
    expect(commitOptions("shelf")).toEqual({ toShelf: true, toClipboard: true });
  });

  it("publishes Ctrl+C to both clipboard and shelf dock so edited captures stay draggable", () => {
    expect(commitOptions("clipboard")).toEqual({ toShelf: true, toClipboard: true });
  });
});
