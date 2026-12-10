import { describe, expect, it } from "vitest";

const modules = import.meta.glob<string>(["./**/*.ts", "!./**/*.svelte.ts", "!./**/*.test.ts"], {
  query: "?raw",
  import: "default",
  eager: true,
});

const RUNE = /\$(state|derived|effect|props|bindable|inspect|host)\s*[<(.]/;

describe("Svelte runes", () => {
  it("scans the frontend entrypoints", () => {
    expect(Object.keys(modules)).toContain("./main.ts");
  });

  it("appear only in files the Svelte compiler transforms", () => {
    const offenders = Object.entries(modules)
      .filter(([, source]) => RUNE.test(source))
      .map(([path]) => path);
    expect(offenders).toEqual([]);
  });
});
