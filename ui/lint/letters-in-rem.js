// Letters grow with the size that the user chose, so their size is in rem, or in em beside other letters.
// This rule reports a fixed size where it is written: in the classes of Tailwind and in a style.
//
// It does not see a size that takes a detour, such as a constant, or one that a library brings, such as that
// of a toast.

const FIXED_CLASS = /(?:\b(?:text|leading)-\[|\btext-[\w-]+\/\[|\[(?:font|font-size|line-height):)[^\]]*\d(?:px|pt)(?![a-z])/;
const FIXED_LENGTH = /\d(?:px|pt)\b/;
const OF_LETTERS = new Set(["font", "fontSize", "lineHeight"]);

/** The values that an expression can have, where they are written in it. A number stands for what a template puts in. */
function valuesOf(node) {
  if (node.type === "ConditionalExpression") return [...valuesOf(node.consequent), ...valuesOf(node.alternate)];
  if (node.type === "LogicalExpression") return [...valuesOf(node.left), ...valuesOf(node.right)];
  if (node.type === "TemplateLiteral") return [node.quasis.map((quasi) => quasi.value.raw).join("0")];
  return node.type === "Literal" ? [node.value] : [];
}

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
        if (!OF_LETTERS.has(name)) return;
        // React makes pixels of a number, but not for the height of a line.
        const isFixed = (one) => (typeof one === "number" ? name === "fontSize" : FIXED_LENGTH.test(one));
        const fixed = valuesOf(value).find(isFixed);
        if (fixed !== undefined) report(value, String(fixed));
      },
    };
  },
};
