const DIRECTIVE =
  /^\s*(eslint-disable|eslint-enable|eslint-disable-next-line|eslint-disable-line|global\s|globals\s|exported\s|@ts-expect-error|@ts-nocheck|@ts-check|prettier-ignore|@vitest-environment|svelte-ignore|<reference\s)/;

const TYPE_ANNOTATION = /^\*\s*@(type|satisfies)\s*\{[^}]*\}\s*$/;

export function isDirective(value) {
  const text = value.replace(/^\/+/, "");
  return DIRECTIVE.test(text) || TYPE_ANNOTATION.test(value.trim());
}

const STYLE_COMMENT = /\/\*[\s\S]*?\*\//g;

export default {
  meta: {
    type: "suggestion",
    docs: {
      description: "Disallow code comments. Record non-obvious decisions in docs/adr (ADR-0016).",
    },
    schema: [],
    messages: {
      comment:
        "Comments are banned (ADR-0016). Make the code say it, record the decision in an ADR, or file an issue for the shortcut.",
    },
  },
  create(context) {
    const sourceCode = context.sourceCode;
    const report = (loc) => context.report({ loc, messageId: "comment" });
    return {
      Program() {
        for (const comment of sourceCode.getAllComments()) {
          if (comment.type === "Shebang" || isDirective(comment.value)) continue;
          report(comment.loc);
        }
      },
      SvelteHTMLComment(node) {
        if (!isDirective(node.value)) report(node.loc);
      },
      SvelteStyleElement(node) {
        const text = sourceCode.getText(node);
        for (const match of text.matchAll(STYLE_COMMENT)) {
          const start = sourceCode.getLocFromIndex(node.range[0] + match.index);
          const end = sourceCode.getLocFromIndex(node.range[0] + match.index + match[0].length);
          report({ start, end });
        }
      },
    };
  },
};
