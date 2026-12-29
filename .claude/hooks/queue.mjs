// Points agents to scripts/queue.sh when they start heavy work without it. A reminder and not a
// guard: it reads the command by its text, and does not see one inside quotes or another script.
import { readFileSync } from "node:fs";

const { tool_input } = JSON.parse(readFileSync(0, "utf8"));
const command = (tool_input?.command ?? "")
  // What is only text: here-documents, then quotes.
  .replace(/<<-?\s*(["']?)(\w+)\1.*\n[\s\S]*?^\s*\2\b/gm, "")
  .replace(/'[^']*'|"(?:\\.|[^"\\])*"/g, "''");

// At the start of a command, also after variables and programs that run another one.
const start = String.raw`(?:^|[;&|(\n\x60{])\s*(?:(?:do|then|else|time|exec|nohup|command|env|rtk|proxy|timeout\s+\S+|\w+=\S*)\s+)*`;
const heavy = String.raw`(?:\S*/)?cargo(?:-nextest)?\s+(?:[-+]\S+\s+)*(?:test|t|clippy|build|b|nextest)(?![\w-])`;

// To ask for the options, the tests or the last run is not heavy.
const calls = command.match(new RegExp(`${start}${heavy}[^;&|\n]*`, "g")) ?? [];
if (calls.some((call) => !/\s(?:--help|-h|--version|-V|(?:--)?list|replay|show-config)(?=\s|$)/.test(call))) {
  console.error(
    "Other workspaces use this computer too, so heavy work waits for its turn. Put scripts/queue.sh in front:\n" +
      "  scripts/queue.sh cargo nextest run -p feedstone-core          for a suite, clippy or a build\n" +
      "  scripts/queue.sh --small cargo nextest run -p feedstone-core --test it pipeline::    for one test file\n" +
      "It can wait long, so run it in the background. See AGENTS.md.",
  );
  process.exitCode = 2;
}
