import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

export const RULE = "rust/no-comments";
export const BASELINE_FILE = "rust-comment-suppressions.json";

function rawStringEnd(source, start) {
  let i = start;
  let hashes = 0;
  while (source[i] === "#") {
    hashes += 1;
    i += 1;
  }
  if (source[i] !== '"') return -1;
  const terminator = '"' + "#".repeat(hashes);
  const end = source.indexOf(terminator, i + 1);
  return end === -1 ? source.length : end + terminator.length;
}

function quotedEnd(source, start, quote) {
  let i = start;
  while (i < source.length) {
    if (source[i] === "\\") i += 2;
    else if (source[i] === quote) return i + 1;
    else i += 1;
  }
  return source.length;
}

function charLiteralEnd(source, start) {
  if (source[start] === "\\") return quotedEnd(source, start, "'");
  const codePoint = source.codePointAt(start);
  const width = codePoint > 0xffff ? 2 : 1;
  return source[start + width] === "'" ? start + width + 1 : -1;
}

function blockCommentEnd(source, start) {
  let depth = 1;
  let i = start + 2;
  while (i < source.length && depth > 0) {
    if (source.startsWith("/*", i)) {
      depth += 1;
      i += 2;
    } else if (source.startsWith("*/", i)) {
      depth -= 1;
      i += 2;
    } else {
      i += 1;
    }
  }
  return i;
}

function isIdentChar(ch) {
  return ch !== undefined && /[A-Za-z0-9_]/.test(ch);
}

export function lexComments(source) {
  const comments = [];
  let line = 1;
  let i = 0;
  const advanceTo = (end) => {
    for (let k = i; k < end; k += 1) if (source[k] === "\n") line += 1;
    i = end;
  };
  while (i < source.length) {
    const ch = source[i];
    const prev = source[i - 1];
    if (source.startsWith("//", i)) {
      const end = source.indexOf("\n", i);
      const stop = end === -1 ? source.length : end;
      comments.push({ line, kind: "line", text: source.slice(i, stop) });
      advanceTo(stop);
    } else if (source.startsWith("/*", i)) {
      const startLine = line;
      const end = blockCommentEnd(source, i);
      comments.push({ line: startLine, kind: "block", text: source.slice(i, end) });
      advanceTo(end);
    } else if (!isIdentChar(prev) && /^(br|r|cr)[#"]/.test(source.slice(i, i + 3))) {
      const prefix = source[i] === "r" ? 1 : 2;
      const end = rawStringEnd(source, i + prefix);
      advanceTo(end === -1 ? i + 1 : end);
    } else if (ch === '"') {
      advanceTo(quotedEnd(source, i + 1, '"'));
    } else if (ch === "'") {
      const end = charLiteralEnd(source, i + 1);
      advanceTo(end === -1 ? i + 1 : end);
    } else {
      i += 1;
      if (ch === "\n") line += 1;
    }
  }
  return comments;
}

export function countableComments(source) {
  const counted = [];
  let previousSafetyLine = -2;
  for (const comment of lexComments(source)) {
    const body = comment.text.replace(/^\/\/+!?\s?|^\/\*+!?\s?/, "");
    const isLine = comment.kind === "line";
    const isSafety = /^SAFETY:/.test(body);
    const continuesSafety =
      isLine && !/^\/\/[/!]/.test(comment.text) && comment.line === previousSafetyLine + 1;
    if (isSafety || continuesSafety) {
      previousSafetyLine = comment.line;
      continue;
    }
    counted.push(comment);
  }
  return counted;
}

function trackedRustFiles(root) {
  return execFileSync("git", ["ls-files", "-z", "--", "*.rs"], { cwd: root, encoding: "utf8" })
    .split("\0")
    .filter(Boolean)
    .filter((file) => existsSync(resolve(root, file)));
}

export function measure(root) {
  const counts = new Map();
  for (const file of trackedRustFiles(root)) {
    const comments = countableComments(readFileSync(resolve(root, file), "utf8"));
    if (comments.length > 0) counts.set(file, comments);
  }
  return counts;
}

export function compare(baseline, counts) {
  const over = [];
  const under = [];
  const files = new Set([...Object.keys(baseline), ...counts.keys()]);
  for (const file of [...files].sort()) {
    const allowed = baseline[file]?.[RULE]?.count ?? 0;
    const actual = counts.get(file)?.length ?? 0;
    if (actual > allowed) over.push({ file, allowed, actual });
    else if (actual < allowed) under.push({ file, allowed, actual });
  }
  return { over, under };
}

export function prune(baseline, counts) {
  const next = {};
  for (const file of Object.keys(baseline).sort()) {
    const allowed = baseline[file]?.[RULE]?.count ?? 0;
    const actual = Math.min(allowed, counts.get(file)?.length ?? 0);
    if (actual > 0) next[file] = { [RULE]: { count: actual } };
  }
  return next;
}

export function suppressAll(counts) {
  const next = {};
  for (const file of [...counts.keys()].sort()) {
    next[file] = { [RULE]: { count: counts.get(file).length } };
  }
  return next;
}

function writeBaseline(path, baseline) {
  writeFileSync(path, JSON.stringify(baseline, null, 2) + "\n");
}

export function main(argv, root = process.cwd()) {
  const baselinePath = resolve(root, BASELINE_FILE);
  const counts = measure(root);
  if (argv.includes("--suppress-all")) {
    writeBaseline(baselinePath, suppressAll(counts));
    return 0;
  }
  const baseline = existsSync(baselinePath) ? JSON.parse(readFileSync(baselinePath, "utf8")) : {};
  const { over, under } = compare(baseline, counts);
  for (const { file, allowed, actual } of over) {
    console.error(`${file}: ${actual} comment(s), ${allowed} allowed (ADR-0016).`);
    for (const comment of counts.get(file)) {
      console.error(`  ${file}:${comment.line}  ${comment.text.split("\n")[0].trim()}`);
    }
  }
  if (argv.includes("--prune-suppressions")) {
    writeBaseline(baselinePath, prune(baseline, counts));
  } else if (under.length > 0) {
    for (const { file, allowed, actual } of under) {
      console.error(`${file}: ${actual} comment(s), baseline still allows ${allowed}.`);
    }
    console.error("Comments were removed: run `pnpm lint:prune-comments` to lower the baseline.");
  }
  const total = [...counts.values()].reduce((sum, list) => sum + list.length, 0);
  if (over.length > 0 || (under.length > 0 && !argv.includes("--prune-suppressions"))) {
    return 1;
  }
  console.info(`Rust comment ratchet: ${total} suppressed comment(s) remain.`);
  return 0;
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  process.exitCode = main(process.argv.slice(2));
}
