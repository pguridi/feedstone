// @vitest-environment node
import { ESLint } from "eslint";
import { readFileSync } from "node:fs";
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

const LETTERS = "feedstone/letters-in-rem";

test.each([
  ["a class", '<p className="flex text-[13px]" />'],
  ["a class with a condition", '<p className="max-[1000px]:text-[13.5px]" />'],
  ["a class that says it is a length", '<p className="text-[length:13px]" />'],
  ["a sum", '<p className="text-[calc(1rem+2px)]" />'],
  ["a class in a template", "<p className={`text-[13px] ${names[0]}`} />"],
  ["a class in a list", '<Box sizes={{ 16: "size-4 text-[10px]" }} />'],
  ["points", '<p className="text-[10pt]" />'],
  ["a property in a class", '<p className="[font-size:13px]" />'],
  ["the height of a line", '<p className="leading-[18px]" />'],
  ["a style", '<p style={{ fontSize: "13px" }} />'],
  ["a number in a style", "<p style={{ fontSize: 13 }} />"],
  ["the height of a line beside a size", '<p className="text-sm/[18px]" />'],
  ["all of a font in a class", '<p className="[font:13px_sans-serif]" />'],
  ["all of a font in a style", '<p style={{ font: "13px serif" }} />'],
  ["one of two sizes", '<p style={{ fontSize: open ? 13 : "1rem" }} />'],
  ["a size instead of none", "<p style={{ fontSize: open && 13 }} />"],
  ["a template", "<p style={{ fontSize: `${names.length}px` }} />"],
])("letters with a fixed size fail the lint: %s", async (_name, jsx) => {
  expect(await lintJsx(jsx)).toEqual([LETTERS]);
});

test("letters that grow, and other sizes, pass", async () => {
  expect(await lintJsx('<p className="text-[0.8125rem] text-[1.2em] text-sm leading-[1.5] w-[340px] max-[1000px]:text-xs" />')).toEqual([]);
  expect(await lintJsx('<p style={{ fontSize: "1em", width: 13, lineHeight: 1.5 }} />')).toEqual([]);
  expect(await lintJsx('<p className="text-sm/[1.5]" style={{ fontSize: `${names.length}rem`, font: "1rem serif" }} />')).toEqual([]);
});

test("an article has a size of its own, but not the controls of the reader", async () => {
  const look = 'export const look = "text-[13px]";\n';
  expect(await lint(look, "src/reader/Article.tsx")).toEqual([]);
  for (const file of ["Versions", "ReadingSettings", "Reader"]) expect(await lint(look, `src/reader/${file}.tsx`)).toEqual([LETTERS]);
});

test("no style sheet gives letters a fixed size", () => {
  expect(readFileSync("src/index.css", "utf8")).not.toMatch(/(font-size|line-height|--text-[\w-]+):[^;]*\d(px|pt)/);
});
