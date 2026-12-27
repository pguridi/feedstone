import { afterEach, expect, test } from "vitest";
import i18n, { resolveLanguage } from "./i18n";

afterEach(() => i18n.changeLanguage("en"));

test.each([
  [["pt-PT", "en"], "pt"],
  [["fr-FR", "es-AR", "en"], "es"],
  [["EN-gb"], "en"],
  [["fr", "ja"], "en"],
  [["est"], "en"],
  [[], "en"],
])("the system languages %j give %s", (system, expected) => {
  expect(resolveLanguage("auto", system)).toBe(expected);
});

test("a language chosen in settings wins over the system", () => {
  expect(resolveLanguage("pt", ["es"])).toBe("pt");
});

test("texts and the page language follow the chosen language", async () => {
  await i18n.changeLanguage("es");
  expect(i18n.t("home.title")).toBe("Inicio");
  expect(document.documentElement.lang).toBe("es");
});
