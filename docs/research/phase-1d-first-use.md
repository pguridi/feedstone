# Daily use: results

Tried on 2026-12-28, on an Apple Silicon Mac with macOS 26.5, with new data folders. The app was the packaged local build of 51a1109, with Tasks 1 to 7.

**Result: feedstone can run all day.** Hidden for an hour it used 0.3 % of one processor core, and its loop was never more than 0.3 s late. Of twelve podcasts, eleven give their sound now, after one bug was fixed. **One cannot be added: The Daily**, because its feed is larger than the limit.

Nobody has heard an episode of this version yet, and nobody has seen it start at a real login. That needs the owner at the Mac.

## Podcasts

Core read each feed and then its newest episode, in the way that WebKit asks: two bytes, the start, the index of an M4A, and a jump to the middle. No sound was played and nothing was kept, so this shows that the bytes arrive, and not that WebKit plays them.

| Podcast | Host of the sound | Redirects | Result |
|---|---|---|---|
| NerdCast, in Portuguese | Megaphone, after pdst.fm | 2 | Good |
| Entiende Tu Mente, in Spanish | Acast | 1 | Good |
| En busca de la felicidad, in Spanish | Spotify (anchor.fm), an M4A | 1 | Good. The index is at the end and arrived whole, 48 KB |
| Darknet Diaries Deutsch | Podigee | 1 | Good |
| Planet Money | Simplecast, after Swap, Spotify and Podtrac | 4 | Good |
| Global News Podcast | BBC, through Triton | 3 | Good, over `http` only |
| The Changelog | its own, after OP3 and Podscribe | 2 | Good |
| Hacker Public Radio | its own mirrors | 1 | Good. Once the first part took 13 s instead of 3 s |
| Vozes do Rádio, in Portuguese | a university, after Blubrry | 1 | Good |
| Buzzcast | Buzzsprout, after OP3 and Podtrac | 3 | Good |
| Radio Ambulante, in Spanish | Omny, through Triton | 3 | **Failed, fixed.** Good now |
| The Daily | Simplecast, after four counters | 5 | **Cannot be added.** Its feed has 20.8 MB, and the limit is 10 MB. As a trial with a higher limit, its sound was good |

- **Radio Ambulante:** its feed names the web page of a player inside the entry of the file, and the library `feed-rs` took that page for the sound. All podcasts on Omny are written that way. The player is now left out before the feed is read.
- **The Daily:** the limit is a defence, so the owner decides. With 40 MB as a trial, the feed was read with its newest 500 episodes, in 0.2 s of processor time and with at most 67 MB of memory.
- Every server sent parts of a file. The first part took 2 to 5 s, with all counters, and a jump 0.3 to 4 s. Several podcasts were read at the same time, so alone it may be faster.
- One address in Apple's directory answered 404. Another entry for the same podcast worked.

## Feeds of 30 MB

Measured on 2026-12-28 with the release build on a busy Mac, from a server on the same Mac: the highest footprint of the process, in MB. Six feeds is as many as a refresh asks at a time.

| Feed | One of 30 MB | Six of 10 MB, the old limit | Six of 30 MB at once | Six of 30 MB, read one at a time |
|---|---|---|---|---|
| An ordinary podcast | 90 | 226 | 552 | 456 |
| One entry with all of it, `<p>a` again and again | 411 | 586 | 1,430 | 1,478 |
| Characters of an old encoding that become three times as long | 494 | 1,009 | 2,791 | 1,114 |
| 500 entries full of `<b>a</b>c` | 240 | 874 | 1,418 | 611 |
| JSON, 500 entries full of `<p>a` | 244 | 799 | 1,212 | 489 |

- **Processor:** at most 7.3 s for one feed, and 0.5 s for the podcast. 18 other kinds, such as millions of empty entries or unknown elements, took less memory than the worst of these.
- **Much of it is not in use.** macOS keeps large pieces of memory that a program gave back. Without that (`MallocLargeCache=0`) the last column is 270, 338, 742, not measured and 287.
- **It also grows that way:** each full read of a changed feed of 30 MB left about 29 MB more, up to 635 MB after 20, while the program itself used 3 MB. With 9.9 MB it was 10 MB each time, so this is not new. A feed that did not change is not read. After 20 s without work it had given back a part once, and nothing in other runs.
- **Time:** a feed must arrive within 30 s. The server of The Daily does not compress, so its 20.8 MB need a line of about 6 Mbit/s, and 30 MB need 8. It sends an `ETag`, so it is loaded only after a change.

## One hour without a window

The app started with `--hidden`, with 120 feeds from a server on the same Mac, each due every 15 minutes, so about 8 at each look. Half of them had 3 new articles each time. The Mac was on mains power and other programs were building and testing meanwhile.

| Minute | Processor time so far | Memory (footprint) | Resident |
|---|---|---|---|
| 0 | 0.1 s | 16 MB | 82 MB |
| 5 | 1.6 s | 24 MB | 88 MB |
| 10 | 3.2 s | 23 MB | 66 MB |
| 15 | 6.1 s | 18 MB | 83 MB |
| 20 | 6.7 s | 19 MB | 84 MB |
| 25 | 7.2 s | 23 MB | 79 MB |
| 30 | 7.8 s | 21 MB | 80 MB |
| 35 | 8.2 s | 19 MB | 81 MB |
| 40 | 8.5 s | 21 MB | 81 MB |
| 45 | 8.9 s | 18 MB | 77 MB |
| 50 | 9.4 s | 20 MB | 81 MB |
| 55 | 9.9 s | 20 MB | 81 MB |
| 60 | 10.4 s | 26 MB | 75 MB |

- **Processor:** 10.4 s in the hour, which is 0.3 %. The first 15 minutes stored 7,200 articles. After that it was 0.16 %.
- **Memory** went up and down and did not grow with the refreshes.
- **The loop** looked 60 times. From the last answer of one look to the first request of the next one, less the 60 s of the pause, it took 0.07 s in the middle and 0.26 s at most. That includes saving the last articles.
- 473 requests, none failed. The library had 7,731 articles at the end, and SQLite found nothing wrong with it.
- The app had no window, and made no file for opening at login. It ended when it was asked to, and nothing of it was left.

**App Nap:** nothing in this hour looks like it. On battery it was not tried, because the Mac was charging.

## A library of 100,000 articles

Made with the code of version 10: 300 feeds, 100,200 articles, 782 MB. The release build took it to version 11 in **2.1 s**, twice, with the backup. Nothing was left to do in the background after it. The integrity check of SQLite found nothing, and all feeds are read in full once. The file was in memory already, so after a restart of the Mac the backup takes as long as the disk needs. Until then the backup needs as much free space as the library.

## Open items of the plan

| What | Now |
|---|---|
| A line below 140 kbit/s plays nothing | No host was so slow. Left |
| MP3 that begins with zeros, MP4 without `ftyp`, AAC after an ID3 tag | No episode was like that. Left |
| `Retry-After` is ignored | Only anchor.fm sent it, with 0 seconds. Left |
| A server that is slow to begin is asked twice, so counters count twice | Seen once, probably, at Hacker Public Radio, and it helped: the second try came to a faster mirror. Left |
| On a silent server a jump can wait for a minute | Not seen. Left |
| A long read sometimes uses one of its two requests | Loading was fast enough. Left |
| An old read waits while newer ones come | Only a real player can show it. Left |
| Hacker News is asked for points at each refresh | **Twice as much as the plan thought.** Its last posts were 23 minutes apart, so it is due every 15 minutes: up to 96 times about 31 requests, some 3,000 a day, also without a window. The owner decides whether points are asked only while the window is shown |

## Left

- The steps for the owner: sound, media keys, headphones, sleep, full screen, a video with Space and P, and a real login.
- The new text for `docs/security.md`, which waits for the owner.
- The limit for feeds, and the points of Hacker News. Decided since: 30 MB, and one request for all points. See `docs/decisions.md`.
