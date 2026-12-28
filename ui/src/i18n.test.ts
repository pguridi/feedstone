import { afterEach, expect, test } from "vitest";
import i18n, { resolveLanguage } from "./i18n";
import es from "./locales/es.json";
import pt from "./locales/pt.json";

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

test("no text says to close the app, which only hides its window", () => {
  expect(JSON.stringify(es)).not.toMatch(/cierra feedstone/i);
  expect(JSON.stringify(pt)).not.toMatch(/feche o feedstone/i);
});

test("a typeface is not called by the word for a feed", () => {
  for (const { reader } of [es, pt]) expect(reader.settings.font).toBe("Tipo de letra");
});

test("Spanish uses the word for a key press that all of Latin America uses", () => {
  expect(JSON.stringify(es)).not.toMatch(/puls[ae]/i);
  expect(es.layouts.nothing_open).toMatch(/^Presiona /);
});
