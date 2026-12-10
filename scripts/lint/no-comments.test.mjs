import { test } from "node:test";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { ESLint, RuleTester } from "eslint";
import tseslint from "typescript-eslint";
import svelteParser from "svelte-eslint-parser";
import rule from "./no-comments.mjs";

const comment = { messageId: "comment" };

test("no-comments rule on TypeScript", () => {
  new RuleTester({ languageOptions: { parser: tseslint.parser } }).run("no-comments", rule, {
    valid: [
      "const a = 1;",
      "// @ts-expect-error untyped\nconst a: number = 'x';",
      "// prettier-ignore\nconst a = [1,2];",
      '/// <reference types="vite/client" />\nconst a = 1;',
      "/** @type {import('x').Config} */\nexport default {};",
      "const url = 'https://example.com';",
      "#!/usr/bin/env node\nconst a = 1;",
    ],
    invalid: [
      { code: "// explain\nconst a = 1;", errors: [comment] },
      { code: "const a = 1; // trailing", errors: [comment] },
      { code: "/* block */ const a = 1;", errors: [comment] },
      { code: "/** Doc comment. */\nexport const a = 1;", errors: [comment] },
      { code: "/// triple slash prose\nconst a = 1;", errors: [comment] },
      { code: "// TODO: later\n// second line\nconst a = 1;", errors: [comment, comment] },
      { code: "// eslint-disable-next-line no-console\nconsole.log(1);", errors: [comment] },
    ],
  });
});

test("no-comments rule on Svelte", () => {
  new RuleTester({
    languageOptions: { parser: svelteParser, parserOptions: { parser: tseslint.parser } },
  }).run("no-comments", rule, {
    valid: [
      '<script lang="ts">const a = 1;</script>\n<p>{a}</p>',
      "<!-- svelte-ignore a11y_missing_attribute -->\n<img src='x'>",
    ],
    invalid: [
      {
        code: '<script lang="ts">\n// note\nconst a = 1;\n</script>\n<p>{a}</p>',
        errors: [comment],
      },
      { code: "<!-- markup note -->\n<p>x</p>", errors: [comment] },
      {
        code: "<p>x</p>\n<style>\n/* style note */\np { color: red; }\n</style>",
        errors: [comment],
      },
    ],
  });
});

const repoRoot = fileURLToPath(new URL("../..", import.meta.url));

async function bannedCommentLines(code) {
  const eslint = new ESLint({ cwd: repoRoot });
  const [result] = await eslint.lintText(code, { filePath: "src/lib/__ratchet_probe.ts" });
  return result.messages
    .filter((message) => message.ruleId === "pixelgrab/no-comments")
    .map((message) => message.line);
}

test("repo config: a next-line disable directive cannot hide a comment", async () => {
  const code =
    "// eslint-disable-next-line pixelgrab/no-comments\n// hidden\nexport const a = 1;\n";
  assert.deepEqual(await bannedCommentLines(code), [1, 2]);
});

test("repo config: a file-level disable directive cannot hide a comment", async () => {
  const code = "/* eslint-disable pixelgrab/no-comments */\n// hidden\nexport const a = 1;\n";
  assert.deepEqual(await bannedCommentLines(code), [1, 2]);
});

test("repo config: a bare disable directive cannot hide a comment", async () => {
  const code = "/* eslint-disable */\n// hidden\nexport const a = 1;\n";
  assert.deepEqual(await bannedCommentLines(code), [1, 2]);
});
