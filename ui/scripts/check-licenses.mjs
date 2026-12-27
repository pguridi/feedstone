// Checks the licence of every installed package, also those used only for development.
import { execFileSync } from "node:child_process";
import { pathToFileURL } from "node:url";

/** Permissive licences, and MPL-2.0 for packages we do not modify. */
const ALLOWED = new Set([
  "0BSD", "Apache-2.0", "BlueOak-1.0.0", "BSD-2-Clause", "BSD-3-Clause", "CC0-1.0", "ISC", "MIT",
  "MIT-0", "MPL-2.0",
]);

/** Packages allowed by name, each with its reason. */
const EXCEPTIONS = {
  // CC-BY-4.0. A data table read by the build, and no part of the app.
  "caniuse-lite": "CC-BY-4.0",
};

/** @param {string} license An SPDX expression. Anything unusual is refused. */
export function isAllowed(license) {
  const inner = license.match(/^\(([^()]*)\)$/)?.[1] ?? license;
  return inner
    .split(" AND ")
    .every((part) => part.split(" OR ").some((id) => ALLOWED.has(id)));
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const found = JSON.parse(execFileSync("pnpm", ["licenses", "list", "--json"], { encoding: "utf8" }));
  const refused = Object.entries(found).flatMap(([license, packages]) =>
    packages
      .filter(({ name }) => !isAllowed(license) && EXCEPTIONS[name] !== license)
      .map(({ name }) => `${name}: ${license}`),
  );
  if (refused.length > 0) {
    console.error(`Licences that are not allowed:\n${refused.join("\n")}`);
    process.exit(1);
  }
  console.log(`${Object.values(found).flat().length} packages have an allowed licence`);
}
