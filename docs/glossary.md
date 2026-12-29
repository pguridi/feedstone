# Glossary

Use these words in code, docs and the interface.

| Term | Meaning |
|---|---|
| Source | Where items come from: a feed, channel, podcast or account |
| Plugin | An add-on written by someone else that uses the same contract as built-in sources |
| Folder | Holds feeds and other folders, up to 32 levels |
| Place | Where a feed stands: in a folder or at the top level. A feed can have several |
| Item | One entry in one source |
| Episode | An article with sound, from a podcast |
| Position | How far an episode was heard |
| Article | What the user sees. Several items linking to the same page merge into one article |
| Version | One text of an article from one source of one site, as it was from a certain moment on. Stored whole. A changed counter or date makes none |
| Newer text that waits | A version that came after the shown text and did not take its place, because the article is saved or because it has less than half of the text. The reader says so |
| Block | One typed piece of an article, such as a paragraph or image |
| Icon | The small picture that stands for a feed, mostly that of its site. Without one there is a letter. The one in the menu bar is that of the app |
| Thumbnail | The small copy of an article's picture in a list. The interface calls them "Pictures in lists" |
| Metadata | The structured facts about an article: authors, dates, language, site and so on |
| Lead | The article that stands for a story when several feeds have it. The others keep their own data |
| Discussion | Where people talk about an article, such as its page on Hacker News |
| Comment | What a feed says in its own words about a page of another site. Shown in a box with the feed's name and who answered |
| Interval | How often a feed is checked: automatic, or a fixed time chosen for the app or for one feed |
| Old article | One that was older than 7 days, or had no date, when its feed was first read. It counts as read and is no news. The newest one of a new feed is never old |
| Topic | A label from the fixed list that ships with the app. It has two levels: see `docs/taxonomy.md` |
| Your topics | The topics that the user chose. Priority follows them. In the code and the database: `interest` |
| Topic by hand | The one topic that the user gave a feed, or "None". It goes before those of the catalogue. Without it the topic is "Automatic" |
| Catalogue | The feeds that ship with the app, by topic, for the first run, browsing and suggestions: see `docs/catalogue.md` |
| Discover | The screen that shows the catalogue. The code in `sources/discover.rs` is something else: it finds the feeds that a page names |
| Look | The latest titles of a feed that is not followed. Its site is asked, and nothing is stored |
| Stopped feed | One that failed for so long that it is asked only about once a month. The interface never calls it dead |
| Rhythm | How often a feed posts, from many times a day to rarely |
| Tag | A free-form label on an article, from AI or from the publisher |
| Publisher tag | A tag the site or feed put on its own article |
| Site-wide tag | A publisher tag on most of a feed's items. Stored, but not shown or used |
| Label | A topic or tag on an article |
| Priority | The daily set of up to 10 picks |
| Turn | A place in Priority that a feed used up. Important feeds and topics take turns: see section 9 of the design |
| Reason | Why an article is in Priority: its feed is important, or the chosen topic that it stands for |
| Everything else | All other new articles, newest first |
| Done | Finished with; leaves both lists. Different from read, which only means opened |
| Digest | The daily briefing at the top of Home |
| Summary | A short version of one article |
| Channel | Where an app gets its updates: stable or dev. Each is an app of its own. A build from your own computer is local, and has none |
