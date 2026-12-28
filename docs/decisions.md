# Decisions

What was decided and why. Add a row when the owner decides something; mark a replaced row as superseded instead of deleting it.

| Date | Decision | Why |
|---|---|---|
| 2026-12-27 | Local-first, no account, full use without AI | No subscription just to read; the user brings their own key |
| 2026-12-27 | No code from Chaski (GPL-3.0) or Folo (AGPL-3.0); no GPL or AGPL dependencies yet | Keeps the licence choice open |
| 2026-12-27 | Licensed under AGPL-3.0-or-later, and developed in public | Nobody can run a closed version, not even as an online service. The rules on copied code and GPL dependencies stay until the owner changes them |
| 2026-12-27 | Articles become blocks; no HTML in the UI | Sanitizers and Tauri both had bypasses in 2026; this removes the class of bug |
| 2026-12-27 | Plain SQLite, vectors in a normal table | Mature, and runs on a NAS. Turso Database is pre-1.0; sqlite-vector can be added later without moving data |
| 2026-12-27 | Article facts and user facts stored separately | Labels may be shared one day; personal data never is by default |
| 2026-12-27 | Fixed topic list plus free tags | Shared labels need a common vocabulary |
| 2026-12-27 | Our code ranks; AI only labels | An article cannot talk its way to the top |
| 2026-12-27 | Local multilingual embeddings, on by default | Good ranking without a key, tokens, or sending text away |
| 2026-12-27 | Priority is a daily set of up to 10 | A list that refills can never be finished |
| 2026-12-27 | One list and Three panes, chosen in settings | The owner wants both, and room for more layouts |
| 2026-12-27 | YouTube inline through its official player | Its terms forbid native playback. Falls back to a separate window if the test fails |
| 2026-12-27 | YouTube player stays signed out in v1, with "Open in YouTube" on every video | Signing in would put a live Google login inside the app, and may not work. A signed-in player window can be tested later |
| 2026-12-27 | MPL-2.0 allowed for dependencies we do not modify | The extraction libraries and Tauri need it, and it does not extend to our code |
| 2026-12-27 | Superseded by the next row: two libraries choose the article text; blocks come from the original page | One removes junk better, the other keeps code and images. See `docs/research/` |
| 2026-12-27 | `dom_smoothie` and our own rules choose the article text; `trafilatura` is out | The second library made only 4 points more new pages good, and the plan asked for 10. See `docs/research/phase-1a-extraction.md` |
| 2026-12-27 | Extraction leaves junk rather than lose a real sentence, so a junk phrase must be the whole paragraph and one that many sites write | A lost sentence leaves no trace; a reader can skip junk |
| 2026-12-27 | Multilingual MiniLM for embeddings, on title and excerpt only | Close to the larger models at a fraction of the memory |
| 2026-12-27 | Vectors scanned straight from SQLite | 40 ms for 100,000 articles, with no extension |
| 2026-12-27 | Publisher tags stored with articles, site-wide ones ignored | Free, specific, and work without a key |
| 2026-12-27 | Article metadata stored in a structured record: authors, dates, tags and more, each with its origin | Useful for sorting, search and filtering, and later for shared labels |
| 2026-12-27 | Original pages open in the browser | Keeps untrusted pages out of the app |
| 2026-12-27 | English, Spanish and Portuguese from the start | Retrofitting translation is expensive |
| 2026-12-27 | Portable from the start, macOS first | Windows and Linux are planned |
| 2026-12-27 | Architecture supports plugins from the start, sources first | Others should be able to add sources and features |
| 2026-12-27 | Core separate from Tauri, sync-ready data | A server is planned |
| 2026-12-27 | Tauri leaves `style-src` as we wrote it (`dangerousDisableAssetCspModification: ["style-src"]`). | Tauri would add a nonce, and browsers then ignore the `'unsafe-inline'` that the UI libraries need for styles. Scripts keep Tauri's protection. Injected CSS stays possible |
| 2026-12-27 | npm licences: 0BSD, Apache-2.0, BlueOak-1.0.0, BSD-2-Clause, BSD-3-Clause, CC0-1.0, ISC, MIT, MIT-0 and unmodified MPL-2.0; `caniuse-lite` (CC-BY-4.0) by name. By the coordinator, owner to confirm | All permissive. `caniuse-lite` is a data table used only while building. The list is in `ui/scripts/check-licenses.mjs` |
| 2026-12-27 | Rust licences: the list in `deny.toml`, plus "Apache-2.0 WITH LLVM-exception" for the crate `target-lexicon` only. By the coordinator, owner to confirm | Apache-2.0 with an extra permission. Used only while building on Linux |
| 2026-12-27 | Tauri's isolation pattern is not used. | It checks calls in a second script inside a frame, but ours are few, typed, and checked in Rust. It would also need frames, which the CSP forbids, and does not stop a page from using the network |
| 2026-12-27 | On macOS the web view gets a proxy that does not exist (`http://127.0.0.1:1`), through Tauri's feature `macos-proxy`. | The CSP does not cover `preconnect`, and a WebKit content rule list needs `unsafe` code. The UI needs no network: Rust fetches everything. The YouTube player in 1d will need an exception here and in the navigation rule |
| 2026-12-27 | The daily set stays open until the first refresh of the day has ended, and each day keeps its own set. By the coordinator, owner to confirm | Home may load while the first articles arrive, and the day would keep only those. With one set per day, a wrong clock cannot empty or replace the set of another day |
| 2026-12-27 | YouTube is paused: channels as a source, the player, the signed-in player test and subscription import leave 1c and 1d. The two earlier rows on the player hold for when it returns | The owner's choice. The plan of 1c had found that YouTube's terms forbid automated access in general. A YouTube feed that somebody pastes still works as an ordinary feed, and videos open the original page |
| 2026-12-27 | A story from several sources is a group of articles under a lead; nothing is moved | It can be undone, and keeps the matching rules and data of 1a |
| 2026-12-27 | GitHub releases are read from `releases.atom`. By the coordinator, owner to confirm | Each releases page advertises it, and it needs no key. GitHub's documented API is limited per hour and address |
| 2026-12-27 | Folders are real and nested, so that OPML maps one to one. Removing a folder never removes feeds without asking | Import followed by export gives the same tree, order and names |
| 2026-12-27 | A feed is subscribed once but may stand in several folders. By the coordinator, owner to confirm | Exports of other readers have that |
| 2026-12-27 | How often feeds are checked is a setting of the app, "Automatic" by default, with an override for each feed. A server's pause and the backoff after failures always win | The owner's choice. Automatic adapts to how often a feed posts, between 15 minutes and 24 hours |
| 2026-12-27 | "Always load the full page" is a switch for each feed | Some feeds cut their text without a sign |
| 2026-12-27 | The tree of folders and feeds stands in the sidebar with its own scrolling, and a click on a folder or a feed opens its list. A narrow window reaches it through the Feeds screen | The owner's choice. Settings stays visible |
| 2026-12-27 | Escape in the list of a folder or feed goes to Home, and in an article to its list. Removing a folder moves what it held one level up, with Undo. By the coordinator, owner to confirm | Nothing is unsubscribed by accident |
| 2026-12-28 | Closed folders are remembered over restarts, as a setting. E, S and O do nothing while a row of the tree has the focus. A row can move to the top from its menu; nothing is dragged. By the coordinator, owner to confirm | Hundreds of open rows at each start hide what matters, and nobody expects a letter to act on an article there |
| 2026-12-27 | "Mark all as done" for a feed and a folder. Articles older than 7 days when their feed is added are no news. By the coordinator, owner to confirm | An import would fill Home and the counts with thousands of old articles |
| 2026-12-27 | Left out of 1c: original pages, changing addresses in OPML, "Also show in". By the coordinator, owner to confirm | Nothing in 1c reads original pages, and a changed address can break a feed that works |
| 2026-12-27 | All feeds together may add 2 GB in 24 hours, then 250 KB each; at most 2 requests at a time for each host, images not counted; the newest two backups of the database are kept. By the coordinator, owner to confirm | A file with thousands of hostile addresses could fill the disk or be aimed at one server, and each migration left a full copy |
| 2026-12-27 | "Always load the full page" shows a page only when no line of the feed is missing on it, except that its last line may be cut off. By the coordinator, owner to confirm | The same strict rule as for pictures: a page can be an old copy or lose text |
| 2026-12-27 | The Feeds screen shows the tree in every window, with the details of each feed. By the coordinator, owner to confirm | One screen for addresses, intervals and failures |
| 2026-12-27 | Every push to `develop` publishes a dev build and every push to `main` a stable release, as GitHub releases of this repo. Work branches from `develop`; `main` only gets merges from it | The owner's choice. The app updates itself, so changes reach daily use at once |
| 2026-12-27 | Stable, dev and local builds are three apps, each with its own identifier and data. Stable keeps `dev.feedstone.app`. Local builds never update | A dev build or an experiment cannot damage the data of the app in daily use |
| 2026-12-27 | The dev feed is a prerelease with the fixed tag `dev-feed`, whose files are replaced. By the coordinator, owner to confirm | GitHub has a fixed address only for the latest stable release. It needs no second repo and no personal token |
| 2026-12-27 | Rust fetches updates with core's fetcher, and `tauri-plugin-updater` only verifies and installs. By the coordinator, owner to confirm | The plugin limits neither size nor redirects to http, and does not check which app is inside a package |
| 2026-12-28 | `develop` is the default branch on GitHub | The owner's choice. GitHub compares the workflow files of a commit with the default branch before a workflow may make its tag, and dev builds come from `develop`. New pull requests also go there |
| 2026-12-28 | Each channel has its own signing key, in its own GitHub environment that only its branch can use: `release-dev` for `develop`, `release-stable` for `main`. By the coordinator, owner to confirm | With one key, a push to `develop` could sign an update for the stable apps. It cannot be changed later without a new install by hand, because an installed app knows one key |
| 2026-12-28 | A page is marked as only for subscribers when its text visibly stops and the page says why: it ends in "…" right before a known notice, or it hides a longer part that it names as locked. A number of words or a short text is never a sign. By the agent that built it, owner to confirm | Many sites say "not free" and send the whole text, sites count words in different ways, and some languages have no spaces. A false alarm is worse than a miss |
| 2026-12-28 | `dom_smoothie` chooses on the whole page, and only boxes that a rule names are taken out of its result. Each rule has a limit, and all of them together take at most a quarter of the text; otherwise nothing is removed. By the coordinator, owner to confirm | Removing boxes first changed what was chosen, and a recipe lost its ingredients. Losing nothing real matters more than the number of good pages |
| 2026-12-28 | The name of a class counts only for a small box after the start of the text, with a button, or with a link and very few words. An ID never counts, and neither does the name of the author alone. By the agent that built it, owner to confirm | An introduction stood in a box called `newsletter-page-intro`, IDs are made from headings, and in reviews and interviews a name says who speaks |
| 2026-12-28 | "Mark all as done" leaves what came into the list after it was loaded. By the coordinator, owner to confirm | It must never close what the user did not see |
| 2026-12-28 | The questions for a private address and for an export with private feeds have the safe answer as their default, and after a refusal none is asked for 5 seconds. On macOS they are an alert of our own, with `unsafe` code in one file. By the coordinator, owner to confirm | The dialog plugin gives Return to the button that allows, and Escape no button outside English. Nobody should allow something by pressing a key too early |
| 2026-12-28 | The icon in the Dock goes away while the window is closed, and only the one in the menu bar stays | The owner's choice. An app without a window should not take a place in the Dock |
| 2026-12-28 | Closing the window keeps the app running, and Cmd+Q ends it. The setting "Keep running" is on at first; without it, closing also ends the app | The owner's choice. Feeds stay fresh, and whoever does not want that can turn it off |
| 2026-12-28 | Launch at login is off until the user turns it on, and then starts without a window | The owner's choice. Nothing starts by itself unasked |
| 2026-12-28 | The menu bar shows only an icon, without the number of unread articles | The owner's choice. A number would call for attention all day |
| 2026-12-28 | An episode that was heard to the end stays in the lists until the user marks it as done | The owner's choice. Nothing leaves by itself |
| 2026-12-28 | Sound goes on when the window is closed, with "Pause" in the menu of the icon | The owner's choice. A podcast is heard while doing something else |
| 2026-12-28 | A catalogue of feeds comes with the app. Users browse it by topic in Discover and get suggestions, and dead feeds are dropped from it | The owner's choice. Good feeds are hard to find, and browsing a list inside the app tells nobody anything |
| 2026-12-28 | A followed feed is dead after "gone for good" (410) on 3 different days, or after any other failure on at least 10 different days over at least 30 days. Only days on which another feed worked count | The owner's choice. A wrong setting on a server, a bad week or a computer that is offline must not end a feed |
| 2026-12-28 | A dead feed is asked once a month, "Check feeds now" leaves it out, and it stands in a list on the Feeds screen. Only the user removes it | The owner's choice. Nothing of the user is deleted by itself |
| 2026-12-28 | A dead feed comes back by itself only with an article that feedstone knows from before. Otherwise the user is asked | The owner's choice. Somebody else may have bought the address |
| 2026-12-28 | Discover stands in the sidebar, under Search | The owner's choice |
| 2026-12-28 | Suggestions stand only at the top of Discover, six at a time, each with its reason. There is no "not interested" button for now | The owner's choice. Home stays for reading |
| 2026-12-28 | The names of topics and the descriptions in the catalogue stand in its data file, in three languages, not in the translation files. By the coordinator, owner to confirm | They belong to the data and change with it. Tests of the file hold that no language is missing |
