/// <reference types="svelte" />
/// <reference types="vite/client" />

declare module "$contracts/data/hotkey_modifiers.json" {
  const value: {
    schemaVersion: number;
    modifiers: Array<{ canonical: string; aliases: string[] }>;
    rank: string[];
  };
  export default value;
}

declare module "$contracts/data/fonts/coverage.json" {
  const value: Array<[number, number]>;
  export default value;
}
