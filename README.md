# feedstone

A local-first desktop feed reader. Pick your topics, let your own AI label what comes in, and get a feed built for you. "feedstone" is a codename.

**Status:** early development. There is a first version for Macs with Apple Silicon, to read feeds with. See the [roadmap](docs/roadmap.md).

## What works today

- Add a site or feed by its address, and mark feeds as important.
- Home, with important feeds first, then everything else. Saved articles.
- Read articles in the app, with your choice of font, size and background, in one list or three panes.
- Every action from the keyboard. Cmd+K lists them all.
- English, Spanish and Portuguese, light and dark.

**Not yet:** AI, a YouTube player, audio and search. Videos and audio open the original page. What the first trial found is in [these notes](docs/research/phase-1b-first-use.md).

## Install

The app is not signed by Apple yet, so macOS asks for an extra step. You need a Mac with Apple Silicon and a GitHub account.

1. Sign in to GitHub and open the [Build runs](https://github.com/pguridi/feedstone/actions/workflows/build.yml). Choose the newest one with a green tick.
2. Under "Artifacts", download `feedstone-macos-apple-silicon`. Downloads are kept for 30 days.
3. Open the zip, then the dmg inside it, and drag feedstone to Applications.
4. Open feedstone. macOS blocks it. Close the message.
5. Go to System Settings, Privacy & Security, scroll down to the message about feedstone, and choose "Open Anyway".

There are no automatic updates: to update, download the newest build and replace the app. Your feeds and articles stay.

## What it will do

- Bring blogs, news, YouTube channels, podcasts and social feeds into one place, with a short daily list worth finishing.
- Work without an account, a subscription or AI. If you want AI, bring your own key.
- Keep your reading history on your computer.
- Speak English, Spanish and Portuguese from the start.
- Run on macOS first, then Windows and Linux.

Everything from the web is treated as hostile. See the [security model](docs/security.md).

## Contributing

Read [AGENTS.md](AGENTS.md) first; its rules apply to people and AI agents alike. In particular, do not copy code from other feed readers.

## Licence

[GNU Affero General Public License v3.0 or later](LICENSE).
