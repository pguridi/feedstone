import reactHooks from "eslint-plugin-react-hooks";
import { defineConfig, globalIgnores } from "eslint/config";
import tseslint from "typescript-eslint";
import lettersInRem from "./lint/letters-in-rem.js";
import noLiteralText from "./lint/no-literal-text.js";

export default defineConfig(
  globalIgnores(["dist"]),
  tseslint.configs.recommended,
  {
    files: ["src/**/*.{ts,tsx}"],
    ignores: ["**/*.test.{ts,tsx}"],
    extends: [reactHooks.configs.flat.recommended],
    plugins: { feedstone: { rules: { "letters-in-rem": lettersInRem, "no-literal-text": noLiteralText } } },
    // See each rule for what it cannot see. scripts/check-rules.sh refuses comments that turn them off.
    rules: { "feedstone/letters-in-rem": "error", "feedstone/no-literal-text": "error" },
  },
  {
    // An article has a size of its own.
    files: ["src/reader/{Article,Comment,Comparison}.tsx"],
    rules: { "feedstone/letters-in-rem": "off" },
  },
);
