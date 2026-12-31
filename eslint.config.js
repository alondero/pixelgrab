import js from "@eslint/js";
import tseslint from "typescript-eslint";
import svelte from "eslint-plugin-svelte";
import svelteParser from "svelte-eslint-parser";
import globals from "globals";
import noComments from "./scripts/lint/no-comments.mjs";

export default [
  {
    ignores: [
      "node_modules/**",
      "dist/**",
      "build/**",
      "target/**",
      "coverage/**",
      "src-tauri/**",
      "src-tauri/gen/**",
      "**/*.cjs",
      ".claude/**",
      ".opencode/**",
      ".tmp_*/**",
      ".playwright-cli/**",
      "fixtures/local/**",
    ],
  },
  {
    linterOptions: {
      noInlineConfig: true,
    },
  },
  js.configs.recommended,
  ...tseslint.configs.recommended,
  ...svelte.configs["flat/recommended"],
  {
    languageOptions: {
      globals: {
        ...globals.browser,
        ...globals.node,
      },
      parserOptions: {
        ecmaVersion: 2022,
        sourceType: "module",
      },
    },
    plugins: {
      pixelgrab: { rules: { "no-comments": noComments } },
    },
    rules: {
      "pixelgrab/no-comments": "error",
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
      "@typescript-eslint/no-explicit-any": "warn",
      "no-console": ["warn", { allow: ["warn", "error", "info"] }],
    },
  },
  {
    files: ["**/*.svelte"],
    languageOptions: {
      parser: svelteParser,
      parserOptions: {
        parser: tseslint.parser,
        extraFileExtensions: [".svelte"],
      },
    },
    rules: {
      "svelte/no-at-html-tags": "off",
    },
  },
  {
    files: ["src/**/*.test.ts", "src/**/*.spec.ts"],
    rules: {
      "@typescript-eslint/no-explicit-any": "off",
    },
  },
  {
    files: ["scripts/generate-icons.mjs", "scripts/generate-ico.mjs"],
    rules: {
      "no-console": "off",
      "no-constant-condition": "off",
      "@typescript-eslint/no-unused-expressions": "off",
    },
  },
];
