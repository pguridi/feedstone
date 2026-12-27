type Texts = { [key: string]: string | Texts };

const PLURAL = /_(zero|one|two|few|many|other)$/;

function flatten(texts: Texts, prefix = ""): Map<string, string> {
  return new Map(
    Object.entries(texts).flatMap(([key, value]) =>
      typeof value === "string" ? [[prefix + key, value] as const] : [...flatten(value, `${prefix}${key}.`)],
    ),
  );
}

const placeholders = (text: string) => [...new Set(text.match(/\{\{.*?\}\}/g))].sort().join();

/** Differences between the language files. The first file decides what the placeholders are. */
export function localeProblems(files: Record<string, Texts>): string[] {
  const languages = Object.entries(files).map(([language, texts]) => ({
    language,
    texts: flatten(texts),
    forms: new Intl.PluralRules(language).resolvedOptions().pluralCategories,
  }));
  const [first] = languages;
  const keys = new Set(languages.flatMap(({ texts }) => [...texts.keys()].map((key) => key.replace(PLURAL, ""))));
  const isPlural = (key: string) => languages.some(({ texts }) => texts.has(`${key}_other`));
  const find = (texts: Map<string, string>, key: string) => texts.get(key) ?? texts.get(`${key}_other`);

  const problems: string[] = [];
  for (const { language, texts, forms } of languages) {
    for (const key of texts.keys()) {
      const form = key.match(PLURAL)?.[1] as Intl.LDMLPluralRule | undefined;
      if (form && isPlural(key.replace(PLURAL, "")) && !forms.includes(form)) {
        problems.push(`${language}: ${key} is not a plural form of ${language}`);
      }
    }
    for (const base of keys) {
      const reference = find(first!.texts, base);
      for (const key of isPlural(base) ? forms.map((form) => `${base}_${form}`) : [base]) {
        const text = texts.get(key);
        if (text === undefined) problems.push(`${language}: ${key} is missing`);
        else if (!text.trim()) problems.push(`${language}: ${key} is empty`);
        else if (reference !== undefined && placeholders(text) !== placeholders(reference)) {
          problems.push(`${language}: ${key} has other placeholders than ${first!.language}`);
        }
      }
    }
  }
  return problems;
}
