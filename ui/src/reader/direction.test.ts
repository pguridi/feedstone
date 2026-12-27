import { expect, test } from "vitest";
import type { Inline } from "@/api";
import { articleDirection, textDirection } from "./direction";
import { block, link, p, text } from "./testing";

test.each<[string, Inline[], "ltr" | "rtl", "ltr" | "rtl"]>([
  ["Arabic that starts with a Latin name", [text("iPhone 17 هو أحدث هاتف من الشركة.")], "rtl", "rtl"],
  ["an English quote in an Arabic article", [text("The best migration is the one nobody notices.")], "rtl", "ltr"],
  ["Arabic in an English article", [text("الفهرس نسخة مرتبة من جزء من الجدول")], "ltr", "rtl"],
  ["Arabic with a Latin name in an English article", [text("Rust لغة برمجة حديثة وسريعة")], "ltr", "rtl"],
  ["Hebrew", [text("SQLite הוא מסד נתונים קטן ומהיר")], "ltr", "rtl"],
  ["digits and punctuation in an Arabic article", [text("2026: 17 (!) ١٢٣، ؟")], "rtl", "rtl"],
  ["digits and punctuation in an English article", [text("2026: 17 (!) ١٢٣، ؟")], "ltr", "ltr"],
  ["nothing", [], "rtl", "rtl"],
  ["as many letters of each in an Arabic article", [text("abc نعم")], "rtl", "rtl"],
  ["as many letters of each in an English article", [text("abc نعم")], "ltr", "ltr"],
  ["code inside the text", [text("الأمر "), { Code: "EXPLAIN ANALYZE VERBOSE" }], "ltr", "rtl"],
  ["words inside links and emphasis", [{ Strong: [link("https://latin.example/", "قاعدة بيانات")] }, "LineBreak"], "ltr", "rtl"],
  ["the first 1,000 characters decide", [text("نعم ".repeat(250)), text("latin ".repeat(500))], "ltr", "rtl"],
])("%s", (_name, content, article, expected) => {
  expect(textDirection(content, article)).toBe(expected);
});

test("a list goes where most of its letters go, whatever its first item is", () => {
  const items = [[p(text("USB-C"))], [p(text("الشاشة أوضح")), block({ Quote: { blocks: [p(text("نعم"))] } })]];
  expect(textDirection([block({ List: { ordered: true, items } })], "ltr")).toBe("rtl");
});

test("the search ends also when there is no text", () => {
  const images = Array.from({ length: 5000 }, () => block({ Image: { src: "https://i.example/1", alt: "", caption: [] } }));
  expect(textDirection([...images, p(text("نعم"))], "ltr")).toBe("ltr");
});

test("code blocks and addresses of images do not count", () => {
  const blocks = [
    block({ Code: { language: "sql", text: "SELECT everything FROM everywhere" } }),
    block({ Image: { src: "https://images.example/a-long-latin-address.png", alt: "", caption: [text("صورة")] } }),
  ];
  expect(textDirection(blocks, "ltr")).toBe("rtl");
});

test.each([
  ["ar", "iPhone 17", "rtl"],
  ["he-IL", "x", "rtl"],
  ["az-Arab", "x", "rtl"],
  ["en", "تجربتي", "ltr"],
  // Not known: the title decides.
  [null, "تجربتي مع Rust", "rtl"],
  [null, "Rust: تجربتي بعد عام كامل", "rtl"],
  [null, "2026", "ltr"],
  ["und", "تجربتي", "rtl"],
  ["not a language!", "تجربتي", "rtl"],
])("an article in the language %s with the title %s goes %s", (language, title, expected) => {
  expect(articleDirection(language, title)).toBe(expected);
});
