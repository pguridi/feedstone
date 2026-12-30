import { expect, test } from "vitest";
import { aiErrorCodes } from "../src/api/errors";
import { languages } from "../src/i18n";
import { localeProblems } from "./locale-problems";

test("all languages have the same keys and placeholders", () => {
  expect(localeProblems(languages)).toEqual([]);
});

test.each(Object.entries(languages))("each code of the AI has a text in %s, and each text a code", (_id, texts) => {
  expect(Object.keys(texts.ai.errors).sort()).toEqual([...aiErrorCodes].sort());
});

test("a missing key is reported in the language that lacks it", () => {
  const files = { en: { a: { b: "x", c: "y" } }, es: { a: { b: "x" } }, pt: { a: { c: "y" } } };
  expect(localeProblems(files)).toEqual(["es: a.c is missing", "pt: a.b is missing"]);
});

test("a key that English lacks is reported", () => {
  expect(localeProblems({ en: { a: "x" }, es: { a: "x", b: "y" } })).toEqual(["en: b is missing"]);
});

test("an empty text is reported", () => {
  expect(localeProblems({ en: { a: "x" }, es: { a: " " } })).toEqual(["es: a is empty"]);
});

test("different placeholders are reported", () => {
  const files = { en: { a: "{{count}} of {{total}}" }, es: { a: "{{count}} de {{totla}}" } };
  expect(localeProblems(files)).toEqual(["es: a has other placeholders than en"]);
});

test("each language needs its own plural forms", () => {
  const files = {
    en: { n_one: "{{count}} item", n_other: "{{count}} items" },
    es: { n_one: "{{count}} cosa", n_other: "{{count}} cosas" },
  };
  expect(localeProblems(files)).toEqual(["es: n_many is missing"]);
});

test("a wrong placeholder is reported in a form that English does not have", () => {
  const files = {
    en: { n_one: "{{count}} item", n_other: "{{count}} items" },
    es: { n_one: "{{count}} cosa", n_many: "{{cuont}} de cosas", n_other: "{{count}} cosas" },
  };
  expect(localeProblems(files)).toEqual(["es: n_many has other placeholders than en"]);
});

test("a plural form that the language does not use is reported", () => {
  const files = {
    en: { n_one: "{{count}} item", n_few: "{{count}} items", n_other: "{{count}} items" },
  };
  expect(localeProblems(files)).toEqual(["en: n_few is not a plural form of en"]);
});
