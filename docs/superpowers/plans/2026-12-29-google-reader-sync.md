# Sync through the Google Reader API: Design and Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:subagent-driven-development (recommended) or superpowers:executing-plans.

**Status:** approved by the owner on 2026-12-29, with "yes" to all eight questions in section 7. That includes the text for `docs/security.md` in section 5, which goes in with Task 8. The plan for topics takes migration 016, so this one starts at 017.

**Goal and architecture:** the same feeds, read and saved articles in feedstone and on a server with FreshRSS or Miniflux. feedstone goes on fetching every feed itself. The two sides meet by the rule in section 4.

**Tech Stack:** as today. New in `desktop`: `security-framework` (MIT or Apache-2.0) for the Keychain, only on macOS.

**Spec:** the v1 design, sections 5, 6, 8 and 15, and `docs/security.md`.

## 1. What you get

You connect your server once. From then on, what you read or save on the phone is read or saved here, and the other way round. A feed added on one side appears on the other. Without a server nothing changes.

**First version:** one server, and no feed or folder is ever removed there. **Later:** The Old Reader and BazQux, after a test with an account; moves and new names of folders; removing feeds on the server. **Not planned:** Inoreader, articles that only the server has, sync of "done", positions and settings.

## 2. Facts

From public documentation, and tried with FreshRSS 1.31.1 and Miniflux 2.3.7 on 2026-12-29: [what was sent and what came back](../../research/google-reader-servers.md).

| | FreshRSS [1] | Miniflux [2] |
|---|---|---|
| Address | ends in `/api/greader.php` | that of the site |
| Login | name and a separate API password | name and password only for this API |
| Token | the same until the password changes; needs the header | the same until the password changes; for a `POST` only as `T` |
| ID of an article | decimal in lists, 16 digits; long form with contents | decimal in lists, from 1 up; long form with contents |
| Most IDs at once | more than 10,000; 20 if we do not say | 10,000 |
| Deletes old articles | as installed: after 3 months or above 200 for each feed, also unread, never starred ones | after 60 days if read, 180 if not, never starred ones |
| Unknown calls | status 400 | `[]` with status 200 |
| Unknown list | all articles | status 400 |
| A changed text | unread only if the user turned that on | stays read |
| Links | as in the feed | without tracking, and then the query is sorted and written anew |
| Titles | `&`, `<`, `>` as wide characters | plain |

- **Others:** The Old Reader [3] and BazQux [4] have the same calls, but use the password of the account. Inoreader [5] needs a paid plan and an app key that must stay secret, while our repository is public.
- **Lists of IDs have no links,** so each article must be loaded once to know which of ours it is.
- **A missing article may be read or deleted.** The advice for FreshRSS takes it as read; we do not.

Sources: [1] [API](https://freshrss.github.io/FreshRSS/en/developers/06_GoogleReader_API.html), [setup](https://freshrss.github.io/FreshRSS/en/users/06_Mobile_access.html), [archiving](https://freshrss.github.io/FreshRSS/en/users/05_Configuration.html), [advice on sync](https://github.com/FreshRSS/FreshRSS/issues/2566#issuecomment-541317776). [2] [API](https://github.com/miniflux/v2/blob/main/internal/googlereader/README.md), [settings](https://github.com/miniflux/v2/blob/main/docs/configuration.md). [3] [API](https://github.com/theoldreader/api). [4] [API](https://github.com/bazqux/bazqux-api). [5] [App key](https://www.inoreader.com/developers/app-auth).

**Answered by Task 1:**

1. FreshRSS gives single articles by ID, with `POST stream/items/contents`.
2. That answer says on both servers if an article is read and starred. Section 4 holds.
3. FreshRSS makes a changed article unread only with a setting that is off at first. Miniflux did not.
4. A token stays the same after each login and a restart, and ends with the password. No end by time was seen in a trial of minutes. A feed that is added twice stays one, and the second answer is an error that does not always say why.

**Still open:** whether our TLS library accepts a certificate that the user trusts in macOS. Its documentation says yes. To try it, somebody must confirm a dialog of macOS.

## 3. Three ways to build it

| | A. We fetch, only the state is synced | B. The server fetches, we read it |
|---|---|---|
| Work | medium | large |
| Stories, comments | as now | break: they need to know which site answered |
| Versions, saved texts | as now | the server may have rewritten or skipped a text |
| Icons, dead feeds, Discover | as now | depend on the server |
| Articles from while the Mac was off | lost if they left the feed, as now | there |
| Requests to sites | ours and the server's | only the server's |
| A hostile server | changes marks, names feeds | writes what you read |

**C** is A plus the articles that only the server has. It brings the problems of B for those.

**Recommendation: A.** Our defences depend on who answered, and only A keeps the server out of the articles. Settings says how many stars of the server were not found here or not looked at.

A star from the server saves the text that is shown here. A feed that stopped here stays on the server, and one that replaces it is added there.

## 4. How the two sides meet

**One rule for "read" and "saved":**

1. **Only what you do here is sent.** While a server is connected, opening, done, save and their Undo write into a list of changes, for each article of the story whose feed the server has. Merges, splits, versions and the server never write there. Undo of something that was not sent yet only takes it out of the list, and what was there before is back.
2. **A change stays in the list until its answer is noted.** That answer is the article itself, loaded again: both servers say `OK` also for an ID that they do not have. A newer one for the same mark takes its place, and an answer to the older one does not remove it. A group that fails is split. An article whose change does not succeed holds up no other, is tried once a day, and leaves the list after 90 days. Settings says how many did.
3. **The server's change is taken only for an article without a change in the list.** We note what the server said last, and only a difference from that is a change.

Each sync first loads the lists of IDs, then checks that the server was not restored, then looks at the articles in the list of changes and sends what is not so yet, and then asks for news. An article seen for the first time gives only what is set there, read or a star.

**Lists of IDs say where to look:** the newest 10,000 articles, the starred and the unread ones, in this order. The unread come last, so that every article that a list names was already there when we asked for them. One that came later, with "read" written by its feed, would count as read. For the same reason only articles that these lists name, or that we knew before, are asked for. What counts is the server's answer for the article itself, with its link and marks. So a missing article or a list that was cut changes nothing.

**A mark in that answer counts only if the lists confirm it,** because FreshRSS writes the categories of a feed beside its own marks, and so a feed can call its articles read or starred. A star is true if the list of starred articles has it. "Read" is true if the list of unread ones is whole and does not have it. When a list does not tell, that mark is not told, and nothing follows. A mark that is missing needs no list. A mark that was set after the lists were loaded is therefore seen one sync later. So **a mark that we set is judged only in the next sync,** with new lists: until then it has neither succeeded nor failed. One that we took away is seen at once, except where a feed wrote it itself. With more than 50,000 unread articles, or with one damaged ID among them, that list is never whole. Then "read" never arrives from the server, stars do, and what is read here is still sent. Settings says so. An article that the server does not have any more is noted as gone, and not asked for again unless a list names it.

**Which article is meant:** one of the same feed with the same link **and** the same title, always. If our article has a date, that of the server may be at most 12 hours away. If ours has no title, the date must be the same to the second, because both servers make up a title from the text. If this is so for several, here or there, none is meant.

- **Links:** both go through `without_tracking`, then lose `mtm_*`, `srsltid` and `vero_id`, and their parameters are decoded and sorted, because Miniflux does that. `%7E` in a path counts as `~`, as FreshRSS writes it. This form is only for the sync, and `without_tracking` stays as it is.
- **Titles:** the wide `＆＜＞＂／` of FreshRSS count as the plain ones, signs such as `&#8217;` are decoded, tags are left out, and the first 200 characters count.
- **What is lost:** a corrected title finds nothing until both sides have loaded it, then it is found again. A date that moves by more than 12 hours is lost on Miniflux, which keeps the first one. Articles of ours without a link, or without title and date, are never found. When one there has more than 100 of ours with its link and title, or with its link and no title, none of these is found.
- **What stays open:** two articles of one feed with the same link and title, and dates less than 12 hours apart or none here, are one for us until we know both. "The same title" is meant after the tags are gone and in the first 200 characters, so `Vec<String> is slow` and `Vec<u8> is slow` count as one. And if two articles with one link and such dates swap their titles, and only one side has loaded that, each finds the other one. What is taken over then, such as a star, stays on the wrong article.

**No match is kept.** We store the link and title as hashes, and the date, of each article there. Each sync finds the pairs of a feed anew from all that is known on both sides, without the articles that are gone there. If the form of the hashes ever changes, those of the server are loaded again, so we store a number for that form. So a match made earlier ends when a second article fits, or when an ID now stands for another article. Without a pair, nothing is noted or taken for the article there, and a change of ours waits. A pair that comes back goes on from what was noted last. If an article there now belongs to another one of ours, it counts as seen for the first time.

The first sync looks at the newest 2,000, and bit by bit at up to 10,000 stars.

- Read or done here is read there. Read there is read here, but stays on Home.
- Unread there takes back "read" here, never "done".
- A story with several articles on the server loses "saved" or "read" only when none of them has it any more.

**The hard cases, played through:**

| Case | What happens |
|---|---|
| A story joins or splits, also through a hostile feed | You did nothing, so nothing is sent. The two sides may differ until you act |
| You take a star away, the answer is lost in a crash, you save again | "Saved" takes the place of the older change and is sent |
| Done here, then unread there because of an edit | It stays done, and nothing is sent |
| The server does not have the article yet | The change waits, as in rule 2 |
| Two computers with feedstone | What one sends, the other takes and never sends on. Done on one is only read on the other |
| Both change the same article | The last to reach the server wins, also a computer that was offline for a week. A star lost that way is listed with Undo |

**A server that was restored or installed anew** has older marks, and may give IDs again. So each sync, before it sends or takes anything, asks for the newest known article of up to 10 feeds, only those that we first saw there in the last 30 days. If most are gone or are others, the sync stops and shows the screen of the first connection, with a third choice: "Nothing was restored, go on". What the server said is forgotten only after another choice. Your list of changes is sent with any choice. A known feed ID with another address counts as another feed, with one exception: see "A server that changes an address" in Task 5 (owner to confirm).

**Feeds**

| What happens | What we do |
|---|---|
| Added here | Added there with the name of its first folder, after it answered from a public address. Not if it is private or at home. The list of feeds, before and after, tells whether it is there, not the answer. A try that fails can leave an empty folder there |
| Added there | Added here, into the folder of that name at the top level. Without a folder if the server has it only in its own category for feeds without one: "Uncategorized" of FreshRSS, "All" of Miniflux |
| Removed here | Stays there and on other computers, and does not come back here, also when it is added there again. Following it here brings it back |
| Removed there | Its stars are gone there. Stays here, in a list "No longer on the server" with "Remove here too" and "Keep", for one or all |
| Marked as private later | The app says that the server knows it already, and that it can only be removed there |

**What the server can take away.** It never deletes a feed, an article or a text here. It can take away up to 20 stars, counted over the last 7 days; your answer starts the count again. More of them wait for you. Settings lists each for 30 days, with Undo. Meanwhile its pictures may expire, and if its feed was removed here it is in no other list. More than 200 new stars or 100 new feeds wait too. "Read" has no limit, because such an article stays on Home.

**First connection.** Nothing changes before you choose. The screen counts the feeds on each side, and lists those that would be sent.

- **"Bring both together"** (suggested): all feeds in that list are sent, and what is read and saved in the feeds that the server then has goes into the list of changes.
- **"Only take from the server":** feeds and marks that are only here now stay here, except what waits in the list of changes. Later changes go both ways.

**Disconnecting** deletes the password and all notes, also changes that were not sent. After connecting again, "Bring both together" brings back what was taken away on only one side.

**Rhythm.** Every 15 minutes, a minute after your last change, after sleep, and with "Sync now". Failures wait longer each time. Any wait, also one that the server asks for, is a day at most, and Settings says until when. After a refused login nothing is asked until you act.

## 5. Security

**The password** lives only in the Keychain, locked to scheme, host, port, path and name. Password and token are never in the database, logs or errors, and an address that contains a login is refused. The UI can set and delete the password, never read it. The token stays in memory.

**What exists and what is new.** `Fetcher` checks public addresses at the connection itself. But for an allowed private host it connects to any address. It only knows GET, and has no place for the token. New to build:

- A fetcher that alone knows the login. It asks only below the address that the user confirmed, and **follows no redirect**. The app says that the server moved, and tells the new address only when it is the same one with `https`: a hostile server could write the password into any other.
- For `http`, a check that lets only private addresses through: for a name at the connection, for a written IP before it. On the internet only `https` is allowed. With `https`, a server confirmed at home may answer from anywhere, because its certificate proves who it is.
- A native question with the whole address, what the server will learn, and the warning for `http`. The old password goes only after "Yes".

No switch ignores a bad certificate. The permission for a private address is never for a feed or picture.

| Threat | Defence | Hostile test cases |
|---|---|---|
| A script in the UI connects its own server, to get the reading history | The native question, with "No" as the default | `connecting_needs_the_question`, `another_path_asks_again`, `a_refused_question_keeps_the_password` |
| A script in the UI destroys what is on the server | No request that removes a feed or folder exists. It can change marks: accepted | `no_request_removes_anything` |
| The login leaks | Requests have no `Debug`, errors are codes | `no_error_or_log_has_the_login`, `the_database_and_its_backups_have_no_password_or_token` |
| A redirect takes it elsewhere | None is followed, also not to the same host | `no_redirect_gets_the_login`: 301, 302, 303, 307, 308, for login, GET and POST |
| In another network, a stranger's device has the same address or answers for a name such as `nas.local` | `https` stops it. With `http` it gets the login without a click: accepted | `http_is_refused_for_a_public_address`, `a_home_name_that_becomes_public_gets_nothing` |
| Huge or endless answers | After unpacking: 5 MB for a list, 30 MB for 100 articles, one at a time, 200 MB a day. 30 seconds, 10 pages, 5,000 feeds, 50,000 IDs | `a_bomb_stops_at_the_limit`, `a_page_that_repeats_ends` |
| A feed on the server marks its own articles as read or starred | FreshRSS passes that on. A mark counts only if the server's own lists confirm it | `a_feed_cannot_mark_its_own_articles` |
| Strange IDs, or one that is used again | At most 64 letters, digits and few signs, sent back only as a value in a form. Link and title are compared each time | `ids_with_signs_or_sql_are_left_out`, `an_id_that_is_used_again_marks_nothing_else` |
| HTML and false texts | Article texts and icons are skipped while reading. Names are plain text, cleaned as in OPML | `no_text_of_the_server_is_stored`, `a_name_with_tags_or_direction_marks_is_plain` |
| Feeds inside the network, so that we knock there | Blocked as in an OPML file, without a question | `a_feed_at_home_from_the_server_is_not_asked`, `the_server_is_no_way_in_for_a_feed` |
| A broken, restored or hostile server takes everything away, at once or slowly | Section 4. `[]`, an error page or a cut list changes nothing | `an_empty_server_removes_nothing`, `a_restored_server_takes_no_star`, `a_slow_loss_of_stars_waits_too` |
| Logging in too often locks the account | One try for each sync, none after a refusal | `a_refused_login_is_not_repeated` |

**The server learns** the feeds that you send and their first folder, what you read and save and when, your IP address, and that you use feedstone. Nothing else, and "done" looks like "read".

**Proposed for `docs/security.md`,** only with the owner's approval. Threats and defences:

> | The login of a sync server leaks | Only in the system credential store, locked to the whole address and name. The UI can set or delete it, never read it. Only one fetcher knows it: it asks only below the address that the user confirmed in a native dialog and follows no redirect. `https`, except for a private address after a warning |
> | A sync server is hostile or taken over | It can only change "read" and "saved" and name feeds. Its texts, HTML and icons are never stored or shown. It removes no feed, article or text. More than 20 lost stars, 200 new ones or 100 new feeds in 7 days wait for the user. Answers have limits, and one that is not complete changes nothing |
> | A sync server names addresses in the home network | They count like those of an imported file: blocked until the user allows each one |

Accepted risks:

> - A sync server learns which feeds are sent to it, and what is read and saved, and when. That can include a private address that does not look private.
> - With a sync server over `http` at home, others on that network can read the login. In another network, a stranger's device with the same address or name gets it without a click. The dialog says so.
> - A sync server can mark articles as read or unread, add up to 200 stars and take away up to 20 in 7 days, without a question.
> - A script that already runs in the UI can change marks, also take away every star, and add feeds on the sync server, but remove no feed.

Privacy:

> Reading history leaves this computer only when the user connects a sync server, and goes only there.

## 6. Tasks

Each can be merged alone. **Nothing is visible before Task 7,** because every push to `develop` reaches the installed dev apps. Tests come first and use only local servers; the hostile cases of section 5 belong to the task that builds the defence.

**Migrations:** two, 017 and 018. The plan for topics takes 016, and the AI takes 019. All tables are local only.

**Files:** `crates/core/src/sync/{mod,protocol,run}.rs`, `fetch/server.rs`, `store/sync.rs`; `crates/desktop/src/{secrets,sync}.rs`; `ui/src/settings/Sync.tsx` and the three translation files.

- [x] **Task 1: Try the two servers.** In containers here, with made-up accounts and local feeds. The source of FreshRSS stays closed. Answer all points of "Not verified", record the servers' answers for the tests, write `docs/research/google-reader-servers.md` and correct this plan. **If a server does not tell the marks of a single article, stop: section 4 needs another way for it.**
- [x] **Task 2: Requests and answers.** `protocol.rs`, which like a source touches no network: `Kind { FreshRss, Miniflux }`, `ItemId`, and a function for each request and each answer. A change carries the token in the header and as `T`, for at most 250 articles. The recorded answers are in `crates/core/tests/it/sync/`. A list always says `n`. An ID of digits only is decimal, also with 16 of them. A mark is what follows the user in `user/<any>/state/com.google/...`, never a part of a label, and `Lists` must confirm it. Without `.../reading-list`, which every article has, no mark was told. `pairs` finds which article is meant. A change without a token is an error, and a feed with a login in its address is not added. Articles are found by ID, not by their place in the answer. Tests: `reads_the_answers_of_both_servers`, `a_folder_named_like_a_mark_is_no_mark`, `a_link_that_miniflux_wrote_anew_is_the_same`, `both_forms_of_an_id_are_one` (`-355401917359550817` is `fb115bd6d34a8e9f`), `an_empty_list_in_place_of_an_object_is_an_error`.
- [x] **Task 3: The fetcher with a login,** as in "What exists and what is new": `ServerFetcher::new(address, is_home, account)`, `ask(protocol::Request)`, and `start_sync()`, which allows one more login. It lives as long as the connection to the server, and one is made anew after each change of the name or password. The 200 MB a day are counted in memory, so a start of the app begins anew. Header and `T` go with every `POST`. A 401 is not told apart by its header, whose name differs. Test: `an_old_token_is_renewed_once`. Still open, by hand: a certificate that is trusted in the Keychain, with the steps at the end of `docs/research/google-reader-servers.md`.
- [x] **Task 4: Connect and disconnect, without a screen.** The trait `Secrets { set, get, delete }` in core and its Keychain version in `desktop` exist, from Task 1 of the [plan for the AI](2026-12-29-ai-framework.md). The only way in is `SecretStore::run`, which keeps the order of the calls. The `place` is the whole address, a space and the name. After a failed `set` the old password can be gone too: then nothing is connected, and the user enters it again. Disconnecting first notes in `server` that it is disconnected and then deletes the password with `run`; whoever stores one after waiting looks at that note inside the same `run`. New here: `Question::ConnectServer { address, is_encrypted }`, the commands `connectServer`, `disconnectServer` and `syncStatus`. Migration `server`: the tables `server` (kind, address, name, number of the form of the hashes, whether the list of unread articles was whole, last success, failures, pause) and `server_feed` (its ID there, our feed, its state). Tests use `Secrets` in memory, never a real Keychain: `the_address_of_the_site_finds_freshrss` (after a 404, `/api/greader.php` below it is suggested, and the question shows it whole), `disconnecting_deletes_the_password_and_the_notes`, `without_a_password_nothing_is_asked`. **The kind comes from the answer to the login,** which we need anyway, and nothing before it depends on the kind: `LSID=null` is FreshRSS, an `LSID` that is the same as `SID` is Miniflux, as in both `login.txt`. `read_login` then gives the kind too. Any other answer connects nothing, and the app says that it does not know this server. If a later login shows another kind than the one stored, the sync stops as for a server that was installed anew, but without the choice "Nothing was restored, go on", because the IDs belong to the other program. Another choice stores the new kind and forgets the old IDs. Tests: `the_login_tells_the_kind_of_server`, `an_unknown_kind_is_not_connected`, `another_kind_stops_the_sync`. A refused login is stored with the server, so that nothing is asked until the user acts, also after a restart: `a_refusal_outlives_a_restart`. The question for `http` also says that addresses of Tailscale and of the networks of carriers (100.64/10) count as home: with Tailscale off, a stranger in the provider's network can have that address and get the login.
  - **As built.** `sync/connect.rs` in core holds the whole logic, so that it is tested without the app: `NewLogin` (all checks before the question), `Connections` (`try_login`, `keep`, `disconnect`, `clean_up`, `open`, `status`) and `Session`, which is how the next tasks ask the server. `Session::ask` stores a refusal or another kind by itself, and stops when the user has disconnected or connected again. `desktop/src/sync.rs` has the question and the three commands. The UI has the calls and types, and no screen uses them.
  - **A third table, `server_password`,** is new against the plan. It notes the address and name before a password is stored, and loses them only after it was deleted. Without it a crash, or a Keychain that refuses to delete, would leave a password that nobody finds again. What is left is deleted at the next start, and `syncStatus` says `passwordLeft` until then.
  - **Disconnecting deletes the row in `server`** instead of marking it as disconnected. Whoever stores a password after waiting looks at who was connected last, inside the same `run`: the last yes or disconnect of the user counts.
  - **A new password for the same server:** before it is stored, the server is noted as one without a password, because the old one can be gone when storing fails. What is known of the server stays with the same address and name, also after a move to `https` at the same place. Any other address or name forgets it.
  - **Only the login was refused, or the password could not be read:** both are stored in `stopped`, also a "Don't allow" of macOS, so that macOS asks nothing again by itself. A Keychain that does not work at the moment is not stored.
  - **Played through on paper for Tasks 5 to 7:** `server_feed` has room for a feed there that waits for the user, one of ours that is being sent, one that stays only here or only there, one that is gone there, and two of theirs that are one of ours. It keeps the address as the server writes it, because an ID with another address is another feed. A row outlives our feed, or a removed one would come back. `server` has the choice of the first connection, whether it was restored, another kind that was seen, the place it moved to, the pause, and when the user last let new feeds in. The count of lost stars, and how many changes were given up, belong to 018 with their tables; it can add columns to `server`.
  - **For Task 5:** `there_id` stands once in `server_feed`, so one of theirs is one of ours. If the server follows a redirect and gives two feeds of ours the same ID, the second one needs an end, such as "stays here", or it is sent again and again. **For Task 6:** nothing cascades from `server`, so `forget` in `store/sync.rs` has to delete the tables of 018 too.
  - **For Tasks 5 and 6: whoever writes compares `server.id` inside the transaction that writes,** with that of the `Session` that asked. `Session::ask` looks before the question and after the answer, but the user can disconnect or connect again between that and the write. Test: the user disconnects after the answer and before the write, and nothing is written.
  - **For Task 5:** when two of our feeds become one (`merge_feeds` in `store/address.rs`), their rows in `server_feed` move to the one that stays. Otherwise the server's feed belongs to one that nobody follows, and ours is sent again. A row that only says why the old feed is not there goes when the other one is there.
  - **Nothing syncs by itself before Task 7 has "Try again".** Until then a refusal, also a false one by a page in between, could only be undone by typing the password again.
  - **After a refused delete** the Keychain is left alone for 5 seconds, as after a refused question, so that a script cannot make macOS ask again and again. `disconnectServer` then says `too_soon`, and a later click deletes the password.
  - **Open:** macOS can refuse a password without a question, for example while the computer is only half awake. `SecretError` calls that `Denied` like a refusal by the user, so the sync then waits for the user. A third error would tell them apart; it belongs to the secrets store, which the AI uses too.
  - **For Task 7:** "Try again" with the stored password needs a function that clears `stopped` and gives the server a new `id`. Without a new one, `open` gives the fetcher from before, which remembers the refusal and asks nothing. After another kind was seen, connecting again is no choice: the screen has to ask.
- [x] **Task 5: Feeds.** The first connection, and adding in both directions. Tests: each row of the table "Feeds", `the_first_screen_changes_nothing`, `only_taking_keeps_our_feeds_here`, `a_feed_that_never_answered_is_not_sent`, `an_add_without_an_answer_is_looked_up` (a server loads the feed first, which can take longer than our 30 seconds), `more_than_100_new_feeds_wait`.
  - **As built.** `store/server_feeds.rs` compares the list of the server with `server_feed` and does what follows, all in one transaction that first compares `server.id`. `Connections::open` gives nothing before the choice (`NotChosen`); the first screen uses `open_to_choose`. `sync/run.rs` asks and sends: `Session::compare_feeds`, `choose` and `sync_feeds`. Whether the user follows a feed is never noted but read each time, so what they do between two steps counts. **Nothing calls `sync_feeds` yet:** it is public in core and has its tests, so no warning had to be silenced. Migration 017 has all that was needed.
  - **What a row of `server_feed` means.** With `there_id` the server has it. `there`: also here; without a feed of ours it waits for the user, and with `taken_at` it has their yes and comes with the next list. `sending`: to be sent, or sent and not there yet. `stays`: only here. `gone`: removed there, not answered. `left`: only there, because it was removed here or never let in; this holds also while the server lacks it. A feed of ours without a row is still to be sent.
  - **What is sent** is what an export without private feeds would have: nothing private, at home, with a login or with an address that looks like it has a token, and no folder name that says such an address. Also not another spelling of a private one. It must have answered once, and its last answer must have been a good one: a name that leads home now would otherwise go out after a later error of another kind. The part after `#` is cut off, because no site ever gets it and it can be a token.
  - **One of ours that does not arrive** waits 1 hour, then twice as long each time, a day at most. After 14 times it stays only here, and the user can be told (`notTaken`). An `OK` of the server is no proof, and an error no refusal: only the list counts. One sync sends 50 feeds at most, for 5 minutes at most, and stops sending after 3 without an answer in time.
  - **The server calls a feed by another address, after a redirect.** Then a new one of theirs is ours if ours was sent within the last day, or no list was seen since then, both have the same title, and the site is that of ours or the one to which ours leads. `www.` makes no other site, and on a host that many people share, such as GitHub, the owner in the path must be the same too. If the server said no to ours (400 to 499 without 401, 408 and 429), nothing is looked for. The first choice finds feeds the same way, so its screen counts them as shared. This rule is new against the plan.
  - **When two could be meant, neither is taken.** The match counts only if one of ours and one of theirs fit, also among those that have their place already. Otherwise both feeds are here, and `serverFeeds` names them in `maybeSame`. The price: if each side has a different feed of one site with the same title, and only that one, the first choice takes them for one, without a word.
  - **A server that changes an address (owner to confirm).** FreshRSS writes the new address when a feed answers 301, and keeps the ID. So the same ID with another address is the same feed when the title fits and the site is the same, or the one to which our own fetch was led. A server that was restored gives old IDs to other feeds, also of the same site with the same title. So this counts only if nothing in the list looks like that: every changed ID fits, no new address was known before, no old one is in the list, and a later ID still stands for the same feed. The last is needed because a backup from before a feed lacks all later ones too. **What it costs:** if the newest feed there changes its address, it counts as another one. Then the old one is in "No longer on the server", and `maybeSame` names both. **What it cannot see:** an old ID that now means another feed of the same site with the same title, while all else looks as before. That takes somebody who changes the address by hand, or a server that was installed anew and filled again in the same order with one feed exchanged. No answer of the server tells this from a real move. Of a feed that was refused here no title is known, so there the site is enough. **A feed that was removed or refused here, or still waits,** and whose ID has an address for which this does not hold, goes to `waiting`: it can be the same feed or another, so only a yes brings it.
  - **An empty list, and one with a feed that cannot be read, says nothing about a single feed that is missing.** After removing the very last feed on the server, the app therefore does not say "No longer on the server".
  - **A server that lost most of its feeds at once.** When all of at least 2 feeds are missing, also when the list is empty, or 10 or more and over half, nobody removed them one by one. Then the sync takes and sends nothing, sets `was_restored`, and ends with `NotChosen`, so `needsChoice` is true and the first screen comes. "Bring both together" sends ours again. Somebody who really removed so many there gets that screen too, and answers with "Only take from the server".
  - **What was removed here stays removed**, whatever the server says later: also if it was removed before a sync saw it there, while the server lacked it, or on both sides, and after each new choice for the same connection. Nobody can tell a feed that is added there again from one that was only missing. Following it here brings it back. A feed that the server lists under another ID and another address after that counts as new. Nothing tells the user that a feed is only there because of this.
  - **"Only take from the server" also holds for a feed that was removed before the choice** and that Undo brings back: it stays only here. Following it anew sends it.
  - **The category for feeds without one (owner, 2026-12-29).** A feed that the server has only there stands here without a folder. Only its name tells it: see `docs/research/google-reader-servers.md`. On Miniflux that is "All", in every language, and once the user renamed it there it is an ordinary folder. On FreshRSS it is "Uncategorized" in the language that the user has there, and cannot be renamed; we know the name in all 34 languages of version 1.31.1, and in a new one it is an ordinary folder. If the list has two such names, both are folders. The price: a category that the user made with exactly that name is no folder here either. Folders of the user here keep their feeds, whatever their name.
  - **Miniflux puts a feed that is sent without a category into the first one by name.** So a feed without a folder here is sent with "All" there, if the server has that category, and comes to another computer without a folder. `tag/list` tells it, one more question before a sync sends something: the list of feeds does not show an "All" without feeds. When it was renamed, no category is named, so none is made, and the server chooses: then another computer can get the feed in a folder. FreshRSS needs none of this.
  - **For Task 7, what the commands answer.** All of them reject with `not_connected` when the screen is out of date: ask `syncStatus` again.
    - `syncStatus` has `needsChoice`: show the first screen. It is also true after another kind of server was seen.
    - `compareServer` asks the server and changes nothing. `here`, `there`, `shared` and `new` are the counts, `toSend` the list to show. `unanswered` go later, once they answer; `leftOut` never go. `waits` means that the user first has to do what `syncStatus` says.
    - What waited once comes only with a yes of its own: neither an answer to another feed, nor the end of the 7 days, nor a list without it lets it in. Of those that waited and are not in the list, the newest 5,000 are kept. Either answer begins the count of 100 again.
    - `chooseFirstSync(connection, choice, seen)` takes in the feeds of the server at once. Ours go with the first sync, so start one after it. `waiting` above 0: more came since the screen was made, and all of them wait.
    - `serverFeeds` has five lists: `gone` ("No longer on the server"), `waiting`, `knownPrivate` ("it is on the server too, and can only be removed there"; it can also have come from there), `notTaken` and `maybeSame`. It asks nobody. For `maybeSame` the screen can say "These two may be the same feed", with "Remove" on each. `notTaken` has no "Try again" yet: only removing and following it anew sends it again. No list names feeds that wait because they do not answer; `unanswered` is only on the first screen.
    - `answerGoneFeeds(connection, ids, remove)` is "Remove here too" or "Keep". `restoreFeed` undoes the first and brings the question back. `answerNewFeeds(connection, ids, letIn)`: those let in come with the next sync, so start one. Both give the number of feeds for which the answer still counted.
    - Of a feed that waits, only the host is known, because 017 has no column for names, and an address can hold a token. If the screen should show names, 018 can add one.
    - `sync_feeds` wants `start_sync` before it, once for the whole sync. After it, call `Backend::wrote` and `fetch_new` when `taken.added` is above 0, as `choose_first_sync` in `desktop/src/sync.rs` does. `FeedSync::is_more_to_send`: another sync can go on right away.
  - **For Task 6:** `brings_marks` is 1 for our feeds that are sent: when the server has such a feed (`there_id`), what is read and saved in it goes to the list of changes, and the column goes back to 0. A choice deletes all rows of `server_feed` and writes new ones (`choose` in `store/server_feeds.rs`), so the rows of 018 that hang on them need the same end. After `was_restored`, set by Task 6, `needsChoice` is true and `choose` works as after another kind; "Nothing was restored" needs a function of its own. Task 5 sets `was_restored` too, when most feeds are missing at once, so that function must also take the feeds that are missing as removed there, or the next sync asks again. Its own check, by the newest articles, sees what the list of feeds cannot: a restored server whose feeds are all the same. Two rows can have the same feed of ours. A list is only taken from the program that is stored (`kind`), so compare that too, beside `server.id`.
  - **`github.com` is not in the list of hosts that many people share** (`SHARED_HOSTS`), so the comparison here names it itself.
  - **Left as it is:** two feeds there that differ only after the `#` are one here. The commands trust the UI, so a script in it could choose without the user; Task 7 decides whether the choice gets a native question, as removing a private address has.
  - **After the recheck (in the branch of Task 6).** The feed that the user follows at exactly the address there goes before the one that is noted, so following the right one by hand repairs a wrong match by title. `compareServer` and `serverFeeds` have `byTitle`: ours that were taken for one of theirs only by title and site, without our own fetch leading there. The title there is noted too (`there_title`, in the migration of Task 6). A feed that has the same title there as before is the same when its address changes, also when the user gave it that title there.
  - **Limits that stay, from the recheck:**
    - One changed feed that does not fit stops the exception "a server that changes an address" for all in that list. Two that move at once, one of them to a domain that we do not know, both come a second time. This is on purpose, against restored servers.
    - The newest feed there comes a second time when it moves, also one that is the newest only because later ones were removed since the last sync. `maybeSame` names the pair.
    - The first screen stays when a server that seemed to have lost most feeds heals by itself. The sync waits for an answer, and nothing is lost.
    - "Keep" for a feed that is no longer on the server is forgotten by a new choice: "Bring both together" sends that feed too, and the number to send includes it.
  - **From the review of Task 4:** `a_client_for_https_asks_nothing_without_it` notices when `https_only` goes, and connecting ends the pause of a refused delete.
- [ ] **Task 6: Read and saved.** Migration `server_item`: the tables `server_item` (ID there, its feed, two hashes and the date, what the server said last and for which of our items, whether it is gone), which holds no match: `pairs` finds them anew in each sync, from all known articles of a feed that are not gone; the number of the form of the hashes is in `server`, from Task 4; and `server_change` (our item, mark, wanted, number, time). The list is written in the same transaction as the mark, in `mark_read`, `set_done`, `set_saved`, `done_all` and `undo_done_all`; what comes from the server has functions of its own. Tests: each row of "The hard cases", such as `a_story_that_splits_takes_no_star_from_the_server`, `saved_again_after_a_lost_answer_stays_saved`, `two_computers_come_to_rest`; `a_click_during_a_sync_is_kept` (look at the list again in the transaction that takes the server's mark), `one_bad_article_holds_up_no_other`, `an_undo_before_the_sync_sends_nothing`, `the_last_star_of_a_story_counts`, `undo_of_a_lost_star_reaches_the_server`, `a_match_ends_when_a_second_article_fits`, `a_mark_of_ours_is_judged_in_the_next_sync`. **Open, try it first in a container:** does FreshRSS leave feeds that the user hides from the main stream out of `reading-list`? Then their unread articles are missing in the list of unread ones, and a "read" that such a feed wrote itself would be confirmed. If it is so, their new articles are in no list but that of the stars, so `Lists` needs another request for them, or "read" of such feeds is not taken from the server. Decide that before building on `Lists`.
  - **Not finished.** The code is there, but `whatever_happens_the_last_click_counts` fails with seed 8: see "Two computers" below. Not done either: speed, `simplify`, the whole suites, clippy.
  - **Answered, tried with FreshRSS 1.31.1:** yes, a feed that is shown only in its own place is missing in `reading-list` and in the list of unread articles, but its stars are in the list of stars. `frss:priority` in the list of feeds tells it (`is_aside`). "Read" of such an article is not taken from the server unless the newest list names it; stars are. The same holds when FreshRSS does not say the place. What is read here in such a feed reaches the server only for articles whose ID we know, which are mostly the starred ones; one more request for each such feed would change that (owner to decide). A feed that is not shown at all is missing in the list of feeds too, so it looks removed there. See the [research](../../research/google-reader-servers.md).
  - **The migration has the number 018 for now,** in one place, `migrations.rs`. The coordinator decides the final one before the merge. It also has `there_title`.
  - **Against the plan:** `server_change` belongs to an article, not to an item, and has `wanted` and `sent` instead of a number. Titles are compared without upper and lower case, because a saved article keeps its old text and only `item.title_key` follows the feed.
  - **Two computers, open bug:** both click the same mark in opposite ways, and each sends before it saw its own change confirmed. Then each takes the other's for a failure of its own and sends again, once a day, until 90 days are over.
- [ ] **Task 7: Settings and rhythm.** All that section 4 shows, with "No longer on the server" on the Feeds screen. **The stable app hides all of it until Apple signs it** (`Channel::Stable`). Tests in both layouts and three languages: `stable_has_no_sync`, `the_password_field_is_emptied`, `a_pause_is_a_day_at_most`, `a_sync_and_a_refresh_do_not_block_each_other`, `settings_says_when_read_cannot_arrive` (the list of unread articles was not whole; Task 6 notes that in `server`, and `Lists` gets a function that tells it). Only one sync runs at a time, because each may log in once: `two_syncs_at_once_log_in_once`. After each failed login the wait gets longer, whatever the reason: `failed_logins_wait_longer_each_time`. After a refusal the screen offers "Try again" with the stored password, beside typing a new one, because the page of somebody in between, such as a firewall or a stranger's device with the same address, can look like a refusal: `try_again_needs_no_password`.
- [ ] **Task 8: The whole.** Two weeks of made-up days with each server, two copies of the app and a failing network: at the end the last change that reached the server is on all sides, and each lost star has its Undo. Measure the first sync with 300 feeds, and correct the limits, which are estimates until then. Update the design, glossary ("Sync server"), decisions, roadmap, and `docs/security.md` with the approved text.

## 7. Questions for the owner

"Yes" accepts the recommendation with its price.

1. **Shall feedstone go on fetching the feeds itself, and share only feeds, read and saved with the server?** *Recommended: yes.* The server then never writes what you read. The price: an article that has left its feed is not shown here, also with a star there, and sites are asked by both.
2. **Shall the first version be small: one server, FreshRSS or Miniflux, and no feed or folder is ever removed there?** *Recommended: yes.* A feed that was removed there stays here until you confirm. The price: you remove, move and rename feeds on both sides by hand.
3. **Shall an article that you read elsewhere stay on Home, marked as read, until it is done?** *Recommended: yes.* The price: what you finished on the phone or on another Mac waits here for "done".
4. **May the server take away up to 20 stars in 7 days without asking?** *Recommended: yes*, with Undo for 30 days. Otherwise each star taken away on the phone needs an answer here. The price: its pictures may be gone by then.
5. **Shall "Bring both together" send all feeds that are not private or at home, and what you have read and saved in them, after showing you the list of feeds?** *Recommended: yes.* The price: whoever runs the server knows all that from then on, also an address with a secret that neither we nor you noticed.
6. **Shall `http` be allowed for a server at home, after a warning?** *Recommended: yes*, because many have no certificate. The price: others in your network can read the login, and in another network a stranger's device can get it without a click.
7. **Do you approve the text for `docs/security.md` in section 5?** *Recommended: yes.* The price: a login in the Keychain, and a script that already runs in the UI could change all marks on the server.
8. **Shall the stable app hide the sync until Apple signs the apps?** *Recommended: yes.* The price: until then only the dev app has it, and macOS may ask there for the Keychain after each update.
