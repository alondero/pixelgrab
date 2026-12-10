import { test } from "node:test";
import { RuleTester } from "eslint";
import tseslint from "typescript-eslint";
import svelteParser from "svelte-eslint-parser";
import rule from "./no-comments.mjs";

const comment = { messageId: "comment" };

test("no-comments rule on TypeScript", () => {
  new RuleTester({ languageOptions: { parser: tseslint.parser } }).run("no-comments", rule, {
    valid: [
      "const a = 1;",
      "// eslint-disable-next-line no-console\nconsole.log(1);",
      "/* eslint-disable */\nconst a = 1;",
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
