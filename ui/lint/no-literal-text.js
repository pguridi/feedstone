// Every visible text comes from src/locales. This rule reports text written in the code where it
// reaches the screen or a screen reader: in JSX, in the props of any component, in a toast, and in
// the title of the page.
//
// It does not see text that takes a detour: a constant, the result of a named function, or a value
// from another file. Those still need a reviewer.
//
// eslint-plugin-i18next is not enough: it skips components named in capitals and the text of submit
// buttons, and in .ts files it reports either every string or none.

/** Props and object keys that hold codes, not text. All others are checked. */
const TECHNICAL = new Set([
  "accept", "align", "alignOffset", "as", "autoCapitalize", "autoComplete", "autoCorrect",
  "background", "charSet", "code", "color", "d",
  "decoding", "dir", "direction", "fetchPriority", "fill", "font", "form", "height", "href",
  "hrefLang", "htmlFor", "id", "inputMode", "is", "key", "kind", "lang", "language", "layout",
  "loading", "method", "mode", "name", "orientation", "overflow", "path", "pattern", "position",
  "preserveAspectRatio", "referrerPolicy", "rel", "role", "scope", "side", "size", "slot",
  "sizes", "src", "srcSet", "stroke", "strokeLinecap", "strokeLinejoin", "style", "target",
  "theme", "to", "transform", "type", "value", "variant", "viewBox", "width", "xmlns",
]);
const TECHNICAL_PATTERN = /^(on[A-Z].*|data-.*|--.*|.*[cC]lassNames?|.+(Id|Key))$/;
const SPOKEN_ARIA = /^aria-(label|description|placeholder|roledescription|valuetext|braille.*)$/;

const isTechnical = (name) =>
  name.startsWith("aria-")
    ? !SPOKEN_ARIA.test(name)
    : TECHNICAL.has(name) || TECHNICAL_PATTERN.test(name);

/** Functions whose arguments are keys, classes or something to look for. */
const NOT_SHOWN = new Set([
  "t", "cn", "cva", "endsWith", "getAttribute", "has", "includes", "indexOf", "startsWith",
]);

/** The names in `a.b.c`, or those at the end for `list[0].b.c`. */
function path(node) {
  if (node.type === "Identifier") return [node.name];
  if (node.type !== "MemberExpression" || node.computed) return [];
  return [...path(node.object), node.property.name];
}

const isPageTitle = (node) => path(node).slice(-2).join(".") === "document.title";

function attributeIsTechnical({ name, parent }) {
  const attribute = name.type === "JSXNamespacedName" ? name.name.name : name.name;
  if (attribute !== "value" || parent.name.name !== "input") return isTechnical(attribute);
  // The value of a button is its text.
  return !parent.attributes.some(
    (other) =>
      other.name?.name === "type" && ["submit", "button", "reset"].includes(other.value?.value),
  );
}

/** Follows a value outwards until it is shown or used for something else. */
function isShown(node) {
  for (let child = node, parent = node.parent; parent; child = parent, parent = child.parent) {
    switch (parent.type) {
      case "JSXElement":
      case "JSXFragment":
      case "JSXSpreadAttribute":
        return true;
      case "JSXAttribute":
        return !attributeIsTechnical(parent);
      case "Property":
        if (child === parent.key) return false;
        if (!parent.computed && isTechnical(String(parent.key.name ?? parent.key.value))) return false;
        break;
      case "AssignmentExpression":
        return child === parent.right && isPageTitle(parent.left);
      case "ConditionalExpression":
        if (child === parent.test) return false;
        break;
      case "BinaryExpression":
        if (parent.operator !== "+") return false;
        break;
      case "MemberExpression":
        if (child === parent.property) return false;
        break;
      case "CallExpression": {
        if (child === parent.callee) break;
        const called = path(parent.callee);
        if (called[0] === "toast") return true;
        if (NOT_SHOWN.has(called.at(-1))) return false;
        break;
      }
      case "ReturnStatement":
        // Continue from the function it returns from.
        while (parent.parent && !/Function/.test(parent.type)) parent = parent.parent;
        break;
      case "ArrowFunctionExpression":
        if (child !== parent.body) return false;
        break;
      case "ArrayExpression":
        // A list of codes, such as ["auto", "three_panes"].
        if (child.type === "Literal" && /^[a-z][a-z0-9_-]*$/.test(child.value)) return false;
        break;
      case "ChainExpression":
      case "FunctionExpression":
      case "JSXExpressionContainer":
      case "LogicalExpression":
      case "ObjectExpression":
      case "SpreadElement":
      case "TSAsExpression":
      case "TSNonNullExpression":
      case "TSSatisfiesExpression":
      case "TemplateLiteral":
        break;
      default:
        return false;
    }
  }
  return false;
}

/** @type {import("eslint").Rule.RuleModule} */
export default {
  meta: {
    type: "problem",
    schema: [],
    messages: { literal: "Put this text in src/locales and use t(): {{text}}" },
  },
  create(context) {
    const check = (node, text) => {
      if (/\p{L}/u.test(text) && isShown(node)) {
        context.report({ node, messageId: "literal", data: { text: text.trim() } });
      }
    };
    return {
      JSXText: (node) => check(node, node.value),
      Literal: (node) => check(node, typeof node.value === "string" ? node.value : ""),
      TemplateLiteral: (node) =>
        check(node, node.quasis.map((quasi) => quasi.value.cooked).join(" ")),
    };
  },
};
