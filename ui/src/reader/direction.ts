export type Direction = "ltr" | "rtl";

const rtlScripts = ["Arab", "Hebr", "Syrc", "Thaa", "Nkoo", "Adlm", "Rohg", "Mand", "Samr"];
const letter = /\p{L}/gu;
const rtlLetter = new RegExp(`(?=\\p{L})[${rtlScripts.map((script) => `\\p{Script=${script}}`).join("")}]`, "gu");

/** Enough to tell, and little work for a huge block. */
const EXAMINED = 1000;

/**
 * The direction of most letters in some text or blocks, or else that of the article. `dir="auto"`
 * would ask only the first letter, which is often a foreign name: "iPhone 17" in Arabic.
 */
export function textDirection(content: unknown, article: Direction): Direction {
  let left = EXAMINED;
  let balance = 0;
  for (const text of texts(content)) {
    const examined = text.slice(0, left);
    const rtl = examined.match(rtlLetter)?.length ?? 0;
    balance += 2 * rtl - (examined.match(letter)?.length ?? 0);
    left -= examined.length;
    if (left <= 0) break;
  }
  if (balance === 0) return article;
  return balance > 0 ? "rtl" : "ltr";
}

/** The written text inside blocks and inline parts, without code. */
function* texts(value: unknown): Generator<string> {
  if (typeof value !== "object" || value === null) return;
  for (const [key, inner] of Object.entries(value)) {
    if (key === "Text") yield inner as string;
    else if (key !== "Code") yield* texts(inner);
  }
}

/** Undefined for a language that is not known. */
function languageDirection(language: string): Direction | undefined {
  try {
    const locale = new Intl.Locale(language);
    const { script } = locale.maximize();
    if (locale.language === "und" || !script) return undefined;
    return rtlScripts.includes(script) ? "rtl" : "ltr";
  } catch {
    return undefined;
  }
}

/** The direction of an article as a whole, from its language or else its title. */
export function articleDirection(language: string | null, title: string): Direction {
  return (language !== null && languageDirection(language)) || textDirection({ Text: title }, "ltr");
}
