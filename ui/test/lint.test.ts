// @vitest-environment node
import { ESLint } from "eslint";
import { expect, test } from "vitest";

const eslint = new ESLint();
const RULE = "feedstone/no-literal-text";

async function lint(code: string, filePath = "src/x.tsx") {
  const [result] = await eslint.lintText(code, { filePath });
  return result!.messages.map((message) => message.ruleId ?? message.message);
}

const start = `import { toast } from "sonner";
import { Trans } from "react-i18next";
declare const t: (key: string) => string;
declare const open: boolean;
declare const names: string[];
declare const Box: (props: Record<string, unknown>) => null;
export const used = [t, open, names, Box, Trans, toast];
`;
const lintJsx = (jsx: string) => lint(`${start}export const Sample = () => ${jsx};\n`);

test.each([
  ["text", "<p>Hello there</p>"],
  ["one capital word", "<p>OK</p>"],
  ["text in braces", '<p>{"Hello"}</p>'],
  ["text in a condition", '<p>{open ? "Open" : t("closed")}</p>'],
  ["a fallback", '<p>{names[0] ?? "Nobody"}</p>'],
  ["joined text", '<p>{"By " + names[0]}</p>'],
  ["a template", "<p>{`Hello ${names[0]}`}</p>"],
  ["text in a list", '<p>{names.map(() => "Someone")}</p>'],
  ["text returned in a list", '<p>{names.map(() => { return "Someone"; })}</p>'],
  ["text passed to a function", '<p>{String("Hello")}</p>'],
  ["text inside Trans", "<Trans>Hello there</Trans>"],
  ["a label for screen readers", '<button aria-label="Close" />'],
  ["a placeholder", '<input placeholder="Search" />'],
  ["an image description", '<img alt="A cat" />'],
  ["a title", '<p title="More" />'],
  ["a text of our own component", '<Box emptyText="Nothing here" />'],
  ["a label of our own component", '<Box containerAriaLabel="Notifications" />'],
  ["a label inside a list of options", '<Box items={[{ id: "a", label: "Open it" }]} />'],
  ["text in a list of options", '<Box options={["Open it"]} />'],
  ["a spread text", '<Box {...{ label: "Open it" }} />'],
  ["the text of a submit button", '<input type="submit" value="Send now" />'],
  ["a toast in a handler", '<button onClick={() => toast("Saved for later")} />'],
])("literal %s fails the lint", async (_name, jsx) => {
  expect(await lintJsx(jsx)).toContain(RULE);
});

test.each([
  ["a toast", 'toast("Saved for later");'],
  ["a toast of one kind", 'toast.error("Could not save");'],
  ["a condition in a toast", 'toast(open ? "Saved" : t("a"));'],
  ["the description of a toast", 'toast(t("a"), { description: "It is gone" });'],
  ["the button of a toast", 'toast(t("a"), { action: { label: "Undo", onClick() {} } });'],
  ["the title of the page", 'document.title = "Home";'],
  ["the title of the page, from the window", "window.document.title = `Home`;"],
])("literal %s fails the lint, also in a .ts file", async (_name, code) => {
  expect(await lint(start + code, "src/x.ts")).toContain(RULE);
  expect(await lint(start + code)).toContain(RULE);
});

test("text in a component named in capitals fails the lint", async () => {
  expect(await lint("export const UI = () => <p>Hello</p>;\n")).toContain(RULE);
});

test.each([
  ["translated text and symbols", '<p>{t("a.c")} · 12</p>'],
  ["classes, roles and data", '<p className="flex gap-2" role="note" data-x="y" dir="auto" />'],
  ["references between elements", '<p aria-labelledby="a" aria-live="polite" aria-current="page" />'],
  ["variants of components", '<Box variant="ghost" size="icon" side="left" contentClassName="p-2" />'],
  ["values that are not shown", '<Box value="serif" options={[{ value: "serif", label: t("a") }]} />'],
  ["identifiers and translation keys", '<Trans i18nKey="reader.updated"><Box articleId="a1" /></Trans>'],
  ["a list of codes", '<Box options={["auto", "three_panes"]} />'],
  ["technical props of fields, drawings and errors", '<Box autoCapitalize="none" autoCorrect="off" overflow="visible" code="storage" />'],
  ["comparisons and lookups", '<p>{names[0] === "x" && names.includes("y") ? t("a") : null}</p>'],
  ["styles", '<p style={{ color: "red", ["--gap" as string]: "1rem" }} />'],
  ["technical options of a toast", '<Box onClick={() => toast(t("a"), { id: "saved", position: "top-center" })} />'],
])("%s pass", async (_name, jsx) => {
  expect(await lintJsx(jsx)).toEqual([]);
});
