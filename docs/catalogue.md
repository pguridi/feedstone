# The catalogue

The feeds that come with the app, by topic, in English, Spanish and Portuguese, for the first run, for browsing and for suggestions. The data is `crates/core/src/starter/catalogue.json`, one feed on each line. The topics are in `docs/taxonomy.md`. Discover shows it: `ui/src/discover/`. The first run offers a part of it: `ui/src/starter/`.

## What the file says about a feed

`crates/core/src/catalogue.rs` has every field and value. These rules are not in the code:

- The description is one line in our own words, in the three languages. No text or picture is copied from a site.
- The country is that of the publisher. It is empty when the feed belongs to none or it is not clear.
- About two feeds for each first-level topic and language are offered on the first run, at most four. One of them posts daily where the catalogue has such a feed: what is older than 7 days is no news, so Home would begin almost empty.

## How a feed gets in

- **Quality and activity before size.** 400 to 600 feeds, and at least a third in Spanish and Portuguese together. To add one when the file is full, take a weaker one out.
- **It works in feedstone.** It answers over https to the app's own fetcher, its articles can be read, and it posted within the time that its rhythm allows. No login.
- **Its texts were read**, and the topics come from them and not from its name.
- **News is balanced** between left, middle and right, between countries, and with public broadcasters. The file names no lean. A change here is for the owner to see.
- **Its address is the one that its site names**, if both have the same feed: whoever pastes the address of the site gets that one, and Discover then knows it. The feeds of the short lists that came before the catalogue keep their address, which a test holds: whoever follows them would otherwise have them twice.
- **`also` has other addresses of the same feed**, so that Discover knows whoever follows it through one. The only sign that counts is that the site itself redirects that address to the one of the catalogue, over https all the way. An address on a host that many share, such as megaphone.fm, does not get in: somebody else can get it. One on another host than the feed is a decision, and a test names them. The same title, site or articles prove nothing: it may be a section, a language or a podcast that has the same articles today.
- **Never:** hate, conspiracy, gambling, adult content, miracle cures, content farms, or mainly advertising. YouTube is paused.

## Sources and licences

Nearly all feeds were found by hand. Two public lists helped, and `origin` marks the feeds that they have too:

| List | Licence |
|---|---|
| [awesome-rss-feeds](https://github.com/plenaryapp/awesome-rss-feeds) | CC0-1.0 |
| [awesome-tech-rss](https://github.com/tuan3w/awesome-tech-rss) | CC0-1.0 |

Hacker News is read through hnrss.org, a service of others, although the app has a source of its own for `news.ycombinator.com/rss`. Whoever follows both has two feeds.

Only take a list under a licence that fits AGPL-3.0-or-later, and add it here. Directories without such a licence may give ideas, but no list is copied from them. The source and data of Chaski and Folo stay unopened.

## Checking it

`crates/core/tests/it/catalogue.rs` holds the form of the file and never uses the network. Whether the feeds still answer is checked by hand:

```sh
cargo run -p feedstone-core --example catalogue -- check --report report.md
```

It asks each feed once, one at a time for each host, and says which are dead, stopped or moved, which refused to answer, and which post differently from what the file says. Unless more than a quarter fails, which ends with an error, it writes the day to `crates/core/src/starter/checked.txt`. The app hides a feed that stopped on somebody's computer and was removed there until a version with a newer day comes. Then it asks each site once, and lists those that name another feed first: some name a section, so somebody has to look. Last, it asks the addresses in `also`, and lists those that do not lead to their feed any more, apart from those that gave no answer. The check changes nothing else.

One bad day proves nothing. With `--history days.json` it remembers on which days a feed failed, and with `--remove-after 3` it removes the feeds that failed on three different days with no good answer between them. When more than a quarter fails at once, the network is the likely reason, and nothing is remembered or removed. A refusal (401, 403, 429 or an error of the server) never counts: many sites refuse the computers of a data centre and answer everybody else. Somebody still reads the change: the tests fail when a topic runs out of feeds in a language.

`probe ADDRESSES OUTPUT` reads candidates for new feeds. What it writes is outside content.
