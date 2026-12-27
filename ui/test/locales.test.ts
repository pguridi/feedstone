import { expect, test } from "vitest";
import en from "../src/locales/en.json";
import es from "../src/locales/es.json";
import pt from "../src/locales/pt.json";
import { localeProblems } from "./locale-problems";

test("the three languages have the same keys and placeholders", () => {
  expect(localeProblems({ en, es, pt })).toEqual([]);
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
