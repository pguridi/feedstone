# Roadmap

Work top to bottom. Each phase gets its own plan in `docs/superpowers/plans/`.

**Now:** the v1 design is approved. Phase 0 is done; see `docs/research/`. Its proposals wait for the owner's decision, then comes the phase 1 plan.

## v1

**Phase 0: throwaway tests**
- [x] YouTube player in a packaged build: plays, enters and leaves fullscreen, and its calls to the app are rejected
- [x] Embedding model: size, speed, and quality in English, Spanish and Portuguese
- [x] Vector scan over 100,000 articles
- [x] Article extraction on about 50 real pages

**Phase 1: reading and unification**
- [ ] Repo foundations: workspace, CI on three platforms, translation files, security checks
- [ ] Source contract, built-in sources on top of it, and starter lists
- [ ] Blocks and storage
- [ ] Home, both layouts, and the reader
- [ ] Search, media, menu bar, OPML

**Phase 2: triage**
- [ ] Embeddings and labels
- [ ] Ranking with reasons
- [ ] Summaries and digest
- [ ] Usage counter and monthly cap

**v1 is done when** the owner has used it instead of daily.dev for two weeks and does not want to go back.

## First public release

Licence, Apple signing, and automatic updates with an "Apply and restart" button. The matching "update available" alert is likely the first native notification.

## Later, in rough order

1. Newsletters over IMAP
2. Sites without feeds
3. Questions across the library, including chat with articles
4. FreshRSS and Miniflux sync
5. Server, self-hosted or cloud: cross-device sync and 24x7 fetching. Logging in uploads existing local data
6. Community: Mastodon sharing and a list directory first, then shared labels, then evaluating BitTorrent

Not yet placed: signed-in YouTube player test, YouTube subscription import, outside plugins (sources first), auto-translation, Windows and Linux versions, highlights, more languages, X (opt-in, with the user's own key and a spending cap).

## Excluded sources

Reddit, Discord, LinkedIn, Instagram and TikTok: access is closed, prohibited, or too limited.
