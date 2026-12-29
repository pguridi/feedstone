# Roadmap

Work top to bottom. Each phase gets its own plan in `docs/superpowers/plans/`.

**Now:** the v1 design is approved. Phase 0 is done; see `docs/research/`. Phase 1 is split into four parts, each with its own plan. All four are built: 1a, the core pipeline, 1b, the app, 1c, all sources, and 1d, daily use. `docs/research/phase-1d-first-use.md` says how the first use of 1d went and what is left, such as the steps for the owner at a real Mac. Discover is built too: `docs/superpowers/plans/2026-12-28-discover.md`, whose Task 8 has the numbers of the test of the whole. Icons and thumbnails are built too: `docs/superpowers/plans/2026-12-28-images.md`, whose Task 8 has the numbers of the test of the whole. Their text for `docs/security.md` waits for the owner. Discover shows icons too, which ship with the app: `docs/catalogue.md`. Earlier versions of an article are built too, and their Task 7 has such numbers: `docs/superpowers/plans/2026-12-28-article-versions.md`. Their text for `docs/security.md` waits as well. Of phase 2, the first part is done: 2a, your topics, whose plan has the numbers of the test of the whole in its Task 3.

## v1

**Phase 0: throwaway tests**
- [x] YouTube player in a packaged build: plays, enters and leaves fullscreen, and its calls to the app are rejected
- [x] Embedding model: size, speed, and quality in English, Spanish and Portuguese
- [x] Vector scan over 100,000 articles
- [x] Article extraction on about 50 real pages

**Phase 1: reading and unification**
- [x] 1a, core pipeline: workspace, CI on three platforms, security checks, blocks, extraction, metadata and publisher tags, storage, safe fetching, source contract, feeds
- [ ] Better extraction: 80% good pages is not reached (76% and 70% on the old pages, 41% on new sites, from 31%), because losing no real text comes first. What is left needs several pages of one site to compare. See `docs/research/phase-1-better-extraction.md`
- [x] A signal for paywalled pages, so the reader shows an excerpt and a link instead of a cut article
- [x] 1b, the app: Tauri shell, translation files, Home, both layouts, the reader
- [ ] Original pages are kept: compressed, for 30 days, and permanently for saved articles
- [x] 1c, all sources: the remaining built-in sources, starter lists, merging across sources, OPML, search
- [x] 1d, daily use: audio, menu bar, background refresh
- [x] The catalogue: checked feeds by topic, as data and a tool. See `docs/catalogue.md`
- [x] Discover: a catalogue of feeds by topic, with suggestions, and followed feeds that die are noticed
- [x] Icons and thumbnails: each feed with the icon of its site, also in Discover, and articles in lists with their picture, older ones when they are scrolled to
- [x] Earlier versions of an article: kept when a site changes its text, then shown, compared and switched. Plan: `docs/superpowers/plans/2026-12-28-article-versions.md`, whose Task 7 has the numbers of the test of the whole and what is left

**Phase 2: triage**

Its parts are in the plan of the first one, approved on 2026-12-29: `docs/superpowers/plans/2026-12-29-phase-2a-topics.md`. Each of the others gets its own plan.

- [x] 2a, your topics: Priority from the topics that you choose, with reasons, without a key or a model
- [ ] Embeddings and labels
- [ ] Ranking with reasons
- [ ] Summaries and digest
- [ ] The AI framework: connections, one gate for every request, usage counter and monthly cap. It comes before the labels. Plan, approved: `docs/superpowers/plans/2026-12-29-ai-framework.md`. The ChatGPT sign-in is built without a trial and stays in local builds until somebody with an account has tried it

**v1 is done when** the owner has used it instead of daily.dev for two weeks and does not want to go back.

## First public release

- [x] Two channels, stable and dev, that update themselves, with a "Restart to update" button: see `docs/releases.md`. Publishing starts once the owner has made the signing keys
- [ ] Apple signing
- [ ] An "update available" alert, likely the first native notification

## Later, in rough order

1. Newsletters over IMAP
2. Sites without feeds
3. Questions across the library, including chat with articles
4. Sync with FreshRSS, Miniflux and other servers through the Google Reader API: feeds, folders, read and saved. Asked for by the owner. Needs a security design first, because it keeps a login. Our own server can offer the same API to other readers, see 5
   - Plan, approved on 2026-12-29: `docs/superpowers/plans/2026-12-29-google-reader-sync.md`
5. Server, self-hosted or cloud: cross-device sync and 24x7 fetching. Logging in uploads existing local data
6. Community: Mastodon sharing and a list directory first, then shared labels, then evaluating BitTorrent

Paused by the owner: YouTube. That is channels as a source, the player, the signed-in player test, and subscription import. A YouTube feed that somebody pastes still works as an ordinary feed, and videos open the original page.

Not yet placed: outside plugins (sources first), auto-translation, Windows and Linux versions, highlights, more languages, X (opt-in, with the user's own key and a spending cap).

## Excluded sources

Reddit, Discord, LinkedIn, Instagram and TikTok: access is closed, prohibited, or too limited.
