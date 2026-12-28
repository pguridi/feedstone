# First use with all sources: results

Tried on 2026-12-28, on an Apple Silicon Mac, with new data folders and the real network.

**Result: one thing broke normal use, and it is fixed.** Posts of Mastodon and Bluesky have no title, so their lists showed rows with only a site and a date. They now show the first words of the post.

The screen of the Mac was locked. The UI ran in a headless Chromium that called the real commands in Rust, in a release build. Nobody has used the real window of this version by hand yet.

## An older library

A library of version 7, made with the last build before migration 008 from 20 real feeds, was opened with this version.

- Migrations 008 to 010 and the backup took 33 ms. The work in the background after it took 151 ms, in 37 steps of at most 20 ms.
- Feeds, subscriptions, articles, states, tags and picks are the same. The only differences come from three stories that are now one article each.
- 950 articles, 7.7 MB before and 9.6 MB after. The integrity check of SQLite found nothing.
- Two backups are left: the one just made and the highest other one.

## One of each source

| Source | Result |
|---|---|
| Podcast, found by name | 99% Invisible, 100 episodes |
| Bluesky, Mastodon | 9 and 20 posts |
| GitHub releases | 10 releases of Rust, without a date of publication, because that feed has only the date of the last change |
| Substack, Medium | 20 and 10 articles |
| Hacker News | 30 stories with points and discussion. Adding it took 7.7 s, because of the points |
| arXiv | Added, but its feed was empty that day, so **no article of arXiv was read** |
| Spanish | elDiario.es, El País, Genbeta |
| Portuguese | Nexo Jornal |

Not added: publico.pt answers our reader with 403. The home pages of BBC Mundo, G1 and Folha name no feed, so their feed has to be pasted. YouTube was not asked, because it is paused.

All 48 starter feeds answered, over https, with a post from the last 60 days.

## A file from another reader

A public export with 60 feeds in folders was imported and used.

- The import took 2 ms, and the folders stood in the sidebar at once.
- 39 of the 60 feeds work. The file is old, and the other 21 fail for reasons of their own: not found, no longer a feed, refused, or no answer. Each says so in the list.
- Reading a folder, opening an article, "Mark all as done" for 136 articles, and Undo with Z work. The message leaves after Undo.
- Search took 15 to 20 ms with 2,284 articles, and finds "Montréal" without its accent.
- The export has the same folders, order and names. Four addresses are now https, because their site redirects there.
- Eight public files, of 3 to 997 feeds, came back the same from an import and an export, without the network.

With three topics in two languages, the first articles were there after 2.3 s.

## What is left

Worth doing first:

- **An import with dead sites was slow to check. Changed on 2026-12-28.** Ten feeds were done after 3 s, but then the count stood still for 30 s, because a round waited for sites that never answer. All 60 took about two minutes. There are no rounds any more: the next feed starts as soon as one ends. Measured with local servers at a tenth of the real times, and given here in real times:

  | Feeds | Dead | All checked, before | Now | Longest standstill now |
  |---|---|---|---|---|
  | 60 | 6 | 152 s | 56 s | 12 s |
  | 300 | 12 | 418 s | 114 s | 10 s |
  | 300 | 60 | 768 s | 344 s | 20 s |

  Before, the count stood still for up to 29 s. A feed that becomes due during an import of dead sites waited up to 57 s, and now 27 s. This was not tried again with the real feeds.
- **Look at it on an unlocked screen:** the real window, scrolling, animations, the two native questions, and an export into Documents.
- Read an article of arXiv on a weekday.

Smaller:

- Sites whose home page names no feed get "no feed found", also well-known ones such as BBC Mundo.
- A quoted post on Bluesky ends in "[contains quote post or other embedded content]". That text is in Bluesky's feed.

## Measurements

| | 1b, five feeds | 1c |
|---|---|---|
| Start until the first content | 233 to 237 ms, a test program with a window | 316 ms with 60 feeds, with the start of the headless browser |
| Opening the library | not measured | 5 to 12 ms |
| Memory of the process | 101 MB, with a window | 20 MB, and 34 MB after a refresh of 12 feeds, without a window |
| Footprint of the process | 25 MB, with a window | 5 MB, and 12 MB after that refresh |
| Database | not measured | 14.4 MB for 2,284 articles of 60 feeds |
| Program | app of 24 MB | program alone 29.5 MB |

**The first four rows cannot be compared directly.** 1b measured a test program with a window and WebKit, not the packaged app. Here there was no window, so the memory of WebKit and the start of the real app are still to be measured. The program was built here without packaging, so its size says little about the app.
