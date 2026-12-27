// @vitest-environment node
import { ESLint } from "eslint";
import { expect, test } from "vitest";

// The rule skips constants in capitals, so the component needs an ordinary name.
const eslint = new ESLint();

async function rules(jsx: string) {
  const code = `declare const t: (key: string) => string;
declare const open: boolean;
export const Sample = () => ${jsx};
export const used = [t, open];
`;
  const [result] = await eslint.lintText(code, { filePath: "src/x.tsx" });
  return result!.messages.map((message) => message.ruleId ?? message.message);
}

test.each([
  ["text", "<p>Hello there</p>"],
  ["one capital word", "<p>OK</p>"],
  ["text in braces", '<p>{"Hello"}</p>'],
  ["text in a condition", '<p>{open ? "Open" : t("closed")}</p>'],
  ["a template", "<p>{`Hello`}</p>"],
  ["a label for screen readers", '<button aria-label="Close" />'],
  ["a placeholder", '<input placeholder="Search" />'],
  ["an image description", '<img alt="A cat" />'],
  ["a title", '<p title="More" />'],
])("literal %s fails the lint", async (_name, jsx) => {
  expect(await rules(jsx)).toContain("i18next/no-literal-string");
});

test("translated text, classes and symbols pass", async () => {
  const jsx = `<p className="flex gap-2" role="note" data-x="y" aria-label={t("a.b")}>
    {t("a.c")} · 12
  </p>`;
  expect(await rules(jsx)).toEqual([]);
});
