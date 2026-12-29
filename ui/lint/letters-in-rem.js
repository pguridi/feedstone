// Letters grow with the size that the user chose, so their size is in rem, or in em beside other letters.
// This rule reports a fixed size where it is written: in the classes of Tailwind and in a style.
//
// It does not see a size that a library brings, such as that of a toast.

const FIXED_CLASS = /(?:\b(?:text|leading)-\[|\[(?:font-size|line-height):)[^\]]*\d(?:px|pt)\b/;
const FIXED_LENGTH = /\d(?:px|pt)\b/;
const OF_LETTERS = new Set(["fontSize", "lineHeight"]);

/** @type {import("eslint").Rule.RuleModule} */
export default {
  meta: {
    type: "problem",
    schema: [],
    messages: { fixed: "Give letters a size in rem, so that they grow with those that the user chose: {{text}}" },
  },
  create(context) {
    const report = (node, text) => context.report({ node, messageId: "fixed", data: { text } });
    const checkClass = (node, text) => {
      const [found] = FIXED_CLASS.exec(text) ?? [];
      if (found) report(node, found);
    };
    return {
      Literal: (node) => checkClass(node, String(node.value)),
      TemplateElement: (node) => checkClass(node, node.value.raw),
      Property({ key, value }) {
        const name = key.name ?? key.value;
        // React makes pixels of a number, but not for the height of a line.
        const isPixels = name === "fontSize" && typeof value.value === "number";
        if (isPixels || (OF_LETTERS.has(name) && FIXED_LENGTH.test(value.value))) report(value, String(value.value));
      },
    };
  },
};
