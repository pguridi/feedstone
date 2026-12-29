import { expect, test } from "vitest";
import { p, text, article } from "./testing";
import { validArticle } from "./valid";

test("only the name of a small copy is an icon", () => {
  const file = "0a".repeat(32);
  const comment = { feed: "Blog", host: null, language: null, blocks: [p(text("Words."))] };
  const iconsOf = (icon: unknown) => {
    const valid = validArticle(article({ icon: icon as string, comment: { ...comment, icon: icon as string } }));
    return [valid.icon, valid.comment!.icon];
  };
  expect(iconsOf(file)).toEqual([file, file]);
  for (const damaged of [null, undefined, 7, "", `${file}/..`, file.toUpperCase(), "https://evil.example/a.png"]) {
    expect(iconsOf(damaged)).toEqual([null, null]);
  }
});
