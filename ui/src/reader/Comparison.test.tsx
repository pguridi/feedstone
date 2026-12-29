import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test } from "vitest";
import type { ArticleView, Comparison, Line } from "@/api";
import i18n from "@/i18n";
import { line, lines, showReader, updated, updatedVersions } from "./testing";

afterEach(() => i18n.changeLanguage("en"));

const click = (name: string | RegExp) => userEvent.click(screen.getByRole("button", { name }));
const same = (count: number, name = "same") => Array.from({ length: count }, (_, i) => line("paragraph", [`=${name} ${i}`]));
const changed = (text: string) => line("paragraph", ["=It says", `- old ${text}`, `+ new ${text}`]);
const change = (name: string) => screen.getByRole("group", { name });

/** Shows a comparison, and gives the article element with it. */
async function compare(comparison: Comparison, shown: Partial<ArticleView> = {}) {
  showReader({ history: updated, ...shown }, { articleVersions: async () => updatedVersions, compareVersions: async () => comparison });
  await userEvent.click(await screen.findByRole("button", { name: i18n.t("versions.see") }));
  await screen.findByText(/^(What changed from|Qué cambió del|O que mudou de) /);
  return screen.getByRole("article");
}
const compareLines = (...all: Line[]) => compare(lines(...all));

test("removed and added words are named for those who do not see them", async () => {
  await compareLines(line("title", ["=The title"]), line("paragraph", ["=It costs", "- 5", "+ 7", "= coins"]));
  const group = change("Change 1 of 1");
  expect(group.querySelector("del")).toHaveTextContent(/^Removed: 5 end\.$/);
  expect(group.querySelector("ins")).toHaveTextContent(/^Added: 7 end\.$/);
  // Both have words before and after them, and the spaces are outside.
  expect(group).toHaveTextContent("It costs Removed: 5 end. Added: 7 end. coins");
  expect(group.querySelector("del")!.nextSibling!.textContent).toBe(" ");
});

test("only words without a space between them get a gap", async () => {
  const shown = await compareLines(line("paragraph", ["-Old", "+New", "= words", "- end", "+ stop"]));
  const [first, last] = shown.querySelectorAll("ins");
  expect(first).toHaveAttribute("data-gap");
  expect(last).not.toHaveAttribute("data-gap");
});

test("at the side stands what happened to the line", async () => {
  const shown = await compareLines(
    line("paragraph", ["-gone"]), line("paragraph", ["+come"]), line("paragraph", ["=a", "- b"]), line("paragraph", ["=c"], "script"),
  );
  const signs = [...shown.querySelectorAll("[data-sign]")];
  expect(signs.map((sign) => sign.getAttribute("data-sign"))).toEqual(["−", "+", "±", "±"]);
  for (const sign of signs) expect(sign).toHaveAttribute("aria-hidden", "true");
});

test("each kind of line keeps its look", async () => {
  const shown = await compareLines(
    line("title", ["=The", "+ new", "= title"]), line({ heading: 2 }, ["+Costs"]), line("quote", ["+Quoted"]), line("item", ["+Listed"]),
    line("code", ["=let a = 1;"]), line("code", ["-    b();"]), line("code", ["+    c();"]), line("cell", ["+Cell"]), line("caption", ["+Caption"]),
  );
  expect(within(shown).getByRole("heading", { level: 1 })).toHaveTextContent("The Added: new end. title");
  expect(within(shown).getByRole("heading", { level: 2 })).toHaveTextContent("Costs");
  expect(shown.querySelector("blockquote")).toHaveTextContent("Quoted");
  // Rows of code that changed together are one change, with their indent.
  const code = [...shown.querySelectorAll("pre")];
  expect(code).toHaveLength(2);
  expect(code[1]!.querySelector("del")!.previousSibling!.textContent).toBe("    ");
  expect(code[1]!.closest("[role=group][data-change]")!.querySelector("[data-sign]")).toHaveAttribute("data-sign", "±");
  expect(change("Change 7 of 7")).toHaveTextContent("Caption");
});

test("a new title and the old one both stand at the top, before the facts of the article", async () => {
  const shown = await compareLines(line("title", ["-Old name"]), line("paragraph", ["-gone"]), line("title", ["+New name"]), line("paragraph", ["+come"]));
  const header = shown.querySelector("header")!;
  expect(within(header).getAllByRole("heading", { level: 1 }).map((one) => one.textContent)).toEqual(["Removed: Old name end. ", "Added: New name end. "]);
  expect(change("Change 2 of 4")).toHaveTextContent("New name");
  expect(change("Change 3 of 4")).toHaveTextContent("gone");
});

test("next and previous move the focus and stop at the ends", async () => {
  await compareLines(changed("one"), changed("two"), changed("three"));
  expect(screen.getByText("1 of 3")).toBeVisible();
  expect(screen.getByRole("button", { name: "Previous change" })).toBeDisabled();
  await click("Next change");
  expect(change("Change 2 of 3")).toHaveFocus();
  expect(screen.getByText("2 of 3")).toBeVisible();
  await click("Next change");
  expect(change("Change 3 of 3")).toHaveFocus();
  expect(change("Change 3 of 3")).toHaveAttribute("aria-current", "true");
  expect(change("Change 2 of 3")).not.toHaveAttribute("aria-current");
  expect(screen.getByRole("button", { name: "Next change" })).toBeDisabled();
  await click("Previous change");
  expect(change("Change 2 of 3")).toHaveFocus();
});

test("three or more paragraphs without changes fold and unfold, except for one beside each change", async () => {
  await compareLines(...same(4, "before"), changed("one"), ...same(4, "short"), changed("two"), ...same(5, "between"), changed("three"));
  const folds = () => screen.getAllByRole("button", { name: "3 paragraphs without changes" });
  expect(folds()).toHaveLength(2);
  expect(screen.queryByText("before 2")).toBeNull();
  expect(screen.getByText("before 3")).toBeVisible();
  for (let i = 0; i < 4; i++) expect(screen.getByText(`short ${i}`)).toBeVisible();
  expect(screen.getByText("between 0")).toBeVisible();
  expect(screen.queryByText("between 1")).toBeNull();
  expect(screen.getByText("between 4")).toBeVisible();
  const [, fold] = folds();
  expect(fold).toHaveAttribute("aria-expanded", "false");
  await userEvent.click(fold!);
  expect(fold).toHaveAttribute("aria-expanded", "true");
  expect(fold).toHaveFocus();
  expect(screen.getByText("between 2")).toBeVisible();
  await userEvent.click(fold!);
  expect(screen.queryByText("between 2")).toBeNull();
});

test("a text with tags is shown as text", async () => {
  const tags = '<img src=x onerror="alert(1)"><b>bold</b>';
  const shown = await compareLines(line("title", [`+${tags}`]), line("paragraph", [`=${tags}`, `- ${tags}`]), line("code", [`+${tags}`]));
  expect(shown.querySelector("img, b")).toBeNull();
  expect(shown.textContent!.split(tags)).toHaveLength(5);
});

test("too little in common is said, without steps", async () => {
  const shown = await compare({ type: "too_different" });
  expect(shown).toHaveTextContent("These two versions are too different or too long to compare them word by word. You can read each of them.");
  expect(screen.queryByRole("button", { name: "Next change" })).toBeNull();
  expect(screen.queryByText("Removed")).toBeNull();
});

test("the same words are said, instead of an empty comparison", async () => {
  const shown = await compareLines(line("title", ["=The title"]), ...same(9));
  expect(shown).toHaveTextContent("The words are the same.");
  expect(screen.queryByRole("button", { name: /without changes/ })).toBeNull();
  expect(screen.queryByRole("button", { name: "Next change" })).toBeNull();
});

test("what else changed in a line is said, also when no word did", async () => {
  const shown = await compareLines(line("paragraph", ["=The link"], "link_site"), line("paragraph", ["=The 1st"], "script"), line("code", ["=    run();"], "indent"));
  expect(shown).toHaveTextContent("The words are the same.");
  expect(change("Change 1 of 3")).toHaveTextContent("The linkA link here now leads to another site or mail address.");
  expect(change("Change 2 of 3")).toHaveTextContent("Raised or lowered characters changed here.");
  expect(change("Change 3 of 3")).toHaveTextContent("Only the indent changed here.");
});

test("another site of a link is said beside changed words, and an unknown change is not", async () => {
  const shown = await compareLines(line("paragraph", ["=The", "+ link"], "link_site"), line("paragraph", ["=x"], "blink" as never));
  expect(change("Change 1 of 2")).toHaveTextContent("A link here now leads to another site or mail address.");
  expect(change("Change 2 of 2").textContent).toBe("x");
  expect(shown).not.toHaveTextContent("The words are the same.");
});

test("the hidden words are in the language of the app, and each line has its own direction", async () => {
  await i18n.changeLanguage("es");
  const shown = await compare(lines(line("paragraph", ["-السعر خمسة دنانير"]), line("paragraph", ["+English"])), { language: "ar" });
  expect(shown).toHaveAttribute("lang", "ar");
  expect(shown.querySelector("del")!.closest("p")).toHaveAttribute("dir", "rtl");
  expect(shown.querySelector("ins")!.closest("p")).toHaveAttribute("dir", "ltr");
  const word = within(shown).getByText("Quitado:");
  expect(word.closest("[lang]")).toHaveAttribute("lang", "es");
  expect(change("Cambio 2 de 2")).toHaveTextContent("Agregado: English fin.");
});

test("a comparison has no sound, no failed page and no line about versions", async () => {
  const shown = await compare(lines(changed("one")), { pageError: "refused", missing: "article", isExcerpt: true, authors: ["Ines Holt"] });
  expect(shown).toHaveTextContent("Ines Holt");
  expect(shown).not.toHaveTextContent(/full article|excerpt|Text updated|versions/);
});

test("one bad value of the article costs no more than itself", async () => {
  const shown = await compare(lines(changed("one")), { published: "not a date", authors: ["Ines Holt"] });
  expect(shown).toHaveTextContent("Ines Holt");
  expect(change("Change 1 of 1")).toBeVisible();
});

test("headings have the levels that they have in the article, whatever the page did", async () => {
  const shown = await compareLines(line({ heading: 4 }, ["+Part"]), line({ heading: 6 }, ["+Below"]), line({ heading: 1 }, ["+Top"]));
  const level = (name: string) => within(shown).getByRole("heading", { name: new RegExp(name) }).tagName;
  expect(["Part", "Below", "Top"].map(level)).toEqual(["H2", "H3", "H2"]);
});
