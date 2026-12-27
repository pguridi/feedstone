# Roadmap

Work top to bottom. Each phase gets its own plan in `docs/superpowers/plans/`.

**Now:** the v1 design is approved. Phase 0 is done; see `docs/research/`. Phase 1 is split into four parts, each with its own plan. Parts 1a, the core pipeline, and 1b, the app, are built; `docs/research/phase-1b-first-use.md` says how the first use went and what is left. Next is the plan of 1c.

## v1

**Phase 0: throwaway tests**
- [x] YouTube player in a packaged build: plays, enters and leaves fullscreen, and its calls to the app are rejected
- [x] Embedding model: size, speed, and quality in English, Spanish and Portuguese
- [x] Vector scan over 100,000 articles
- [x] Article extraction on about 50 real pages

**Phase 1: reading and unification**
- [x] 1a, core pipeline: workspace, CI on three platforms, security checks, blocks, extraction, metadata and publisher tags, storage, safe fetching, source contract, feeds
- [ ] Better extraction, because the target of 80% good pages is still missed: clean leftover junk such as author notes, promotions and related links, and put back introductions written as a heading. Measure on new pages
- [ ] A signal for paywalled pages, so the reader shows an excerpt and a link instead of a cut article
- [x] 1b, the app: Tauri shell, translation files, Home, both layouts, the reader
- [ ] Original pages are kept: compressed, for 30 days, and permanently for saved articles
- [ ] 1c, all sources: the remaining built-in sources, starter lists, merging across sources, OPML, search
- [ ] 1d, daily use: audio, YouTube player, menu bar, background refresh

**Phase 2: triage**
- [ ] Embeddings and labels
- [ ] Ranking with reasons
- [ ] Summaries and digest
- [ ] Usage counter and monthly cap

**v1 is done when** the owner has used it instead of daily.dev for two weeks and does not want to go back.

## First public release

Apple signing, and automatic updates with an "Apply and restart" button. The matching "update available" alert is likely the first native notification.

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
