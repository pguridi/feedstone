# feedstone

A local-first desktop feed reader: pick topics, let your own AI label what comes in, and get a feed built for you. Rust, Tauri v2, React, shadcn. "feedstone" is a codename.

## Before you start

Read `docs/roadmap.md` for the current phase and what is next. Product code waits until its phase has an approved plan.

## Rules

These hold for every change. If a task seems to need an exception, stop and ask the owner.

**Clean room.** Take ideas for Chaski and Folo from their READMEs and public docs only; leave their source unopened. Check every new dependency's licence: permissive, or MPL-2.0 if used unmodified. No GPL or AGPL.

**Hostile input.** Treat every feed, page, image, import and AI response as an attack.
- Articles reach the UI as blocks, never as HTML.
- SQL lives in the `store` module, with values passed as parameters.
- The UI reaches the outside world only through typed commands. Network, files and keys belong to Rust.
- AI that reads articles gets text in and returns schema-checked data, with no tools or secrets.

**Plugin-shaped sources.** Every source goes through the source contract: it says what to fetch, core fetches, and it parses the result. Built-in sources get no shortcuts.

**Two kinds of facts.** Store facts about an article apart from facts about the user.

**Spending.** Automatic AI runs only after the user enables it, and stops at their monthly cap. The app stays fully usable without AI.

**Languages.** Every visible string comes from the translation files, in English, Spanish and Portuguese. Rust returns codes, and the UI turns them into text.

**Platforms.** Core compiles on macOS, Windows and Linux and knows nothing about Tauri. OS-specific code sits behind an interface in `desktop`.

## Where things are

- `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md`: the v1 design. Read the matching section before planning or building a feature.
- `docs/security.md`: threat model. Read before touching fetching, parsing, commands, AI, keys, media or dependencies.
- `docs/decisions.md`: what was decided and why. Read before proposing a different approach.
- `docs/releases.md`: channels, versions, and how a release is made, signed and undone.
- `docs/taxonomy.md`: the topics and how to choose one. `docs/catalogue.md`: the feeds that ship with the app. Read before changing either.
- `docs/glossary.md`: the project's words. Read before naming a type, table, command or label.

## Commands

- `cargo test -p feedstone-core`: every test of core. Add `--test pipeline` for one file.
- `cargo test -p feedstone-desktop`: every test of the app. Add `UPDATE_TYPES=1` in front after changing a type that the UI uses.
- In `ui/`: `pnpm install` once, then `pnpm test`, `pnpm lint` and `pnpm typecheck`.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `scripts/check-rules.sh`: the other checks CI runs.
- `cargo run -p feedstone-core --example read -- <link>`: subscribes to a real site and prints its newest articles.
- `cargo run -p feedstone-core --example catalogue -- check`: asks every feed of the catalogue whether it still answers. Never in CI for a pull request.
- In `ui/`, `pnpm tauri dev`: runs the app as `feedstone Local`, with its data in `~/Library/Application Support/dev.feedstone.app.local`. The installed apps use other folders: leave those alone.
- In `ui/`, `pnpm tauri build -- --locked`: builds that same local app and its dmg into `target/release/bundle/`.
- `node --test scripts/release.test.mjs scripts/workflows.test.mjs` and `scripts/test-publish.sh`: the tests of the release scripts and of `release.yml`.
- `scripts/try-updates.sh <new folder>`: tries real updates on this Mac. It takes some minutes and opens windows.

## Finishing a change

After implementing each task or milestone, always run the `simplify` skill on its changes, before review. Then rerun the tests and commit what it improved. Keep the rules above, planned interfaces and hostile test cases intact when simplifying.

**Branches.** Start work from `develop`, and open pull requests to `develop`. `main` only gets merges from `develop`, and each one is a stable release that needs a new version. Every push to `develop` reaches the installed dev apps. Read `docs/releases.md` before touching versions, updates or workflows.

**Pull requests.** Open them ready for review, not as drafts, and assign them to `pguridi`. Then watch CI until it is green, and fix what fails. Merging is the owner's decision.

A change is done when its tests pass, anything handling outside content has a hostile test case, and the docs match: tick the roadmap, log new owner decisions, and update the design if behaviour changed.
