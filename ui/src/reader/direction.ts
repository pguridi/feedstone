export type Direction = "ltr" | "rtl";

const rtlScripts = ["Arab", "Hebr", "Syrc", "Thaa", "Nkoo", "Adlm", "Rohg", "Mand", "Samr"];
const letter = /\p{L}/gu;
const rtlLetter = new RegExp(`(?=\\p{L})[${rtlScripts.map((script) => `\\p{Script=${script}}`).join("")}]`, "gu");

/** Letters and other characters: enough to tell, and little work for a huge block. */
const EXAMINED = 1000;
/** Parts of the content: a list of images has no text, and lists inside lists would each search it. */
const VISITED = 5000;

/**
 * The direction of most letters in some text or blocks, without code, or else that of the article.
 * `dir="auto"` would ask only the first letter, which is often a foreign name: "iPhone 17" in Arabic.
 */
export function textDirection(content: object, article: Direction): Direction {
  let characters = EXAMINED;
  let parts = VISITED;
  let balance = 0;
  const visit = (value: object) => {
    for (const [key, inner] of Object.entries(value) as [string, unknown][]) {
      if (characters <= 0 || parts-- <= 0) return;
      if (key === "Text") {
        const text = (inner as string).slice(0, characters);
        characters -= text.length;
        balance += 2 * (text.match(rtlLetter)?.length ?? 0) - (text.match(letter)?.length ?? 0);
      } else if (key !== "Code" && typeof inner === "object" && inner !== null) visit(inner);
    }
  };
  visit(content);
  if (balance === 0) return article;
  return balance > 0 ? "rtl" : "ltr";
}

/** Undefined for a language that is not known. */
function languageDirection(language: string): Direction | undefined {
  try {
    const { script } = new Intl.Locale(language).maximize();
    // Checked in the text itself: not every version of Intl names the language "und".
    if (/^und(-|$)/i.test(language) || !script) return undefined;
    return rtlScripts.includes(script) ? "rtl" : "ltr";
  } catch {
    return undefined;
  }
}

/** The direction of an article as a whole, from its language or else its title. */
export function articleDirection(language: string | null, title: string): Direction {
  return (language !== null && languageDirection(language)) || textDirection({ Text: title }, "ltr");
}
