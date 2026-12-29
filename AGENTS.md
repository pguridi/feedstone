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

Many workspaces share this computer, so whatever is heavy waits for its turn behind `scripts/queue.sh`: whole suites, clippy and builds. The wait can be long, so run it in the background. `--small` is a lane of its own for a single test file.

- `scripts/queue.sh cargo nextest run -p feedstone-core`: every test of core.
- `scripts/queue.sh --small cargo nextest run -p feedstone-core --test it pipeline::`: one file, here `tests/it/pipeline.rs`. A name is found inside longer ones too: `sources::` also runs `link_sources`. For the tests inside a module of the crate: `--lib pictures::`. The same for `feedstone-desktop`.
- `scripts/queue.sh cargo nextest run -p feedstone-desktop`: every test of the app, some with a real window. Add `UPDATE_TYPES=1` in front after changing a type that the UI uses.
- In `ui/`: `pnpm install` once, then `../scripts/queue.sh pnpm test`, `pnpm lint` and `pnpm typecheck`. One file needs no queue: `pnpm test src/feeds/FeedsScreen.test.tsx`.
- `cargo fmt --check`, `scripts/queue.sh cargo clippy --all-targets -- -D warnings` and `scripts/check-rules.sh`: the other checks CI runs.
- `--profile debugging`, for `cargo build` or `cargo run`: with all that a debugger needs. Otherwise a backtrace has only files and lines.
- `cargo run -p feedstone-core --example read -- <link>`: subscribes to a real site and prints its newest articles.
- `cargo run -p feedstone-desktop --example secrets`: tries the real Keychain with made-up passwords. macOS asks questions, so only the owner runs it.
- `cargo run -p feedstone-core --example catalogue -- check`: asks every feed of the catalogue whether it still answers. Never in CI for a pull request. `-- icons <folder>` loads their icons again.
- In `ui/`, `pnpm tauri dev`: runs the app as `feedstone Local`, with its data in `~/Library/Application Support/dev.feedstone.app.local`. The installed apps use other folders: leave those alone.
- In `ui/`, `../scripts/queue.sh pnpm tauri build -- --locked`: builds that same local app and its dmg into `target/release/bundle/`.
- `node --test scripts/*.test.mjs` and `scripts/test-publish.sh`: the tests of the scripts and of the workflows.
- `scripts/try-updates.sh <new folder>`: tries real updates on this Mac. It takes some minutes and opens windows.

## Tests and disk space

- A new file of tests goes into `tests/it/` of its crate, with a `mod` line in `main.rs`. Only what needs the main thread is a program of its own, directly in `tests/`.
- While you work, run only the tests that your change touches. Run the whole suites once, before you report.
- A test has a name that begins with `heavy_` when it takes 2 seconds or more and only computes: no file, socket or process, no clock except to limit its own time, and no library with other code for each processor (pictures, hashes, compression, HTML, XML). For a pull request, CI runs those only on Linux.
- A test that needs a folder takes `TestFolder` in core, `Folder` in desktop and `testFolder(t)` in the scripts. They remove it, also when the test fails. When a test kills a process, the parent has the folder.
- A test that waits for a server gets a short time limit through a parameter of the code. No test reaches the internet.
- When `target/` is above 8 GB and nothing runs in it: `cargo clean -p feedstone-core -p feedstone-desktop`.
- When the task is done: `cargo clean`. Delete copies made for a review when you report.

## Finishing a change

After implementing each task or milestone, always run the `simplify` skill on its changes, before review. Then rerun the tests and commit what it improved. Keep the rules above, planned interfaces and hostile test cases intact when simplifying.

**Branches.** Start work from `develop`, and open pull requests to `develop`. `main` only gets merges from `develop`, and each one is a stable release that needs a new version. Every push to `develop` reaches the installed dev apps. Read `docs/releases.md` before touching versions, updates or workflows.

**Pull requests.** Open them ready for review, not as drafts, and assign them to `pguridi`. Then watch CI until it is green, and fix what fails. Merging is the owner's decision.

A change is done when its tests pass, anything handling outside content has a hostile test case, and the docs match: tick the roadmap, log new owner decisions, and update the design if behaviour changed.
