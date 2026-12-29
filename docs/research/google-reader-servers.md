# FreshRSS and Miniflux through the Google Reader API

Tried on 2026-12-29 for Task 1 of the [sync plan](../superpowers/plans/2026-12-29-google-reader-sync.md), in containers on this Mac, with made-up accounts and feeds. The source of FreshRSS stayed closed: what is here comes from its public pages, its answers and the settings file that it wrote.

**Versions:** FreshRSS 1.31.1 with SQLite (`freshrss/freshrss:1.31.1`, `sha256:53369190b19f`), Miniflux 2.3.7 (`miniflux/miniflux:2.3.7`, `sha256:7dee4a95e5b8`) with PostgreSQL 18.7.

**Result:** both servers tell the marks of a single article, so section 4 of the plan holds. Three things there needed a correction: how links are compared, how titles are compared, and what counts as the answer to a change.

The answers are in `crates/core/tests/it/sync/{freshrss,miniflux}/`. The tokens in them are zeros, and the hosts are `site.example` and `reader.example`; the rest is as it came.

## The five open points

All paths are below `/reader/api/0/`. "T" is the token as a value in the form.

**1. Does FreshRSS give single articles by ID? Yes.** Sent: `POST stream/items/contents` with `output=json`, `i=1798555622655223`, `i=1798555622655222`. Back: 200 with both articles, their link, title, text, feed and marks. The long form of an ID works too. `GET` gives 400, and in Miniflux `[]`.

**2. Does that answer say what is read and starred? Yes, on both.** Sent: `POST edit-tag` with `i`, `a=user/-/state/com.google/read` and `a=user/-/state/com.google/starred`. Back: `OK`. The same article then has both in `categories`, and loses them after `r=` with the same values. An unread article has no mark for it. FreshRSS writes `user/-/state/...`, Miniflux `user/1/state/...` with the number of the user.

**3. Does a changed text make an article unread?**

| | Text and title | Mark "read" |
|---|---|---|
| Miniflux | replaced | stays |
| FreshRSS, as installed | replaced | stays |
| FreshRSS with `mark_updated_article_unread` | replaced | **taken away**; a star stays |

The user can turn that setting on, so the plan must go on expecting it. The ID stays the same in all three.

**4. How long does a token last, and what happens when a feed is added twice?** On both servers each login gives the same token, also after a restart, and it stops with 401 when the API password changes. No end by time was seen, but the trial took minutes, not days. In both, the token for the header and the one for `T` belong together; FreshRSS adds 17 `Z` to the second.

| Adding a feed | FreshRSS | Miniflux |
|---|---|---|
| `subscription/edit`, new | 200 `OK` | 200 `OK` |
| the same, known already | 400 `Bad Request!` | 400 `This feed already exists.` |
| the same, dead address | 400 `Bad Request!` | 500 with the reason |
| `subscription/quickadd`, known already | **200**, `numResults` 0, `Already subscribed!` | 400 `This feed already exists.` |

Neither makes a second feed or changes the name or folder of the first. So only the list of feeds tells whether a feed is there. A failed try left its new folder behind, empty, on both.

**5. Does our TLS library accept a certificate that the user trusts in macOS? By its documentation yes; not tried.** `reqwest` 0.13 uses `rustls-platform-verifier` 0.7.1 here, which asks `Security.framework` and names "keychain certificates" and "full (dis)trust decisions" for macOS. To try it, a certificate must be trusted in the Keychain, and macOS asks for that in a dialog. This is left for a person.

## Differences that matter

| | FreshRSS | Miniflux |
|---|---|---|
| Address | ends in `/api/greader.php`; the address of the site alone gives 404 | the address of the site |
| Name and password | name, and the API password | a name and password of its own, set under Integrations |
| Checks for a change | the header, then `T`; an empty or missing `T` passes, a wrong one does not | only `T`; the header is ignored |
| Checks for `stream/items/contents` | only the header | only `T` |
| Answer to the login | `LSID=null` | `LSID` is the same as `SID` |
| Refused | 401, `Google-Bad-Token: true` | 401, `X-Reader-Google-Bad-Token: true` |
| Unknown call | 400 | 200 with `[]` |
| Unknown stream | 200 **with all articles** | 400 |
| List without `n` | 20 IDs | 10,000 |
| Most IDs in a list | more than 10,000 when asked (10,050 came) | 10,000 |
| Next page | `c` is an ID | `c` is a count, so a change in between moves it |
| Order of a list | when the server got it | date of the article |
| IDs of articles | time in microseconds, 16 digits | 1, 2, 3 ... |
| `add` and `remove` of the same mark | `OK` | 400 |
| Strange ID (`abc!`) | left out | 400 for the whole request |

Header and `T` together work for every call on both.

**The same on both:**

- `stream/items/contents` leaves out IDs that it does not have, gives doubles once, and does not keep the order asked. With only unknown IDs, `items` is empty.
- `edit-tag` says `OK` also for an ID that does not exist. **`OK` is no proof.**
- When a feed is removed, its articles go, **also the starred ones**. Added again, the feed and its articles get new IDs.
- 12 wrong passwords in a row locked nothing.

## Surprises

**Miniflux writes links anew.** It takes tracking parameters out, and then writes the whole query again: sorted by name, a space as `+`, `flag` as `flag=`. Without a tracking parameter the link stays as it was.

| In the feed | From Miniflux |
|---|---|
| `?z=1&a=2` | the same |
| `?z=1&a=2&utm_medium=q` | `?a=2&z=1` |
| `?q=a%20b&z=%7Ex&utm_medium=q` | `?q=a+b&z=~x` |
| `?flag&z=&utm_medium=q` | `?flag=&z=` |
| `?x=1;y=2&utm_medium=q` | nothing is left of the query |

It took out `utm_*`, `fbclid`, `gclid`, `mc_cid`, `mc_eid`, `_hsenc`, `mtm_campaign`, `mtm_source`, `srsltid` and `vero_id`. Our `without_tracking` does not know the last four. It kept `igshid`, `gad_source`, `pk_campaign`, `ref`, `ref_src`, `source`, `at_medium` and `cmp`. FreshRSS changes only the encoding of single characters, and `%7E` to `~`.

**FreshRSS changes titles.** `&`, `<` and `>` become the wide `＆`, `＜` and `＞`, and in names of feeds also `"` becomes `＂` and `/` becomes `／`. Names of folders stay as sent. Miniflux gives plain characters, also `<b>` in a title. Both leave tags in names of folders, and signs for the direction of text in titles.

**On FreshRSS a feed can mark its own articles.** It writes the categories of an entry into `categories`, behind its own marks and without a sign that they come from the feed. An entry with `<category>user/-/state/com.google/starred</category>` then looks exactly like one with a star. The same goes for `.../read`, for `user/1/...`, and for `term` in Atom. A `scheme` or `domain` is left out, so that split in two it is only `starred`. Miniflux leaves out the categories of a feed.

The lists of IDs are right on both: `s=.../starred`, and `s=.../reading-list` with `xt=.../read`, have only what the user marked. In the article itself there is no safe sign. `it` and `xt` change nothing in `stream/items/contents`. The samples are `items-forged.json` and `ids-forged-*.json`, where `/m/5`, `/m/9` and `/m/3` were starred by hand, and `/m/5` and `/m/1` read.

**Titles differ in more than the wide characters.** In the feeds `titles.xml` and `words.xml`, with the answers in `items-titles.json`:

| In the feed | FreshRSS | Miniflux |
|---|---|---|
| RSS, `&#8217;` encoded twice or in CDATA | stays `＆#8217;` | `’` |
| Atom, `type="html"` with `<em>` and `&#8217;` | without tags, `’` | with tags, `&#8217;` |
| Atom, `type="xhtml"` with `<b>` | without tags | with tags |
| no title, or an empty one | the text, cut after 75 characters, with `…` | the text, cut after 100, with `…` |
| 600 or 999 characters | whole | whole |
| no date | when it was loaded | when it was loaded |
| the title is corrected later | corrected | corrected |
| the date is moved later | moved | **stays** |

**FreshRSS asks no address at home** unless it is in `INTERNAL_HOST_ALLOWLIST`: adding such a feed gives 400.

**Miniflux answers 401 when a form has more than 10,000 values** (9,998 IDs, `T` and `output`). That looks like a refused login. Our groups of 100 and 250 are far below.

**FreshRSS keeps fewer articles than we thought.** Its settings after the installation say 3 months, at most 200 for each feed, at least 50, never a starred one, but unread ones too. In the trial nothing was deleted, not even after a feed shrank from 10,050 articles to 5, so when it cleans up is not known.

**FreshRSS asks GitHub** for its own news feed when it is installed.

## Numbers

On this Mac, so only the sizes count.

| | FreshRSS | Miniflux |
|---|---|---|
| Add a feed with 10,050 articles | 9.3 s | 6.4 s |
| 10,000 IDs | 270 KB, 8 ms | 139 KB, 15 ms |
| 100 articles with one line of text | 59 KB | 71 KB |
| 250 articles marked at once | 4 ms | 6 ms |

A server answers only after it has loaded the new feed. Both compress their answers with gzip when asked.

## Not tried

A certificate that the user trusts, a token after days, FreshRSS with another database or behind a login of the web server, and when FreshRSS cleans up.
