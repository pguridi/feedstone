import i18next from "eslint-plugin-i18next";
import reactHooks from "eslint-plugin-react-hooks";
import { defineConfig, globalIgnores } from "eslint/config";
import tseslint from "typescript-eslint";

/** Attributes that people see or hear. */
const visible = [
  "alt", "aria-description", "aria-label", "aria-placeholder", "aria-roledescription",
  "aria-valuetext", "description", "heading", "label", "placeholder", "title",
];

export default defineConfig(
  globalIgnores(["dist"]),
  tseslint.configs.recommended,
  {
    files: ["src/**/*.tsx"],
    ignores: ["**/*.test.tsx"],
    extends: [reactHooks.configs.flat.recommended],
    plugins: { i18next },
    rules: {
      // Every visible text comes from src/locales.
      "i18next/no-literal-string": [
        "error",
        {
          mode: "jsx-only",
          "jsx-attributes": { include: visible },
          // Digits and punctuation. The default also lets words in capitals through.
          words: { exclude: [/^[\s\d\p{P}\p{S}]+$/u] },
          "should-validate-template": true,
        },
      ],
    },
  },
);
