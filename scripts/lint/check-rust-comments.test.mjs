import assert from "node:assert/strict";
import { test } from "node:test";
import {
  RULE,
  compare,
  countableComments,
  lexComments,
  prune,
  suppressAll,
} from "./check-rust-comments.mjs";

const texts = (source) => countableComments(source).map((comment) => comment.text);

test("finds line, block, nested block and doc comments", () => {
  const source = [
    "// plain",
    "/// doc",
    "//! inner doc",
    "/* outer /* inner */ still outer */",
    "fn main() {}",
  ].join("\n");
  assert.deepEqual(texts(source), [
    "// plain",
    "/// doc",
    "//! inner doc",
    "/* outer /* inner */ still outer */",
  ]);
});

test("ignores comment markers inside strings, raw strings and chars", () => {
  const source = [
    'let a = "// not a comment";',
    'let b = r#"/* nor this */"#;',
    'let c = b"//";',
    "let d = '/';",
    "let e = '\\'';",
    'let f = "escaped \\" // still string";',
  ].join("\n");
  assert.deepEqual(lexComments(source), []);
});

test("treats lifetimes as lifetimes, not char literals", () => {
  const source = "fn f<'a>(x: &'a str) -> &'static str { x } // tail";
  assert.deepEqual(texts(source), ["// tail"]);
});

test("reports the starting line of each comment", () => {
  const source = 'let s = "a\nb";\n/* x\ny */\n// z';
  assert.deepEqual(
    lexComments(source).map((comment) => comment.line),
    [3, 5],
  );
});

test("exempts SAFETY comments and their continuation lines only", () => {
  const source = [
    "// SAFETY: the handle is owned",
    "// for the whole call.",
    "unsafe { f() }",
    "// unrelated",
  ].join("\n");
  assert.deepEqual(texts(source), ["// unrelated"]);
});

test("only plain line comments can be SAFETY exemptions", () => {
  const source = ["/// SAFETY: doc text", "/* SAFETY: block text */", "//! SAFETY: inner doc"].join(
    "\n",
  );
  assert.equal(texts(source).length, 3);
});

test("a doc comment does not continue a SAFETY block", () => {
  const source = ["// SAFETY: fine", "/// documented"].join("\n");
  assert.deepEqual(texts(source), ["/// documented"]);
});

const entry = (count) => ({ [RULE]: { count } });
const counted = (n) => Array.from({ length: n }, (_, line) => ({ line, text: "//" }));

test("compare flags files over and under their baseline", () => {
  const baseline = { "a.rs": entry(2), "b.rs": entry(3), "c.rs": entry(1) };
  const counts = new Map([
    ["a.rs", counted(3)],
    ["b.rs", counted(1)],
    ["c.rs", counted(1)],
    ["new.rs", counted(1)],
  ]);
  const { over, under } = compare(baseline, counts);
  assert.deepEqual(
    over.map((item) => item.file),
    ["a.rs", "new.rs"],
  );
  assert.deepEqual(
    under.map((item) => item.file),
    ["b.rs"],
  );
});

test("prune only lowers counts and drops cleared files", () => {
  const baseline = { "a.rs": entry(2), "b.rs": entry(3), "gone.rs": entry(4) };
  const counts = new Map([
    ["a.rs", counted(5)],
    ["b.rs", counted(1)],
    ["new.rs", counted(2)],
  ]);
  assert.deepEqual(prune(baseline, counts), { "a.rs": entry(2), "b.rs": entry(1) });
});

test("suppressAll records every file with comments", () => {
  const counts = new Map([
    ["b.rs", counted(1)],
    ["a.rs", counted(2)],
  ]);
  assert.deepEqual(suppressAll(counts), { "a.rs": entry(2), "b.rs": entry(1) });
});
