import reactHooks from "eslint-plugin-react-hooks";
import { defineConfig, globalIgnores } from "eslint/config";
import tseslint from "typescript-eslint";
import noLiteralText from "./lint/no-literal-text.js";

export default defineConfig(
  globalIgnores(["dist"]),
  tseslint.configs.recommended,
  {
    files: ["src/**/*.{ts,tsx}"],
    ignores: ["**/*.test.{ts,tsx}"],
    extends: [reactHooks.configs.flat.recommended],
    plugins: { feedstone: { rules: { "no-literal-text": noLiteralText } } },
    // See the rule for what it cannot see. scripts/check-rules.sh refuses comments that turn it off.
    rules: { "feedstone/no-literal-text": "error" },
  },
);
