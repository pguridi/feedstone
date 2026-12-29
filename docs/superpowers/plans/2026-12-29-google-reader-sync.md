# Sync through the Google Reader API: Design and Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** waits for the owner's approval. Nothing is built. For a decision, sections 1, 3, 4, 5 and 7 are enough; 2 has the facts and 6 is for the builder.

**Goal:** Who has a reader on a server, such as FreshRSS or Miniflux, sees the same feeds, folders, read and saved articles there and in feedstone.

**Architecture:** feedstone goes on fetching every feed itself. The server only tells which feeds there are, in which folders, and what is read and saved. For each article we store the last state that both sides agreed on, and all changes follow from that.

**Tech Stack:** as today. New in `desktop`: `keyring-core` and `apple-native-keyring-store` (both MIT or Apache-2.0).

**Spec:** the v1 design, sections 5, 6, 8 and 15, and `docs/security.md`.

## 1. What you get

You enter the address, name and password of your server once. From then on, what you read or save on the phone is read or saved here, and the other way round. A feed added on one side appears on the other. Changes made offline meet later. Without a server nothing changes.

**Not in the first version:** Inoreader, a second server, articles that only the server has, tags, and sync of "done", positions, important feeds or settings.

## 2. Facts

From public documentation, read on 2026-12-29 without any account. "?" means that it is not said there.

| | FreshRSS [1] | Miniflux [2] | The Old Reader [3] | BazQux [4] | Inoreader [5] |
|---|---|---|---|---|---|
| Runs | your server | your server | their service | their service | their service |
| Costs | free | free | free up to a number of feeds (100 in an example) | $30 a year after 30 days | API only on paid plans; Pro is listed at $7.50 a month |
| Login | name and a separate API password | name and password only for this API | password of the account | password of the account | OAuth with an app key; the old login needs the key too |
| Token | lasts ? | goes with a change only as `T`, not in the header | lasts ? | lasts 14 days | expires, and is renewed |
| ID of a feed | number | number, but the address when adding | 24 hex digits | address | address |
| ID of an article | ? | decimal in lists, long form with contents | 24 hex digits | signed 64 bits, in both forms | both forms |
| Most IDs at once | 10,000 in an example | 10,000 | 10,000 | 50,000 | 1,000 |
| Most articles at once | 1,000 in an example | ? | 1,000 | 1,000 | 100 |
| Next page | ? | a count, which shifts when something changes | a token | an article ID | a token |
| Folders of a feed | one, it seems | exactly one | one, it seems | several | several |
| Deletes old articles | by its settings | after 60 days if read, 180 if not, never starred ones | ? | keeps 500 for each feed | ? |
| Requests | ? | ? | ? | ? | 100 a day to read and 100 to change |

What follows:

- **The calls that we need have the same names everywhere.** Folders are flat.
- **Lists of IDs are cheap but have no links.** Each article must be loaded once from the server to know which of ours it is.
- **An article that is missing from a list may be read or deleted.** So absence proves nothing.
- **Miniflux answers unknown calls with `[]` and status 200.** That is not a success.
- **Inoreader does not fit.** Its key must stay secret and our repository is public. Users of one key share its limit [6], and one sync needs about five requests.

Sources: [1] [API](https://freshrss.github.io/FreshRSS/en/developers/06_GoogleReader_API.html), [setup](https://freshrss.github.io/FreshRSS/en/users/06_Mobile_access.html), [archiving](https://freshrss.github.io/FreshRSS/en/users/05_Configuration.html), and the [advice on sync](https://github.com/FreshRSS/FreshRSS/issues/2566#issuecomment-541317776) that it links to. [2] [API](https://github.com/miniflux/v2/blob/main/internal/googlereader/README.md), [settings](https://github.com/miniflux/v2/blob/main/docs/configuration.md). [3] [API](https://github.com/theoldreader/api). [4] [API](https://github.com/bazqux/bazqux-api), [price](https://bazqux.com/). [5] [Limits](https://www.inoreader.com/developers/rate-limiting), [app key](https://www.inoreader.com/developers/app-auth), [OAuth](https://www.inoreader.com/developers/oauth), [IDs](https://www.inoreader.com/developers/item-ids), [contents](https://www.inoreader.com/developers/stream-contents), [prices](https://www.inoreader.com/pricing). [6] [Documentation of RSS Guard](https://rssguard.readthedocs.io/en/latest/services/google-reader-api.html).

**Not verified.** Task 1 tries the first five:

1. Whether FreshRSS gives single articles by ID (`stream/items/contents`). Its page does not mention it.
2. Whether FreshRSS has one folder for each feed.
3. What happens on a server to the starred articles of a feed that is removed.
4. How long a token of FreshRSS lasts.
5. Whether a server marks an article as unread when its text changes.
6. The prices of The Old Reader, and how often it and BazQux may be asked.
7. Whether our TLS library accepts a certificate that the user trusts in macOS.

## 3. Three ways to build it

| | A. We fetch, only the state is synced | B. The server fetches, we read it | C. A, plus articles that only the server has |
|---|---|---|---|
| Work | medium | large: a second path for all content | A, and later part of B |
| Stories, comments | as now | break: they need to know which site answered, and it is always the server | break for the added articles |
| Versions, saved texts | as now | the server may have rewritten or skipped a text | mixed |
| Icons | as now | may lead through the server | as now |
| Dead feeds | as now | the server decides | as now |
| Discover | as now | as now, but following needs the server | as now |
| Articles from while the Mac was off | lost if they left the feed, as now | there | there |
| Requests to sites | ours and the server's | only the server's | ours and the server's |
| A hostile server | changes marks and suggests feeds | writes what you read | writes some of it |

**Recommendation: A.** Our defences depend on who answered, and only A keeps the server from putting a word into an article. C can come later. The price: a starred article that has left its feed is not shown here. Settings says how many there are.

With A, reading a story marks all its articles on the server. A star from there saves the text that is shown here at that moment. A feed that stopped here stays on the server.

## 4. When both sides change

**Read and saved.** For each article and mark:

| | Here as agreed | Here changed |
|---|---|---|
| **There as agreed** | nothing | send ours |
| **There changed** | take theirs | both say the same now: note it |
| **There unknown** | nothing | wait |

A mark is only yes or no, so two changes always agree. No clock is compared, and a change made offline or before a crash is still a difference at the next sync. When nothing was agreed yet, "read" and "saved" win.

- **Their state:** we ask for the IDs of the newest 10,000 articles, then of the unread, then of the starred ones. Read is what is in the first list and not in the second. In this order, an article that arrives in between is unknown, not read. One that lost its star is asked for by ID, and counts only if the server still has it.
- **Which article:** one of the same feed with the same link, and the same title if several have that link. In doubt, none. The first sync loads the newest 2,000, and the starred ones bit by bit up to 10,000. We keep hashes of link and title, and no text.
- **Done:** read or done here is read there. Read there is read here, but stays on Home. Unread there takes back both. Old articles that nobody opened are not sent as read.

**Feeds**

| What happens | What we do |
|---|---|
| Added here | Added there, unless it is private or at home |
| Added there | Added here. We ask first if a sync brings more than 100 |
| Removed here | You choose "Remove here and on the server" or "Remove only here". Sent once Undo is gone |
| Removed there | Stays here, in a list "No longer on the server" with "Remove here too" and "Keep", for one or all |
| Renamed | Each side keeps its names |

**Folders.** A folder inside another is "News - Spain" on the server, and a table remembers which is which. A move is synced like a mark, and if both sides moved a feed, ours wins. Where a feed can have only one folder, its first place counts. A folder gets a new name here when all its feeds went together to a new one there. No folder is ever deleted.

**Nothing is lost.** The server never deletes a feed, an article or a text here. More than 20 stars taken away in one sync, or more than 200 new ones, wait for your answer. When more than 50 articles become read or unread, a message offers Undo, which also reaches the server. "Mark all as done" sends the IDs that you saw, never "all".

**First connection.** Before anything changes, a screen says: "12 feeds are on both sides, 23 only on the server, 40 only here, 3 are private and stay here." You choose "Bring both together" (suggested) or "Only take from the server". Read or saved on one side is then so on both.

**Disconnecting** deletes the password and all notes about the server. Feeds, articles and marks stay on both sides. If you connect again, what was unsaved on only one side meanwhile comes back.

**Rhythm.** Every 15 minutes, a minute after your last change, after sleep, and with "Sync now". Failures wait longer each time, up to a day. A pause that the server asks for wins. After a refused login nothing is asked until you act. A failure is a quiet mark with its reason.

## 5. Security

This is the first login that feedstone keeps, and the first time that it tells anybody what you read.

**The password** lives only in the Keychain, locked to the scheme, host, port and name; another address deletes it. It is never in the database, logs or errors. The UI can set and delete it, never read it. We keep the password because BazQux needs it every 14 days; the token stays in memory. **macOS may ask again after each update,** because Apple does not sign our apps yet, as `docs/releases.md` foresaw. On the dev channel that can be several times a day.

**Stricter than for feeds,** which may use `http` and redirect:

- Only one fetcher knows the login. It reaches only the origin that the user confirmed, and **follows no redirect**. The user sees where the server moved, and enters the new address and the password again.
- `https` everywhere on the internet. `http` only to a private address, after a warning, and only while the name leads to a private one.
- The permission for a private address is for this server, never for a feed or picture. No switch ignores a bad certificate.

| Threat | Defence | Hostile test cases |
|---|---|---|
| A script in the UI connects its own server, to get feeds and reading history | A native dialog names the host and what it learns. "No" is the default | `connecting_needs_the_dialog`, `a_new_address_asks_again_and_deletes_the_password` |
| The login leaks | Requests have no `Debug`, errors are codes | `no_error_or_log_has_the_login`, `the_database_and_its_backups_have_no_login` |
| A redirect takes it elsewhere | None is followed, also not to the same host | `no_redirect_gets_the_login`: 301, 302, 303, 307, 308, for login, GET and POST |
| In another network, a stranger has the same private address | `https` stops it. With `http` nothing does: accepted, and the dialog says so | `http_is_refused_for_a_public_address`, `a_home_name_that_becomes_public_gets_nothing` |
| Huge or endless answers | After unpacking: 5 MB for a list, 30 MB for 100 articles, one at a time, 200 MB a day. 30 seconds, 10 pages, 5,000 feeds, 50,000 IDs | `a_bomb_stops_at_the_limit`, `a_page_that_repeats_ends`, `an_endless_list_stops` |
| Strange IDs | At most 64 letters, digits and few signs, sent back only as a value in a form | `ids_with_signs_or_sql_are_left_out`, `an_id_for_two_articles_counts_once` |
| HTML and false texts | Article texts and icons are skipped while reading. Names are plain text, cleaned as in OPML | `no_text_of_the_server_is_stored`, `a_name_with_tags_or_direction_marks_is_plain` |
| Feeds inside the network, so that we knock there | They count as if from an OPML file: blocked, without a question that pops up | `a_feed_at_home_from_the_server_is_not_asked`, `the_server_is_no_way_in_for_a_feed` |
| Thousands of new feeds | More than 100 wait for the user | `more_than_100_new_feeds_wait` |
| A server that is broken or taken over removes everything | Section 4. `[]`, an error page or a cut list changes nothing | `an_empty_server_removes_nothing`, `an_empty_list_in_place_of_an_object_is_an_error`, `many_lost_stars_wait` |
| Logging in too often locks the account | One try for each sync, none after a refusal | `a_refused_login_is_not_repeated` |

**The server learns** the feeds that are not private, their folders, what you read and save and when, your IP address, and that you use feedstone. **Not** "done", positions, versions, searches, important feeds, Discover, private feeds and feeds at home.

**Proposed for `docs/security.md`,** only with the owner's approval. Threats and defences:

> | The login of a sync server leaks | Only in the system credential store, locked to address and name. The UI can set or delete it, never read it. Only one fetcher knows it: it reaches only the origin that the user confirmed in a native dialog and follows no redirect. `https`, except for a private address after a warning |
> | A sync server is hostile or taken over | It can only change "read" and "saved" and name feeds. Its texts, HTML and icons are never stored or shown. It removes no feed, article or text. Many new feeds or changed stars wait for the user, and many articles read at once can be undone. Answers have limits, and one that is not complete changes nothing |
> | A sync server names addresses in the home network | They count like those of an imported file: blocked until the user allows each one |

Accepted risks:

> - A sync server learns which feeds are followed, except private ones, and what is read and saved, and when.
> - With a sync server over `http` at home, others on that network can read the login, and in another network a stranger's device at the same address gets it. The dialog says so.
> - A sync server can mark articles as read or unread, and change a few stars, without a question.

Privacy:

> Reading history leaves this computer only when the user connects a sync server, and goes only there.

## 6. Tasks

Each can be merged alone, and each ends with `simplify`, tests and a commit. **Nothing is visible before Task 7,** because every push to `develop` reaches the installed dev apps. Tests start with failing ones and use only local servers. The hostile cases of section 5 belong to the task that builds the defence.

**Migrations:** no local branch has a 016 on 2026-12-29. The three below take the next free numbers when merged: 016 to 018, or from 017 on if 016 is taken by then. A released one is never changed. All tables are local only.

**Files:** `crates/core/src/sync/{mod,protocol,decide,run}.rs`, `fetch/server.rs`, `store/sync.rs`; `crates/desktop/src/{secrets,sync}.rs`; `ui/src/settings/Sync.tsx` and the three translation files.

- [ ] **Task 1: Try two real servers.** FreshRSS and Miniflux in containers on this computer, with made-up accounts and local feeds. The source of FreshRSS stays closed. Answer points 1 to 5 of "Not verified", and record the answers, also to a wrong login and an expired token, for the tests. Gives `docs/research/google-reader-servers.md` and corrections to this plan. If FreshRSS gives no single articles, Task 2 uses `stream/contents` for it.
- [ ] **Task 2: Requests and answers.** `protocol.rs`, which like a source touches no network: `Kind { FreshRss, Miniflux, OldReader, BazQux, Other }`, `ItemId`, and a function for each request and each answer. A change carries the token in the header and as `T`. Tests: `reads_the_answers_of_each_server`, `both_forms_of_an_id_are_one` (`-355401917359550817` is `fb115bd6d34a8e9f`), `an_id_of_24_digits_stays_as_it_is`.
- [ ] **Task 3: The fetcher with a login.** `ServerFetcher::new(origin, is_home)` and `ask(ServerRequest)`, with the client settings and address checks of `Fetcher`. Test: `an_expired_token_is_renewed_once`, besides the hostile cases for redirects, addresses and sizes.
- [ ] **Task 4: Connect and disconnect, without a screen.** The trait `Secrets { set, get, delete }` in core, its Keychain version in `desktop`, `Question::ConnectServer { host, port, is_encrypted }`, the commands `connectServer`, `disconnectServer` and `syncStatus`. Migration `server`: the tables `server` (kind, address, name, last success, failures, pause) and `server_feed` (its ID there, our feed, its state, the agreed folder). Tests use `Secrets` in memory, never a real Keychain: `disconnecting_deletes_the_password_and_the_rows`, `without_a_password_nothing_is_asked`. `cargo deny` accepts the crates.
- [ ] **Task 5: Feeds.** `preview` with the four numbers, and bringing the feeds together. A new feed from the server goes into the folder of that name. Tests: each row of the table "Feeds", `the_preview_changes_nothing`, `spellings_of_an_address_are_one_feed`, `private_feeds_are_not_sent`, `a_removal_waits_for_undo`, `a_stopped_feed_stays_on_the_server`, `replacing_a_feed_asks_about_the_old_one`.
- [ ] **Task 6: Read and saved.** `decide(agreed: Option<bool>, here: bool, there: Option<bool>) -> Step`, with `Step { Nothing, Agree, Take(bool), Send(bool) }`. Marks go through `set_saved` and its neighbours in `states.rs`, so that versions and stories follow; taking back "read" is new there. What was agreed is written after the server's OK, as what was sent. Migration `server_item`: ID there, our item or null, two hashes, the agreed marks. Tests: all 18 cases of `decide`, `an_article_that_arrives_between_two_lists_is_not_read`, `a_deleted_article_changes_nothing`, `a_crash_before_noting_is_harmless`, `a_click_during_a_sync_is_kept`, `a_story_of_two_feeds_settles`, `an_old_article_is_not_sent_as_read`, `the_server_has_an_article_before_we_do`, `undo_also_reaches_the_server`.
- [ ] **Task 7: Settings and rhythm.** Connect, preview, state, errors with a way out, "Sync now", disconnect; "No longer on the server" on the Feeds screen; the two choices when removing. The texts say where FreshRSS and Miniflux set the password for the API. Tests in both layouts and three languages, `the_password_field_is_emptied`, `changes_wait_a_minute`, `a_pause_wins`, `a_sync_and_a_refresh_do_not_block_each_other`.
- [ ] **Task 8: Folders.** Moves and new names in both directions. Migration `server_folder`: name there, our folder. Tests: `a_move_reaches_the_other_side`, `moved_on_both_sides_ours_wins`, `a_nested_folder_keeps_its_place`, `two_folders_with_one_name_stay_apart`, `a_new_name_is_no_new_folder`, `our_other_places_stay`, `no_folder_is_deleted`.
- [ ] **Task 9: The whole.** Two weeks of made-up days with both servers and a network that fails at random: both sides agree at the end, and nothing saved is missing. Measure the first sync with 300 feeds, and correct the limits, which are estimates until then. Update the design, glossary ("Sync server"), decisions, roadmap, and `docs/security.md` with the approved text.

## 7. Questions for the owner

"Yes" accepts the recommendation.

1. **Shall feedstone go on fetching the feeds itself, and share only feeds, folders, read and saved with the server?** *Recommended: yes.* A server then never writes what you read. The price: articles that only the server has are not shown.
2. **Shall the first version work with one server, of FreshRSS, Miniflux, The Old Reader or BazQux, and leave out Inoreader?** *Recommended: yes.* Inoreader needs a paid plan and a secret key.
3. **Shall an article that you read elsewhere stay on Home, marked as read, until it is done?** *Recommended: yes.* Nothing leaves by itself. Otherwise reading on the phone also empties Home.
4. **Shall a feed that was removed on the server stay here until you confirm?** *Recommended: yes.* A broken server then removes nothing.
5. **Shall `http` be allowed for a server at home, after a warning?** *Recommended: yes.* Many have no certificate. On the internet it is always refused.
6. **Do you approve the text for `docs/security.md`, with the password in the Keychain, although macOS may ask again after each update until Apple signs the apps?** *Recommended: yes*, with Apple signing before this reaches the stable channel.
