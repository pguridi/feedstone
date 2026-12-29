# Phase 2a: Your Topics. Design and Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Status:** approved by the owner on 2026-12-29, with "yes" to all six questions below. That includes the row for `docs/security.md`, which goes in with Task 3.

**Goal:** You choose topics, and Priority picks the day's articles from them and says why. No key, no cost, no download, and nothing leaves the computer.

**Architecture:** An article has the topics of its feed. Those come from the catalogue or from you, and are looked up when picks are made: no labels are stored. A pure function in core lets important feeds and topics take turns.

**Tech Stack:** as today, with no new dependency.

**Spec:** `docs/superpowers/specs/2026-12-27-feedstone-v1-design.md` sections 6, 8, 9 and 11, `docs/security.md`, `docs/taxonomy.md`.

## The parts of phase 2

| Part | What you get | Needs |
|---|---|---|
| **2a, your topics** | Priority from the topics that you choose, with reasons | nothing |
| **The local model** | Topics from the article itself, also for feeds that nobody described. Only if it measures well | 2a |
| **2b, your own AI labels** | A key or a local server, better topics and free tags, a usage counter and a monthly cap | 2a |
| **2c, what you like** | Interests in your own words, important keywords, thumbs, "similar to what you liked" | 2a, and the model for the last one |
| **2d, summaries and digest** | A summary on request, and the daily briefing | 2b |

**2a comes first** because it works for everybody, spends nothing, and builds what the others need: your topics, the choice of the day and the reasons. 2b need not wait for the model.

**The local model.** It starts with a measurement, not with code: 360 real articles in three languages, of which the repository gets only title, link and topics. Two agents label them, and the owner labels 30 without seeing their answers. To pass, on 240 articles that were not used for tuning: 80% of the given topics are right, and 60% of the articles with a topic get it. No language may be below 70% right. It must reach this on feeds that the catalogue does not know, and be no worse than the catalogue on the others. `tract-onnx`, in Rust alone, is tried before the C++ library. Then come a download of 128 or 252 MB after a click, checked by length and SHA-256, and a labeller that loads the model when 100 articles wait or one has waited for 30 minutes. A marker names the articles of each group, so one that crashes the model is not tried again; three crashes in a row turn it off, with "Try again". Turning it off removes its labels, and the feed's topics count again. Download, hosting and C++ are asked then, with the numbers. Facts: `docs/research/2026-12-29-local-model-and-providers.md`.

**2b.** Anthropic, OpenAI, OpenRouter, or an address of your own. Off until you turn it on, and that question shows an estimate for *your* articles, what is sent, and to whom. About $3 to 16 a month for 1,000 entries a day with the cheapest models. The key stays in the Keychain, locked to its address. One article for each call, only title and excerpt, without tools; the answer is checked against our list. Counter and cap come in the same part. Its plan also has to settle:
- Labelling starts with new articles. Older ones only on request with their price, because the last 30 days cost as much as a month.
- An article gets at most 2 paid labels, and each feed has a limit for a day. Otherwise a feed that edits its entries all the time uses up the cap.
- Labels and "is done" are stored for each maker, so that the model and the AI do not hide each other's work.
- Where the confidence of an AI label comes from.
- Private feeds and feeds at home are never sent. `docs/security.md` does not say so today.

**2c.** "Similar to what you liked" was weak in phase 0 (39 to 44%), so it is measured first. Thumbs are facts about you and never go to a provider.

**2d.** The digest is the only call with several articles, so one could distort it: only IDs that we sent come back as links.

## What you see

```
Settings > Topics                          Home
┌───────────────────────────────────┐      ┌──────────────────────────────────────┐
│ Your topics                       │      │ Priority                             │
│ From your feeds: [+ Linux] [+ AI] │      │ Notes from our own server            │
│ ☑ Programming     12 feeds     ▾  │      │ Ana · 1 h · Important feed           │
│ ☐ Science          3 feeds     ▴  │      │ Async closures, one year later       │
│    ☑ Space         1 feed         │      │ Example Blog · 2 h · Programming     │
│    ☐ Physics       none yet       │      │ Cómo funciona la nueva sonda         │
│                                   │      │ Diario · 5 h · Space                 │
│ 41 of your 60 feeds have a topic. │      │ Show more                            │
│ [ Show the other 19 ]             │      │ Everything else                      │
└───────────────────────────────────┘      └──────────────────────────────────────┘

Feeds > menu of a feed:   Topic: Automatic (Rust)  >  opens the list, with "Automatic" and "None"
```

- A topic of the first level includes all below it. The reason names the topic that you chose.
- A chosen topic without feeds says so, and leads to its feeds in Discover.
- The topics that you choose at the first run are kept. Others are only suggested from your feeds.
- Priority stays sorted by date. The rule decides only what gets in.
- The reader shows the topics of the feed beside the tags of the article.
- **Without chosen topics, Home is exactly as today.**

**The limit of 2a:** all articles of a feed have the same topics. A piece about cooking in a programming blog counts as programming.

### Feeds that the catalogue does not know

It has 588 feeds, and yours may be others. Without a topic, a feed needs to be important to get into Priority.

*Recommended:* you give a feed a topic in its menu. It is one choice for each feed, and it also corrects the catalogue.

*Not recommended:* publisher tags that match the name of a topic. It needs no work, but breaks the decision that they never set a topic: every feed could then write itself into your topics.

## How the ten are chosen

One rule, without points or weights:

> Important feeds and your topics take turns. A feed gets its second place only after the others on its side had their first, and among those the topics take turns. The last 24 hours go first, and then the feed that was picked longest ago.

In full: while both have candidates, the next place goes to the side with fewer places, and important feeds go first when equal. On either side, it goes to the feed with the fewest places today; among equal ones to the chosen topic with the fewest places; then articles of the last 24 hours; then the feed whose last pick is longest ago, or that never had one; then the feed with the fewest candidates at the start of the choice, the newest article, and the ID. When one side has nothing left, the other goes on.

- **Candidates** are not done, not old, never picked before, from the last 3 days, and have a chosen topic or an important feed. When these run out, older ones of important feeds follow, as today.
- **An article stands for one topic:** the first of its feed's topics that you chose, or whose first level you chose.
- **A story in several feeds** stands for a chosen topic of the feed whose article is shown, or else of the oldest other followed feed that has one. It takes the turn of the feed that gave the topic, and on the important side that of the oldest important feed.
- **Its date** is the earlier of "published" and "first seen" of the oldest article of the story.
- **What the day already has** counts for the turns. "Show more" counts from zero.

### Ten mornings

A throwaway script with real feeds of the catalogue (their topics and how often they post) and invented articles: 20 runs of 11 mornings for each row, 70% of the picks finished each day. "Points" is the first draft of this plan: 0.6 for important, 0.5 for a topic, up to 0.3 for new, 3 places for each feed. "Turns" is the rule above. The numbers are averages for the ten places. They show the direction, not your library.

| Feeds and choices | Important: points → turns | Different feeds | From feeds that post many times a day |
|---|---|---|---|
| 230, 4 topics, 4 important | 5.1 → 4.5 | 6.3 → 7.9 | 81% → 34% |
| 230, 4 topics and News, none important | 0 → 0 | 8.8 → 10 | 93% → 18% |
| 230, all topics, 7 important | 8.7 → 4.8 | 5.2 → 9.4 | 70% → 23% |
| 230, 1 topic, 30 important outside it | **10 → 5.0** | 7.3 → 10 | 96% → 25% |
| 230, 4 topics, 4 important, one feed posts 80 a day | 5.4 → 4.8 | 6.1 → 7.7 | 83% → 37% |
| 30, 2 topics, 2 important | 3.6 → 3.6 | 3.9 → 4.3 | 61% → 56% |
| 30, 2 topics, 15 important | 9.8 → 7.3 | 5.4 → 8.1 | 68% → 42% |
| 30, all topics, none important | 0 → 0 | 6.7 → 10 | 95% → 45% |
| 3, a newspaper, a blog and a podcast, all chosen | 0 → 0 | 1.5 → 1.4 | 95% → 95% |
| 3, the newspaper important, the blog chosen | 8.5 → 8.4 | 1.8 → 1.8 | 85% → 84% |

- With points, important feeds took all ten places in the fourth row. With turns each side has half, as long as it has articles.
- The feed with 80 posts a day got 1.1 places with points. With turns it got none in these mornings, because others still waited for their first.
- With 3 feeds no rule helps: the newspaper fills what the others leave. Nothing else is there.
- **Everybody gets a turn, but it can take long.** In longer runs (4 of 90 mornings) of the second row, each of the 30 feeds that post many times a day had been picked by morning 30, and then again about every 13 mornings. With 30 feeds and all topics it was every 3. With 230 feeds and all topics it takes months. When the feed that posts least went first, as in the second draft, 25 of those 30 were still waiting on morning 50.
- **The price:** with News chosen, a big newspaper gets in only when it is its turn. Whoever wants it more often marks it as important.

### When the ten are chosen

Today the set fills up at the first open and is closed when the first refresh ends. With topics and many feeds there are always ten candidates from the days before, so the morning's news would find no place. Chosen after the refresh, 52 to 66% of the new picks came in since the evening, in the rows with 30 and 230 feeds.

So the set may change **once a day**, when the first refresh after you open Home ends. What is left from earlier days stays, and so does what you opened, saved or finished. If you pressed "Show more" before, nothing changes.

One exception: if a refresh ended in the 5 minutes before you first open Home, that open chooses from everything, and nothing changes later. If the last one is older, as after sleep, the next one may change the set once. Without a network the set stays, and the change comes when the network does, perhaps at noon.

## Where the design and today's code differ

| The design says | Today | This plan |
|---|---|---|
| Without a key, topics come from similarity to their descriptions | The catalogue came later, with topics that somebody chose for each feed | The catalogue first. The model only if it measures well |
| Picks are never taken back | `close_day` only adds | They may change once a day (question 2) |
| Topics of the first run | Their feeds are followed, the topics are forgotten | They are kept |
| The reason says why an article was picked | It is worked out when shown, from what is important now | It is stored with the pick |
| Keywords can be important, and there are thumbs | Neither is built | 2c |
| Topics with one feed are looked at again before the first label (`taxonomy.md`) | 11 have one feed. 5 of the first level have none of their own, but children with feeds | Looked at: all 129 stay **[call]**. The screen shows which have no feeds, and one can still be retired later |

## Security

Our code decides, from two things that a feed cannot write: the catalogue, and what you chose.

| Attack | What holds | Hostile test |
|---|---|---|
| A feed writes words or tags of your topics into its articles | The text and the tags are not read for this | `no_text_or_tag_of_an_article_gives_it_a_topic` |
| A feed calls itself like one of the catalogue | It is known by its address, or another one that the catalogue has for it, never by its name or site | `a_feed_with_a_known_name_has_no_topics` |
| A feed posts all day, makes new IDs, or writes dates in the future | Feeds take turns, posting more gives no more turns while others have articles, and the earlier date counts | `a_thousand_new_articles_get_no_more_than_their_turn`, `a_date_in_the_future_gains_nothing` |
| A feed joins the story of a newspaper, or had it first | The story keeps a chosen topic of any followed feed that has it. A feed that gives a story its topic uses up its own turn | `a_second_feed_does_not_take_the_topics_of_a_feed_on_another_host`, `an_older_link_list_does_not_hide_the_topic_of_a_newspaper`, `a_story_takes_the_turn_of_the_feed_that_gave_the_topic` |
| The address of a feed got another owner | Its topics from the catalogue end, and so does a topic that you gave it before that | `a_new_owner_does_not_inherit_topics` |
| Words of an article in the reason | A reason is a code and an ID from our list. An unknown ID in the database shows no reason | `a_reason_holds_only_topics_of_the_list` |
| A script in the UI sends odd topics | Unknown IDs, or more than 129, are refused | `unknown_topics_are_refused` |

**The price of the new owner:** a stopped feed that is followed again counts as one too. It has no topic until you give it one, and its menu says why.

### Proposed text for `docs/security.md`

One row, only with the owner's approval (question 6):

| Threat | Defence |
|---|---|
| A feed talks its way into Priority | Our code chooses. A feed has topics only from the catalogue, by its address, or from the user, and loses them when the address may have another owner. Text and tags of articles give none. Feeds take turns, and posting more gives no more turns while others have articles. A reason holds a topic's ID, never words of an article |

## Questions for the owner

"Yes" accepts the recommendation.

1. **Topics of the catalogue first, and the local model as a part of its own that has to measure well?** *Recommended: yes.* Price: until then all articles of a feed count the same, and feeds outside the catalogue need a topic by hand.
2. **May the ten change once a day, when the first refresh after you open Home ends?** What you opened, saved or finished stays. *Recommended: yes.* Price: until that refresh has ended you see picks that may go again. That is a moment in the morning, or longer without a network. Without it, Priority shows mostly yesterday.
3. **Do important feeds and topics take turns, half and half?** *Recommended: yes.* Price: once you choose topics, important feeds get about 5 of the 10 places on a full day, and today they can get all. The others come with "Show more", which takes turns too.
4. **Among equal ones, does the feed that was picked longest ago go first?** *Recommended: yes.* Price: a newspaper with 50 articles a day gets a turn every few days with 30 feeds, about every two weeks with 230 feeds and five topics, and more rarely with more topics, unless it is important.
5. **Can you give a feed its topic by hand?** *Recommended: yes.* Price: some clicks for each such feed, and one more line in its menu.
6. **Is the row for `docs/security.md` above approved?** *Recommended: yes.* Price: every later change of the choice has to keep to it.

## Global constraints

- All rules of `AGENTS.md`. SQL only in `store`, core without Tauri, every text in three languages, Rust returns codes.
- Without chosen topics Home behaves exactly as today. The present tests of Home stay unchanged, also the one that counts the steps of SQLite.
- What you chose is a fact about you, and is stored apart from the articles.
- Migrations take the next free number, which is 016 today.

## Review focus

1. Topics are chosen in the afternoon, when the day is closed: free places fill when the user next sees Home, not behind the settings, so that two topics chosen one after the other give the same day as both at once. If there are none, "Show more" follows the topics, and the screen says that the next picks do.
2. On the first day all articles of new feeds count as old, so Priority is empty: the note says that picks come with new articles.
3. The set changes while somebody reads or moves through the list: the open article stays, and the selection does not jump to the top.
4. The app runs through midnight, or the clock is wrong: the set of a day changes at most once.
5. All topics are removed again: old picks keep their reason, and the choice is that of today.

Each has a test in its task.

## Order and ownership

```
1 core ──> 2 UI ──> 3 the whole
```

| Task | Owns |
|---|---|
| 1 | core: new `rank.rs`, `store/topics.rs`, `store/sql/016_topics.sql`; `home.rs`, `store/{home,feeds,articles,replace,address,migrations}.rs`, `tests/it/{topics,home,replace,address}.rs` |
| 2 | `desktop/src/{api,commands,lib}.rs`; `ui/src/{api,topics,settings,starter,home,feeds,reader,locales}/` |
| 3 | `docs/` |

## Contracts

```sql
-- About the user. kind is 'topic'; others from 2c.
CREATE TABLE interest (
    id BLOB PRIMARY KEY, kind TEXT NOT NULL, value TEXT NOT NULL,
    updated_at TEXT NOT NULL, device_id BLOB NOT NULL, deleted_at TEXT,
    UNIQUE (kind, value)
) STRICT;
-- Null: as the catalogue says. 'none': no topic. Otherwise a topic's ID. topic_at: when it was chosen.
ALTER TABLE subscription ADD COLUMN topic TEXT;
ALTER TABLE subscription ADD COLUMN topic_at TEXT;
-- JSON of Reason. Null for picks from before: their reason is worked out as today.
ALTER TABLE daily_pick ADD COLUMN reason TEXT;
-- Whose turn it was. Null for picks from before.
ALTER TABLE daily_pick ADD COLUMN feed_id BLOB REFERENCES feed (id);
-- 0: a refresh ended at updated_at, before the set was started. Only 1 counts as closed.
ALTER TABLE closed_day ADD COLUMN is_full INTEGER NOT NULL DEFAULT 1;
```

```rust
// rank.rs: without store and clock
pub struct Turn { pub feed: Uuid, pub last_pick: Option<Date> }
pub struct Candidate { pub id: Uuid, pub important: Option<Turn>, pub topic: Option<(&'static str, Turn)>, pub date: Timestamp }
pub struct Taken { pub feed: Uuid, pub reason: Reason }
pub fn choose(candidates: &[Candidate], taken: &[Taken], now: Timestamp, count: usize) -> Vec<Pick>;
pub struct Pick { pub article: Uuid, pub feed: Uuid, pub reason: Reason }
/// The chosen topic that a feed with these topics stands for.
pub fn stands_for(topics: &[&'static str], chosen: &HashSet<&'static str>) -> Option<&'static str>;

// home.rs
pub enum Reason { ImportantFeed, Topic(&'static str) }      // the chosen topic

// store/topics.rs
pub enum FeedTopic { Automatic, None, Chosen(&'static str) }
pub struct Topics { pub chosen: Vec<&'static str>, pub suggested: Vec<&'static str>,
    pub feeds: HashMap<&'static str, u32>, pub without: Vec<Uuid> }
fn topics(&self) -> Result<Topics, StoreError>;
fn set_topics(&self, ids: &[&'static str]) -> Result<(), StoreError>;
fn set_feed_topic(&self, feed: Uuid, topic: FeedTopic) -> Result<(), StoreError>;
fn topics_of(conn: &Connection, feed: Uuid) -> rusqlite::Result<Vec<&'static str>>;
```

- `topics_of` gives the topic by hand if `topic_at` is after `new_owner_at`, or else those of the catalogue if `new_owner_at` is null: by the address of the feed there, or one of its others (`also`).
- When the clock was ahead as a new owner was noted, `topic_at` is just after it. The next owner ends such a topic too.
- `without` leaves out the feeds for which the user chose "None".
- `suggested` has the topics of at least two followed feeds that are not chosen, the most frequent first, at most 6.
- `last_pick` is the newest `first_day`, up to today, of the picks with that `feed_id`. Picks that were taken back do not count.
- `close_day` with chosen topics, all in one transaction:
  - A day that is closed with `is_full = 1` stays as it is.
  - With an empty set, it stores the day with `is_full = 0` and the time, again after each refresh. The first open takes that row back when it is older than 5 minutes, or from the future.
  - With a set and `is_full = 0`, or with more than 10 picks, it fills free places and closes. "Show more" stores that row too, so nothing is taken back after it.
  - Otherwise it takes back the picks with `first_day` today whose article is not read, saved or done, chooses again, and closes. Places that are still free go back to the newest of those picks, also when they passed the 3 days.
  - A day that is empty after filling is stored with `is_full = 0`.
- A new topic opens the closed day when the user next sees Home (owner to confirm). The day opens when a topic that is still chosen is newer than its closing, so this also holds when the app ended meanwhile, and a day that was closed in the future stays closed. Each choice is stored at once.
- `home` has `is_behind`: true while another screen covers Home or a choice is on its way. Then it gives away no places, as with a closed window. The day of somebody without topics starts then too (owner to confirm). A refresh that ends between the first choice, or the first topic given to a feed, and the next Home does not change a set that has started: it counts when Home is seen, if that is on the same day. That it ended is kept only in memory: after a restart, the next refresh does it.
- When a feed is replaced or two addresses are merged, `feed_id` of its picks becomes the feed that stays. Undo gives them back, with the copies of later days, but not a pick that another feed got since.
- A topic by hand goes along when a feed is replaced or two addresses are merged, with the time of now, but only if it still counts by the rule of `topics_of`. A feed that has its own keeps it. Undo gives back what was there, with its old time.
- `add` and `move_picks` take the reason and `feed_id` along. A pick that is made again gets the new ones.
- Commands: `topics()`, `set_topics(ids)`, `set_feed_topic(id, topic)`. `FeedInfo` gets `topics`, `topicChoice` and `lostTopics`; `ArticleView` gets `topics`.

---

### Task 1: Topics and the choice, in core

- [x] Write failing tests for `choose` in `rank.rs`, one for each part of the rule: `both_sides_take_turns`, `topics_take_turns`, `a_feed_gets_its_second_place_last`, `the_last_day_goes_before_the_longest_wait`, `the_feed_picked_longest_ago_goes_first`, `a_feed_that_was_never_picked_goes_before_it`, `a_loud_feed_alone_in_its_topic_waits_for_the_others`, `every_feed_gets_a_turn`, `one_side_alone_fills_all_places`, `one_feed_alone_fills_all_places`, `a_first_level_topic_includes_those_below` and not the other way round, `what_the_day_has_counts`, `the_order_of_the_input_does_not_matter`. And one with 230 feeds, 1 topic and 30 important feeds: 5 and 5.
- [x] Write failing tests in `tests/it/topics.rs`: by hand before the catalogue; "none"; a feed that is removed and followed again has no topic by hand; a removed interest keeps its row; suggestions; the story of two feeds, where the shown one has a chosen topic, where only the other has, and where the shown one has a topic that was not chosen; on the important side, the turn of the oldest important feed. And the hostile tests of the table on names, tags, stories, owners and reasons.
- [x] Write failing tests in `tests/it/home.rs`: `the_refresh_changes_the_set_once`; `what_was_opened_saved_or_finished_stays`; `picks_of_earlier_days_stay`; `show_more_before_the_refresh_keeps_the_set`; `a_refresh_before_the_first_open_changes_nothing_later`; `offline_the_set_stays`; `an_article_that_was_taken_back_can_be_picked_again`; `the_reason_moves_to_the_next_day` and `the_reason_moves_with_a_merged_story`; `show_more_counts_from_zero`; topics chosen after closing fill free places; `a_night_asleep_after_midnight_still_gets_the_morning`; `a_second_refresh_changes_nothing`; numbers 4 and 5 of the review focus.
- [x] Write failing tests in `tests/it/replace.rs` and `address.rs`: `a_topic_by_hand_goes_to_the_replacement_and_back`, `a_topic_by_hand_survives_a_merge_of_addresses`, `a_merge_does_not_bring_back_a_topic_that_ended_with_the_owner`.
- [x] Add "topics chosen" to `home_reads_little_of_100_000_articles`, with all feeds in a topic. Its limit is at most twice that of "all feeds important".
- [x] Implement, with the hash of the migration in `a_released_migration_never_changes`. Candidates are read in one query from the articles of the last 3 days. Commit: `feat: choose Priority by topics`.

**Open:** the date of a story is that of its oldest article. So a feed that had a story first with an old date keeps it out of the topic side, also when a newspaper with a chosen topic tells it today.

### Task 2: Topics in the UI

- [x] Write a failing test in `desktop` that unknown topics are refused by both commands.
- [x] Write failing tests for Settings: choose and remove with the keyboard only; "all of it" for a first level; the number of feeds, and "no feeds yet" with its way to Discover; suggestions; "Show the other 19" opens Feeds with only those; an error keeps the choice on the screen.
- [x] Write failing tests for the menu of a feed: "Automatic" names the topic; "None"; the reason after a possible new owner.
- [x] Write failing tests for the rest: the first run keeps its topics; the reason and the reader in three languages; the empty Priority offers "Choose topics" beside "Choose feeds"; numbers 1 to 3 of the review focus; the largest letters at 640 by 480.
- [x] Implement, with samples in the sample API and `UPDATE_TYPES=1`. Commit: `feat: choose topics`.

### Task 3: The whole app

- [x] Through the commands of the app, not in the packaged build, and with a library of 230 feeds: seven mornings with a changed clock, one of them offline, one opened before the refresh, and one after a night asleep since 00:30. Write down what was picked and missed.
- [x] Run all suites and `scripts/check-rules.sh`.
- [x] Update the design (sections 6, 8, 9 and 11), the glossary (your topics, topic by hand), `docs/taxonomy.md`, the decisions and the roadmap. Put the approved row into `docs/security.md`.

**The seven mornings** are the test `seven_mornings_with_230_feeds` in `crates/desktop/tests/it/mornings.rs`: 200 feeds of the catalogue at their own addresses and 30 that it does not know, all answered by a server on this computer. The articles are invented, and stored data becomes older instead of a changed clock. Chosen are Programming, Science, Books and Food, and later Music instead of Food. Four feeds are important, one of them posts six times a day, and seven picks are finished each day. "Counting" feeds are important or have a chosen topic.

| Morning | New articles of counting feeds, in 24 hours | Picked of them | Missed |
|---|---|---|---|
| 1, opened after the refresh | 84 from 39 feeds | 10 | 74 |
| 2, opened before the refresh | 84 from 39 feeds | 7 | 77 |
| 3, offline until noon | 81 from 36 feeds | 7 | 74 |
| 4, some opened, saved and finished before the refresh | 82 from 37 feeds | 8 | 74 |
| 5, asleep since 00:30 | 84 from 39 feeds | 8 | 76 |
| 6, then Music instead of Food | 81 from 36 feeds | 8 | 73 |
| 7 | 77 from 37 feeds | 8 | 69 |

Every morning had five picks of important feeds and five of topics. Those that are not from the last 24 hours are older or were left from the day before. No feed had two places on the side of the topics. Where it was tried (mornings 1, 2, 3 and 5), a later refresh changed nothing.

Tried once, and not kept as tests:
- **A new user** with three topics and 18 feeds of the first run: ten picks after the first refresh, all three topics in turn.
- **Nobody chooses:** over four days the ten newest of the important feeds, and nothing is taken back. One feed that posts a lot had 4 to 6 of the ten, as before this phase.
- **Topics chosen one after the other** on a day with six picks: nothing moves behind the settings, also when a refresh ends there, and then the four free places fill. On a full day only "Show more" follows. When all topics are removed, old picks keep their reason.
- **A new owner** of three addresses: their topics end, by hand and from the catalogue, none of the new articles is picked, and a topic that is given again counts.
- **Export and import** into an empty library: feeds of the catalogue have their topics there at once. The chosen topics and those given by hand are not in the file, because OPML is for feeds. Importing the file into the same library changes nothing.

**Two limits that this showed:** a refresh that ended before the first topic was chosen does not count as the one before Home was opened, so the set can still change once on that day. And for 15 minutes after a site answered, a refresh without a network counts as one that ended, and closes the day.

**For the owner:** use it for a week. How many of your feeds have a topic without your help, and how many of the ten were worth it each day?
