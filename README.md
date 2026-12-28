# feedstone

A local-first desktop feed reader. Pick your topics, let your own AI label what comes in, and get a feed built for you. "feedstone" is a codename.

**Status:** early development. There is a first version for Macs with Apple Silicon, to read feeds with. See the [roadmap](docs/roadmap.md).

## What works today

- Add a site or feed by its address, and mark feeds as important.
- Home, with important feeds first, then everything else. Saved articles.
- Read articles in the app, with your choice of font, size and background, in one list or three panes.
- Every action from the keyboard. Cmd+K lists them all.
- English, Spanish and Portuguese, light and dark.

**Not yet:** AI, audio and search. Videos and audio open the original page. What the first trial found is in [these notes](docs/research/phase-1b-first-use.md).

## Install

You need a Mac with Apple Silicon. There are two channels. They are separate apps with separate data, so you can have both.

- **Stable**, for everyday use: [download feedstone](https://github.com/pguridi/feedstone/releases/latest/download/feedstone-macos-apple-silicon.dmg). The link works from the first stable release on.
- **Dev**, a new build after every change, sometimes broken: [download feedstone Dev](https://github.com/pguridi/feedstone/releases/download/dev-feed/feedstone-dev-macos-apple-silicon.dmg). It has an orange icon.

The app is not signed by Apple yet, so macOS asks for an extra step the first time:

1. Open the dmg and drag the app to Applications.
2. Open the app. macOS blocks it. Close the message.
3. Go to System Settings, Privacy & Security, scroll down to the message about the app, and choose "Open Anyway".

After that it updates itself: it downloads new versions of its own channel, and "Restart to update" appears when one is ready. You can turn that off in Settings. If you had installed a build from before these channels, replace it with the stable app. Your feeds and articles stay. How releases work is in [docs/releases.md](docs/releases.md).

## What it will do

- Bring blogs, news, podcasts and social feeds into one place, with a short daily list worth finishing.
- Work without an account, a subscription or AI. If you want AI, bring your own key.
- Keep your reading history on your computer.
- Speak English, Spanish and Portuguese from the start.
- Run on macOS first, then Windows and Linux.

Everything from the web is treated as hostile. See the [security model](docs/security.md).

## Contributing

Read [AGENTS.md](AGENTS.md) first; its rules apply to people and AI agents alike. In particular, do not copy code from other feed readers.

## Licence

[GNU Affero General Public License v3.0 or later](LICENSE).
