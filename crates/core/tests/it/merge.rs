//! One story from several feeds: grouping, whose text is trusted, states, and old articles.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::time::{Duration, Instant};

use crate::common::{
    self, BACK_TO_VERSION_8, BACK_TO_VERSION_10, BACK_TO_VERSION_13, TestStore, episode, item,
    paragraph, sourced, url,
};
use cpu_time::ThreadTime;
use feedstone_core::blocks::{Block, BlockKind, plain_text};
use feedstone_core::extract::metadata::{ArticleDate, Metadata, Origin};
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::fetch::Fetcher;
use feedstone_core::home::Home;
use feedstone_core::images::Images;
use feedstone_core::pictures::FileKey;
use feedstone_core::pipeline::{Pace, load_full, needs_page, refresh, subscribe};
use feedstone_core::search::Query;
use feedstone_core::store::{
    Article, ArticleSummary, ContentSource, FeedVersion, ListId, NewItem, NewPage, Saved, Store,
    StoreError,
};
use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

const STORY: &str = "https://news.example/story";
/// How many words a page has.
const USUAL: u32 = 500;
const TODAY: Date = date(2026, 12, 27);

impl TestStore {
    fn cards(&self) -> Vec<ArticleSummary> {
        self.store.latest(10_000).unwrap()
    }

    fn only_card(&self) -> ArticleSummary {
        let mut cards = self.cards();
        assert_eq!(cards.len(), 1, "{cards:?}");
        cards.remove(0)
    }

    /// Saves the page that a load of this article would bring from `at`.
    fn load(&self, id: Uuid, at: &str, text: &str) {
        self.load_with(id, at, text, Metadata::default());
    }

    /// The texts here are short, but stand for that of a usual page.
    fn load_with(&self, id: Uuid, at: &str, text: &str, mut metadata: Metadata) {
        match (text, metadata.word_count) {
            ("", _) => metadata.word_count = 0,
            (_, 0) => metadata.word_count = USUAL,
            _ => {}
        }
        self.load_for(id, self.article(id).feed_version, at, text, metadata);
    }

    /// Saves a page that was asked for when an entry was like this.
    fn load_for(&self, id: Uuid, version: FeedVersion, at: &str, text: &str, metadata: Metadata) {
        let page = NewPage {
            final_url: url(at),
            blocks: paragraph(text.into()),
            text: text.into(),
            metadata,
            ..common::page(version)
        };
        self.store.save_page(id, page).unwrap();
    }

    /// Saves an item, but the app is closed before the article is put in its group.
    fn crash_before_placing(&self, item: NewItem) {
        let stop = "CREATE TRIGGER stop BEFORE UPDATE OF page_key ON article
            WHEN NEW.page_key NOT LIKE '?%' BEGIN SELECT RAISE(ABORT, 'stop'); END;";
        self.sql().execute_batch(stop).unwrap();
        assert!(self.store.save_item(item).is_err());
        self.sql().execute_batch("DROP TRIGGER stop").unwrap();
    }

    /// Where an article leads, as it is stored: see 009.
    fn place_of(&self, id: Uuid) -> String {
        let sql = "SELECT page_key FROM article WHERE id = ?1";
        let place = self.sql().query_row(sql, [id.as_bytes()], |row| row.get(0));
        place.unwrap()
    }

    fn home_today(&self) -> Home {
        self.store.home(Timestamp::now(), TODAY, None).unwrap()
    }

    fn on_home(&self) -> HashSet<Uuid> {
        let home = self.home_today();
        let both = home.priority.into_iter().chain(home.rest.items);
        both.map(|card| card.id).collect()
    }

    /// Saves a document of the feed with one article for each age in days, always the same for the
    /// same place.
    fn save_aged(&self, feed: Uuid, ages: &[Option<i64>]) -> Vec<Uuid> {
        let items = ages.iter().enumerate().map(|(n, age)| {
            let item = entry(feed, "a.example", &format!("https://a.example/{n}"));
            match age {
                Some(age) => published(item, Timestamp::UNIX_EPOCH + today() - days(*age)),
                None => item,
            }
        });
        let saved = self.store.save_items(items.collect(), None).unwrap();
        saved.iter().map(id).collect()
    }

    fn saved_ids(&self) -> HashSet<Uuid> {
        let saved = self.store.saved(None).unwrap().items;
        saved.into_iter().map(|card| card.id).collect()
    }

    fn unread(&self, feed: Uuid) -> u32 {
        self.store.unread().unwrap().feeds[&feed]
    }

    /// The live picks of all days.
    fn picks(&self) -> Vec<(Uuid, String)> {
        let sql = self.sql();
        let mut statement = sql
            .prepare("SELECT article_id, day FROM daily_pick WHERE deleted_at IS NULL ORDER BY day")
            .unwrap();
        let picks = statement.query_map([], |row| Ok((Uuid::from_bytes(row.get(0)?), row.get(1)?)));
        picks.unwrap().map(Result::unwrap).collect()
    }

    fn added(&self, feed: Uuid, days_ago: i64) {
        let at = Timestamp::now() - days(days_ago);
        self.sql()
            .execute(
                "UPDATE subscription SET added_at = ?1 WHERE feed_id = ?2",
                rusqlite::params![format!("{at:.9}"), feed.as_bytes()],
            )
            .unwrap();
    }
}

/// The time since 1970, in whole hours, so that a document can be saved again with the same dates.
fn today() -> SignedDuration {
    SignedDuration::from_hours(Timestamp::now().as_second() / 3600)
}

fn days(count: i64) -> SignedDuration {
    SignedDuration::from_hours(24 * count)
}

/// What the feed of a site says about the page at `link`.
fn entry(feed: Uuid, site: &str, link: &str) -> NewItem {
    NewItem {
        link: Some(url(link)),
        origin: Some(url(&format!("https://{site}/"))),
        ..item(feed, link)
    }
}

/// Does all the work that is left, in as many calls as that takes. One call may stop early when the
/// computer is busy.
fn catch_up(store: &Store, limit: u32) {
    let mut calls = 0;
    while store.catch_up(limit).unwrap() {
        calls += 1;
        assert!(calls < 1_000, "it ends");
    }
}

/// An entry that keeps its key and title when its link changes.
fn named(mut item: NewItem, key: &str, title: &str) -> NewItem {
    item.item_key = key.into();
    item.metadata.title = sourced(title.into(), Origin::Feed);
    item
}

fn with_text(mut item: NewItem, text: &str) -> NewItem {
    item.blocks = paragraph(text.into());
    item.text = text.into();
    item
}

fn published(mut item: NewItem, at: Timestamp) -> NewItem {
    item.metadata.published = sourced(ArticleDate { at, exact: true }, Origin::Feed);
    item
}

fn id(saved: &Saved) -> Uuid {
    match saved {
        Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => *id,
        Saved::LeftOut => panic!("it was left out"),
    }
}

fn finish(t: &TestStore, id: Uuid) {
    t.store.mark_read(id).unwrap();
    t.store.set_done(id, true).unwrap();
}

/// Every order of the numbers below `count`.
fn orders(count: usize) -> Vec<Vec<usize>> {
    let mut all = vec![vec![]];
    for n in 0..count {
        let longer = all.iter().flat_map(|order: &Vec<usize>| {
            (0..=n).map(move |place| {
                let mut order = order.clone();
                order.insert(place, n);
                order
            })
        });
        all = longer.collect();
    }
    all
}

/// Saves these documents in each order, every one again at the end, and then checks.
fn in_every_order(
    names: &[&str],
    documents: impl Fn(&[Uuid]) -> Vec<Vec<NewItem>>,
    check: impl Fn(&TestStore, &[Uuid], &[Vec<Uuid>], &[usize]),
) {
    in_every_order_with(TestStore::feed, names, documents, check);
}

/// The same with feeds that were added just now, so that they may have old articles.
fn in_every_order_with(
    add: impl Fn(&TestStore, &str) -> Uuid,
    names: &[&str],
    documents: impl Fn(&[Uuid]) -> Vec<Vec<NewItem>>,
    check: impl Fn(&TestStore, &[Uuid], &[Vec<Uuid>], &[usize]),
) {
    for order in orders(names.len()) {
        let t = TestStore::new();
        let feeds: Vec<_> = names.iter().map(|name| add(&t, name)).collect();
        let mut ids = vec![vec![]; names.len()];
        for _ in 0..2 {
            for &n in &order {
                let document = documents(&feeds).swap_remove(n);
                let saved = t.store.save_items(document, None).unwrap();
                ids[n] = saved.iter().map(id).collect();
            }
        }
        check(&t, &feeds, &ids, &order);
    }
}

// Which articles are one story

#[test]
fn two_feeds_with_one_story_give_one_card() {
    in_every_order(
        &["blog", "talk"],
        |feeds| {
            vec![
                vec![entry(
                    feeds[0],
                    "blog.example",
                    "https://www.blog.example/post/",
                )],
                vec![entry(
                    feeds[1],
                    "talk.example",
                    "http://blog.example/post?utm_source=talk#atom-everything",
                )],
            ]
        },
        |t, feeds, ids, order| {
            let card = t.only_card();
            assert_eq!(card.id, ids[order[0]][0]);
            let in_order: Vec<_> = order.iter().map(|n| feeds[*n]).collect();
            assert_eq!(card.feeds, in_order);
            for id in ids.concat() {
                let article = t.article(id);
                assert_eq!(article.id, card.id);
                let sources: Vec<_> = article.sources.iter().map(|one| one.feed_id).collect();
                assert_eq!(sources, in_order);
            }
        },
    );
}

#[test]
fn episodes_that_share_one_link_stay_apart() {
    in_every_order(
        &["show", "talk"],
        |feeds| {
            let episode = |n| NewItem {
                item_key: format!("episode {n}"),
                ..published(
                    entry(feeds[0], "show.example", "https://show.example/listen"),
                    Timestamp::now() - days(n),
                )
            };
            let talk = entry(feeds[1], "talk.example", "https://show.example/listen");
            vec![(1..=10).map(episode).collect(), vec![talk]]
        },
        |t, _, _, order| assert_eq!(t.cards().len(), 11, "{order:?}"),
    );
}

#[test]
fn a_second_episode_takes_the_first_one_out_of_its_group() {
    for talk_is_first in [true, false] {
        let t = TestStore::new();
        let (show, talk) = (t.feed("show"), t.feed("talk"));
        let link = "https://show.example/listen";
        let episode = |n: i64| NewItem {
            item_key: format!("episode {n}"),
            ..published(
                entry(show, "show.example", link),
                Timestamp::now() - days(9 - n),
            )
        };
        let of_talk = || t.created(entry(talk, "talk.example", link));
        let (first, talked) = if talk_is_first {
            let talked = of_talk();
            (t.created(episode(1)), talked)
        } else {
            (t.created(episode(1)), of_talk())
        };
        let lead = t.only_card().id;
        t.store.mark_read(lead).unwrap();
        let second = t.created(episode(2));

        let cards = t.cards();
        let ids: HashSet<_> = cards.iter().map(|card| card.id).collect();
        assert_eq!(ids, [first, talked, second].into());
        for card in cards {
            // What the user did stays with the story.
            assert_eq!(card.read, card.id == talked);
            assert_eq!(card.feeds.len(), 1);
            assert_eq!(t.article(card.id).sources.len(), 1);
        }
        assert!(t.cards().iter().any(|card| card.site == "show"));
    }
}

#[test]
fn a_feed_that_lists_a_story_twice_keeps_only_itself_out() {
    in_every_order(
        &["news", "talk", "evil"],
        |feeds| {
            let evil = |key: &str| named(entry(feeds[2], "evil.example", STORY), key, key);
            vec![
                vec![entry(feeds[0], "news.example", STORY)],
                vec![entry(feeds[1], "talk.example", STORY)],
                vec![evil("one"), evil("two")],
            ]
        },
        |t, _, ids, order| {
            assert_eq!(t.cards().len(), 3, "{order:?}");
            assert_eq!(t.article(ids[0][0]).id, t.article(ids[1][0]).id);
        },
    );
}

#[test]
fn links_that_are_no_article_or_another_one_do_not_merge() {
    for (one, other) in [
        ("https://a.example/", "https://a.example/"),
        ("https://a.example", "http://www.a.example/#news"),
        ("https://a.example/es/", "https://a.example/es"),
        (
            "https://a.example/index.html",
            "https://a.example/index.html",
        ),
        ("https://a.example/post?id=1", "https://a.example/post?id=2"),
        ("https://a.example/post", "https://b.example/post"),
        ("https://a.example/post", "https://a.example:8080/post"),
        ("https://me.a.example/post", "https://you.a.example/post"),
    ] {
        in_every_order(
            &["x", "y"],
            |feeds| {
                vec![
                    vec![entry(feeds[0], "x.example", one)],
                    vec![entry(feeds[1], "y.example", other)],
                ]
            },
            |t, _, _, _| assert_eq!(t.cards().len(), 2, "{one} {other}"),
        );
    }
}

#[test]
fn the_same_page_in_another_spelling_merges() {
    for (one, other) in [
        // Two arXiv categories.
        (
            "https://arxiv.org/abs/2612.00001",
            "https://arxiv.org/abs/2612.00001",
        ),
        ("https://a.example/?p=5", "http://a.example?p=5"),
        (
            "https://medium.com/@ana/post-1?source=rss-abc------2",
            "https://medium.com/@ana/post-1",
        ),
    ] {
        in_every_order(
            &["x", "y"],
            |feeds| {
                vec![
                    vec![entry(feeds[0], "x.example", one)],
                    vec![entry(feeds[1], "y.example", other)],
                ]
            },
            |t, _, _, _| assert_eq!(t.cards().len(), 1, "{one} {other}"),
        );
    }
}

#[test]
fn an_entry_without_a_link_stands_alone() {
    let t = TestStore::new();
    for name in ["a", "b"] {
        t.created(NewItem {
            link: None,
            ..item(t.feed(name), "one")
        });
    }
    assert_eq!(t.cards().len(), 2);
    catch_up(&t.store, 10);
}

#[test]
fn a_shortened_link_merges_once_its_page_is_loaded() {
    let short = "https://short.example/abc";
    in_every_order(
        &["news", "chat", "talk"],
        |feeds| {
            vec![
                vec![entry(feeds[0], "news.example", STORY)],
                vec![entry(feeds[1], "chat.example", short)],
                vec![entry(feeds[2], "talk.example", short)],
            ]
        },
        |t, _, ids, order| {
            assert_eq!(t.cards().len(), 2, "{order:?}");
            t.load(ids[1][0], STORY, "The page of the story");
            let card = t.only_card();
            assert_eq!(card.id, ids[order[0]][0], "the oldest");
            assert_eq!(card.feeds.len(), 3);
            assert_eq!(t.text(card.id), format!("Text of {STORY}"));
        },
    );
}

#[test]
fn a_canonical_link_counts_only_on_the_site_of_the_page() {
    let canonical = |link: &str| Metadata {
        canonical: sourced(url(link), Origin::Meta),
        ..Metadata::default()
    };
    for (link, claims, merges) in [
        ("https://evil.example/copy", STORY, false),
        ("https://news.example/story?ref=9", STORY, true),
        // The first page of a site is no story, so the address itself counts.
        ("https://news.example/story", "https://news.example/", true),
        ("https://short.example/1", "https://news.example/", true),
    ] {
        in_every_order(
            &["news", "other"],
            |feeds| {
                vec![
                    vec![entry(feeds[0], "news.example", STORY)],
                    vec![entry(feeds[1], "other.example", link)],
                ]
            },
            |t, _, ids, _| {
                let at = if link.contains("short") { STORY } else { link };
                t.load_with(ids[1][0], at, "A page", canonical(claims));
                assert_eq!(t.cards().len(), if merges { 1 } else { 2 }, "{link}");
            },
        );
    }
}

// Edits

/// The feed that changes its link must not bring two stories of others together, whichever came
/// first.
#[test]
fn a_feed_cannot_join_the_stories_of_others() {
    let other = "https://paper.example/other";
    for late in [false, true] {
        let t = TestStore::new();
        let (news, paper, evil) = (t.feed("news"), t.feed("paper"), t.feed("evil"));
        let save_paper = || t.created(entry(paper, "paper.example", other));
        let first = t.created(entry(news, "news.example", STORY));
        let early = (!late).then(save_paper);
        let mut hostile = entry(evil, "evil.example", STORY);
        hostile.item_key = "one".into();
        let hostile_id = t.created(hostile);
        assert_eq!(t.article(hostile_id).id, first);

        let mut moved = entry(evil, "evil.example", other);
        moved.item_key = "one".into();
        moved.metadata.title = sourced(STORY.into(), Origin::Feed); // the same entry
        assert_eq!(
            t.store.save_item(moved).unwrap(),
            Saved::Updated(hostile_id)
        );
        let second = early.unwrap_or_else(save_paper);
        assert_eq!(t.cards().len(), 2);
        assert_ne!(t.article(first).id, t.article(second).id);
        assert_eq!(t.article(hostile_id).id, t.article(second).id);
        assert_eq!(t.text(first), format!("Text of {STORY}"));
        assert_eq!(t.text(second), format!("Text of {other}"));
    }
}

/// The same through an address that redirects to one story and later to another.
#[test]
fn a_redirect_that_changes_cannot_join_the_stories_of_others() {
    let other = "https://paper.example/other";
    let t = TestStore::new();
    let (news, paper, evil) = (t.feed("news"), t.feed("paper"), t.feed("evil"));
    let first = t.created(entry(news, "news.example", STORY));
    let second = t.created(entry(paper, "paper.example", other));
    let hostile = t.created(entry(evil, "evil.example", "https://evil.example/r"));
    let version = t.article(hostile).feed_version;
    let load = |at: &str| {
        let page = NewPage {
            final_url: url(at),
            ..common::page(version.clone())
        };
        t.store.save_page(hostile, page).unwrap();
    };
    load(STORY);
    assert_eq!(t.article(hostile).id, first);
    load(other);
    assert_eq!(t.article(hostile).id, second);
    assert_ne!(t.article(first).id, t.article(second).id);
}

/// The page of an old link proves nothing about where the new one leads, also when the page is shown
/// again after the title went back to what it was.
#[test]
fn a_page_of_an_older_link_does_not_take_a_story_along() {
    for (at, late) in [
        ("https://evil.example/x", false),
        ("https://evil.example/x", true),
        ("https://paper.example/other", false),
        ("https://paper.example/other", true),
    ] {
        let t = TestStore::new();
        let (news, paper, evil) = (t.feed("news"), t.feed("paper"), t.feed("evil"));
        let save_news = || t.created(entry(news, "news.example", STORY));
        t.created(entry(paper, "paper.example", "https://paper.example/other"));
        let early = (!late).then(save_news);
        let version = |link: &str, title: &str| {
            let mut item = hostile(evil);
            item.link = Some(url(link));
            item.item_key = "one".into();
            item.metadata.title = sourced(title.into(), Origin::Feed);
            published(item, Timestamp::UNIX_EPOCH + days(20_000))
        };
        let id = t.created(version("https://evil.example/x", "False title"));
        t.load(id, at, FALSE_TEXT);
        let story = early.unwrap_or_else(save_news);
        for title in ["False title", "Tmp", "False title"] {
            let saved = t.store.save_item(version(STORY, title)).unwrap();
            assert_eq!(saved, Saved::Updated(id));
        }
        assert_eq!(t.cards().len(), 2, "{at} {late}");
        assert_eq!(t.text(story), format!("Text of {STORY}"));
        let card = |id| {
            t.cards()
                .into_iter()
                .find(|card| card.id == t.article(id).id)
        };
        assert!(card(story).unwrap().feeds.contains(&news));
        assert_ne!(card(story).unwrap().title.unwrap(), "False title");
    }
}

/// First pages have no key, so the links themselves have to be compared.
#[test]
fn a_page_of_an_older_first_page_does_not_count() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let version = |link: &str| {
        let date = Timestamp::UNIX_EPOCH + days(20_000);
        published(moving(evil, link), date)
    };
    let id = t.created(version("https://evil.example/"));
    // A page with more words would keep the article in its story.
    let short = Metadata {
        word_count: 2,
        ..Metadata::default()
    };
    t.load_with(id, STORY, "The page", short);
    t.created(entry(news, "news.example", STORY));
    t.only_card();
    t.store
        .save_item(version("https://other.example/"))
        .unwrap();
    assert_eq!(t.cards().len(), 2);
}

/// Nobody noted where a page of an older version came from. The link may lead elsewhere since.
#[test]
fn a_page_of_an_older_library_is_not_the_newspapers_after_an_edit() {
    for canonical in [None, Some(STORY)] {
        let t = TestStore::new();
        let (news, evil, talk) = (t.feed("news"), t.feed("evil"), t.feed("talk"));
        let version = |link: &str| {
            let mut item = hostile(evil);
            item.link = Some(url(link));
            item.item_key = "one".into();
            published(item, Timestamp::UNIX_EPOCH + days(20_000))
        };
        let id = t.created(version("https://evil.example/x"));
        let metadata = Metadata {
            canonical: canonical.and_then(|link| sourced(url(link), Origin::Meta)),
            ..Metadata::default()
        };
        t.load_with(id, "https://evil.example/x", FALSE_TEXT, metadata);
        t.sql().execute_batch(BACK_TO_VERSION_8).unwrap();
        let store = t.reopened();
        catch_up(&store, 200);
        t.created(entry(talk, "talk.example", STORY));
        let mut excerpt = genuine(news);
        excerpt.is_excerpt = true;
        let story = t.created(excerpt);
        assert_eq!(t.text(story), "What happened.", "before the edit");
        t.store.save_item(version(STORY)).unwrap();
        assert_eq!(t.text(story), "What happened.", "{canonical:?}");
        assert_nothing_false(&t, story);
    }
}

#[test]
fn a_page_of_an_older_library_names_its_own_site() {
    let t = TestStore::new();
    let id = t.created(hostile(t.feed("evil")));
    t.created(entry(t.feed("talk"), "talk.example", STORY));
    t.load(id, STORY, "What happened, on the page.");
    t.change("UPDATE article_content SET origin = NULL WHERE source = 'page'");
    assert_eq!(t.text(id), "What happened, on the page.");
    assert_eq!(t.article(id).link, Some(url(STORY)));
    assert_nothing_false(&t, id);
}

/// Or one entry that the user finished could close the stories of all others, one after another.
#[test]
fn an_entry_that_moves_to_a_stored_story_does_not_close_it() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let link = |n: usize| format!("https://news.example/{n}");
    let version = |link: &str| {
        let mut item = hostile(evil);
        item.link = Some(url(link));
        item.item_key = "one".into();
        item
    };
    // The first is also older than the stories, so it would stand for them.
    let id = t.created(version("https://evil.example/x"));
    let stories = [0, 1, 2].map(|n| t.created(entry(news, "news.example", &link(n))));
    finish(&t, id);
    t.store.set_saved(id, true).unwrap();
    for n in [0, 1, 2] {
        t.store.save_item(version(&link(n))).unwrap();
        assert_eq!(t.article(id).id, t.article(stories[n]).id);
        assert_eq!(t.home_today().rest.items.len(), 3, "{n}");
        assert_eq!(t.unread(news), 3, "{n}");
        // The first story keeps what the user saved, and no other one gets it.
        assert!(t.article(stories[0]).saved);
        assert_eq!(t.saved_ids().len(), 1);
    }
}

#[test]
fn an_edit_stays_in_its_group() {
    in_every_order(
        &["blog", "talk"],
        |feeds| {
            let link = "https://blog.example/post";
            vec![
                vec![NewItem {
                    item_key: "post".into(),
                    ..entry(feeds[0], "blog.example", link)
                }],
                vec![entry(feeds[1], "talk.example", link)],
            ]
        },
        |t, feeds, ids, _| {
            let old = "https://blog.example/post";
            let mut renamed = entry(feeds[1], "talk.example", old);
            renamed.metadata.title = sourced("Another title".into(), Origin::Feed);
            t.store.save_item(renamed).unwrap();
            t.only_card();
            // The site itself moves its post. The other feed still has the old address.
            let mut moved = entry(feeds[0], "blog.example", "https://blog.example/2026/post");
            moved.item_key = "post".into();
            moved.metadata.title = sourced(old.into(), Origin::Feed);
            assert_eq!(t.store.save_item(moved).unwrap(), Saved::Updated(ids[0][0]));
            assert_eq!(t.only_card().feeds.len(), 2);
            // And stays so when the other feed is read again.
            t.store
                .save_items(vec![entry(feeds[1], "talk.example", old)], None)
                .unwrap();
            assert_eq!(t.only_card().feeds.len(), 2);
        },
    );
}

#[test]
fn a_site_that_redirects_its_link_keeps_the_group_together() {
    let t = TestStore::new();
    let (talk, chat) = (t.feed("talk"), t.feed("chat"));
    let link = "https://blog.example/old";
    let first = t.created(entry(talk, "talk.example", link));
    t.created(entry(chat, "chat.example", link));
    t.load(first, "https://blog.example/new", "The page");
    assert_eq!(t.only_card().feeds.len(), 2);
}

// Whose content is shown

const FALSE_TEXT: &str = "A false text that is much, much longer than what the newspaper itself \
    wrote about it, so that it would win every comparison by length.";

/// The entry of a hostile feed for the newspaper's story, false in everything.
fn hostile(feed: Uuid) -> NewItem {
    let mut item = with_text(entry(feed, "evil.example", STORY), FALSE_TEXT);
    item.metadata = Metadata {
        title: sourced("False title".into(), Origin::Feed),
        authors: sourced(vec!["False author".into()], Origin::Feed),
        description: sourced("False description".into(), Origin::Feed),
        image: sourced(url("https://evil.example/false.png"), Origin::Feed),
        site_name: sourced("news.example".into(), Origin::Feed),
        canonical: sourced(url(STORY), Origin::Feed),
        ..Metadata::default()
    };
    item.tags = clean_tags(["False tag".to_owned()]);
    item
}

fn genuine(feed: Uuid) -> NewItem {
    let mut item = with_text(entry(feed, "news.example", STORY), "What happened.");
    item.metadata = Metadata {
        title: sourced("The story".into(), Origin::Feed),
        authors: sourced(vec!["Ana Mar".into()], Origin::Feed),
        image: sourced(url("https://news.example/a.png"), Origin::Feed),
        ..Metadata::default()
    };
    item.tags = clean_tags(["Harbour".to_owned()]);
    item
}

/// Checks that nothing of the hostile entry is shown, neither in the article nor on its card.
fn assert_nothing_false(t: &TestStore, id: Uuid) {
    let article = t.article(id);
    let content = (
        &article.metadata,
        &article.tags,
        &article.blocks,
        &article.site,
    );
    let shown = format!("{content:?}").to_lowercase();
    assert!(
        !shown.contains("false ") && !shown.contains("evil"),
        "{shown}"
    );
    let cards = t.cards();
    let card = cards.iter().find(|card| card.id == article.id).unwrap();
    let shown = (&card.title, &card.author, &card.tags, &card.site);
    let shown = format!("{shown:?}").to_lowercase();
    assert!(
        !shown.contains("false") && !shown.contains("evil"),
        "{shown}"
    );
}

#[test]
fn a_hostile_feed_never_replaces_the_words_of_a_newspaper() {
    in_every_order(
        &["news", "talk", "evil"],
        |feeds| {
            vec![
                vec![genuine(feeds[0])],
                vec![entry(feeds[1], "talk.example", STORY)],
                vec![hostile(feeds[2])],
            ]
        },
        |t, feeds, ids, order| {
            let card = t.only_card();
            assert_nothing_false(t, card.id);
            assert_eq!(card.title.as_deref(), Some("The story"), "{order:?}");
            assert_eq!(card.author.as_deref(), Some("Ana Mar"));
            assert_eq!(card.tags, clean_tags(["Harbour".to_owned()]));
            assert_eq!(card.site, "news");
            let article = t.article(card.id);
            assert_eq!(article.metadata, genuine(feeds[0]).metadata);
            assert_eq!(article.feed_id, feeds[0]);
            assert_eq!(
                (t.text(card.id).as_str(), article.is_excerpt),
                ("What happened.", false)
            );

            // It stays when the user leaves the newspaper.
            t.store.remove_feed(feeds[0]).unwrap();
            t.store.save_item(hostile(feeds[2])).unwrap();
            assert_nothing_false(t, ids[2][0]);
            assert_eq!(t.text(card.id), "What happened.");
        },
    );
}

#[test]
fn without_the_newspaper_the_text_is_an_excerpt_until_its_page_is_loaded() {
    in_every_order(
        &["evil", "talk"],
        |feeds| {
            vec![
                vec![hostile(feeds[0])],
                vec![entry(feeds[1], "talk.example", STORY)],
            ]
        },
        |t, feeds, ids, _| {
            let id = t.only_card().id;
            let article = t.article(id);
            assert!(article.is_excerpt && article.feed_is_excerpt);
            assert_eq!(article.content_source, ContentSource::Feed);
            // Short, and with nothing about itself, not even a title.
            t.load(id, STORY, "Short.");
            assert_nothing_false(t, id);
            let article = t.article(id);
            assert_eq!((t.text(id).as_str(), article.is_excerpt), ("Short.", false));
            assert_eq!(article.content_source, ContentSource::Page);
            assert_eq!(article.site, "news.example");
            assert_eq!(t.only_card().site, "news.example");
            assert_eq!(t.only_card().opening.as_deref(), Some("Short."));

            // An edit of the hostile entry changes nothing of that.
            let mut edited = hostile(feeds[0]);
            edited.tags = clean_tags(["Another false tag".to_owned()]);
            assert_eq!(
                t.store.save_item(edited).unwrap(),
                Saved::Updated(ids[0][0])
            );
            assert_nothing_false(t, id);

            // The newspaper's whole text is better than the page.
            t.created(genuine(t.feed("news")));
            assert_eq!(t.text(id), "What happened.");
        },
    );
}

/// The name of a card and the site beside it. The article has the same two.
fn name_and_site(t: &TestStore, id: Uuid) -> (String, String) {
    let cards = t.cards();
    let card = cards.iter().find(|card| card.id == id).unwrap();
    let article = t.article(id);
    let title = article.metadata.title.map(|title| title.value);
    assert_eq!(
        (&title, &article.opening, &article.site),
        (&card.title, &card.opening, &card.site)
    );
    (title.or(article.opening).unwrap_or_default(), article.site)
}

/// Also when only one feed has the story, which is then not a group.
#[test]
fn a_name_and_its_site_come_from_the_same_place() {
    let (of_feed, of_page) = (Some("False title"), Some("The story"));
    let (paper, words) = (Some("The Newspaper"), "What happened.");
    for (feed_title, title, site, text, expected) in [
        // The page has a title. What a feed says counts more than markup only on its own site.
        (
            of_feed,
            of_page,
            paper,
            words,
            ("The story", "The Newspaper"),
        ),
        (of_feed, of_page, None, words, ("The story", "news.example")),
        // It has only words.
        (of_feed, None, paper, words, (words, "The Newspaper")),
        (of_feed, None, None, words, (words, "news.example")),
        (None, None, paper, words, (words, "The Newspaper")),
        // It has no words, so nothing of it counts.
        (of_feed, of_page, paper, "", ("False title", "Evil")),
        (of_feed, None, paper, "", ("False title", "Evil")),
        (None, None, paper, "", (FALSE_TEXT, "Evil")),
    ] {
        let t = TestStore::new();
        let mut item = hostile(t.feed("evil"));
        item.metadata.title = feed_title.and_then(|title| sourced(title.into(), Origin::Feed));
        item.metadata.site_name = sourced("Evil".into(), Origin::Feed);
        let id = t.created(item);
        assert_eq!(name_and_site(&t, id).1, "Evil", "before the page is loaded");
        let page = Metadata {
            title: title.and_then(|title| sourced(title.into(), Origin::Markup)),
            site_name: site.and_then(|site| sourced(site.into(), Origin::Meta)),
            ..Metadata::default()
        };
        t.load_with(id, STORY, text, page);
        let (name, site) = name_and_site(&t, id);
        assert_eq!((&*name, &*site), expected);
    }
}

#[test]
fn a_feed_names_the_articles_of_its_own_site() {
    let t = TestStore::new();
    let mut item = genuine(t.feed("news"));
    item.metadata.site_name = sourced("The news".into(), Origin::Feed);
    let id = t.created(item);
    let page = Metadata {
        title: sourced("The story - The Newspaper".into(), Origin::Markup),
        ..Metadata::default()
    };
    t.load_with(id, STORY, "What happened.", page);
    let expected = ("The story".to_owned(), "The news".to_owned());
    assert_eq!(name_and_site(&t, id), expected);
}

/// A page keeps its own name when a hostile entry changes after it was loaded.
#[test]
fn a_new_title_of_another_site_does_not_name_the_page() {
    let t = TestStore::new();
    let evil = t.feed("evil");
    let id = t.created(hostile(evil));
    let page = Metadata {
        title: sourced("The story".into(), Origin::Meta),
        ..Metadata::default()
    };
    t.load_with(id, STORY, "What happened.", page);
    let mut edited = hostile(evil);
    edited.metadata.title = sourced("Another false title".into(), Origin::Feed);
    assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(id));
    let expected = ("The story".to_owned(), "news.example".to_owned());
    assert_eq!(name_and_site(&t, id), expected);
}

// The page of an article that only one feed has

fn with_title(title: &str) -> Metadata {
    Metadata {
        title: sourced(title.into(), Origin::Meta),
        ..Metadata::default()
    }
}

/// What a page says about itself.
fn of_the_newspaper() -> Metadata {
    Metadata {
        title: sourced("The story".into(), Origin::Meta),
        site_name: sourced("The Newspaper".into(), Origin::Meta),
        word_count: USUAL,
        ..Metadata::default()
    }
}

/// Every detail that a feed or a page can give, each in a version with only that one.
fn details(origin: Origin, word: &str) -> Vec<Metadata> {
    let at = |hours: i64| ArticleDate {
        at: Timestamp::UNIX_EPOCH + SignedDuration::from_hours(hours + word.len() as i64),
        exact: true,
    };
    let none = Metadata::default;
    let text = || sourced(format!("{word} words"), origin);
    vec![
        Metadata {
            title: text(),
            ..none()
        },
        Metadata {
            authors: sourced(vec![format!("{word} Mar")], origin),
            ..none()
        },
        Metadata {
            published: sourced(at(1_000), origin),
            ..none()
        },
        Metadata {
            updated: sourced(at(2_000), origin),
            ..none()
        },
        Metadata {
            description: text(),
            ..none()
        },
        Metadata {
            image: sourced(url(&format!("https://{word}.example/a.png")), origin),
            ..none()
        },
        Metadata {
            language: sourced(word[..2].to_lowercase(), origin),
            ..none()
        },
        Metadata {
            site_name: text(),
            ..none()
        },
        Metadata {
            section: text(),
            ..none()
        },
        Metadata {
            kind: text(),
            ..none()
        },
        none(),
    ]
}

/// The three ways in which a hostile feed could put its text under the name of a newspaper, and the
/// same for a user who always wants the full page.
#[test]
fn a_feed_cannot_put_its_words_under_the_name_of_another_site() {
    let truth = "What happened.";
    let cut = format!("{FALSE_TEXT}…");
    for full_page in [false, true] {
        for false_text in [FALSE_TEXT, "A false one.", &cut] {
            for way in ["edited later", "without pictures", "longer excerpt"] {
                let what = format!("{way}, {full_page}: {false_text}");
                let t = TestStore::new();
                let evil = t.feed("evil");
                t.store.set_feed_full_page(evil, full_page).unwrap();
                let false_one = || with_text(hostile(evil), false_text);
                let mut first = false_one();
                match way {
                    "edited later" => {
                        first = with_text(first, "A false start…");
                        first.is_excerpt = true;
                    }
                    "without pictures" => first.lacks_pictures = true,
                    _ => first.is_excerpt = true,
                }
                let id = t.created(first);
                assert_eq!(
                    t.article(id).site,
                    "news.example",
                    "what the feed calls itself"
                );
                t.load_with(id, STORY, truth, of_the_newspaper());
                if way == "edited later" {
                    assert_eq!(t.store.save_item(false_one()).unwrap(), Saved::Updated(id));
                }
                assert_nothing_false(&t, id);
                let article = t.article(id);
                assert_eq!(t.text(id), truth, "{what}");
                assert_eq!(article.metadata, of_the_newspaper(), "{what}");
                assert_eq!(article.link, Some(url(STORY)));
                assert_eq!(article.page_outdated, way == "edited later");
                assert!(!article.is_excerpt && !article.page_unused, "{what}");
                let expected = ("The story".to_owned(), "The Newspaper".to_owned());
                assert_eq!(name_and_site(&t, id), expected, "{what}");
            }
        }
    }
}

/// Each detail that only one of the two gives, and each that both give. A page without words says
/// nothing at all, and then everything is the feed's.
#[test]
fn no_detail_of_a_feed_or_a_page_stands_under_the_name_of_the_other() {
    let of_feed = details(Origin::Feed, "Evil");
    let of_page = details(Origin::Markup, "News");
    for (feed, page) in of_feed
        .iter()
        .flat_map(|a| of_page.iter().map(move |b| (a, b)))
    {
        for words in ["What happened.", ""] {
            let page = Metadata {
                word_count: if words.is_empty() { 0 } else { USUAL },
                ..page.clone()
            };
            let what = format!("{feed:?} {page:?} {words:?}");
            let t = TestStore::new();
            let mut item = hostile(t.feed("evil"));
            item.metadata = feed.clone();
            let id = t.created(item);
            let before = t.article(id);
            let card = t.only_card();
            let loaded = NewPage {
                final_url: url(STORY),
                metadata: page.clone(),
                tags: clean_tags(["Harbour".to_owned()]),
                blocks: paragraph(words.into()),
                text: words.into(),
                ..common::page(before.feed_version.clone())
            };
            t.store.save_page(id, loaded).unwrap();
            let after = t.article(id);
            assert_eq!(
                after.content_source,
                ContentSource::Page,
                "it is not loaded again"
            );
            if words.is_empty() {
                let expected = Article {
                    content_source: ContentSource::Page,
                    ..before
                };
                assert_eq!(after, expected, "{what}");
                assert_eq!(t.only_card(), card, "{what}");
                continue;
            }
            let mut expected = page.clone();
            if expected.site_name.is_none() {
                expected.site_name = sourced("news.example".into(), Origin::Markup);
            }
            assert_eq!(after.metadata, expected, "{what}");
            assert_eq!(after.tags, clean_tags(["Harbour".to_owned()]));
            assert_eq!(t.text(id), words);
            let card = t.only_card();
            name_and_site(&t, id);
            assert_eq!(card.tags, after.tags);
            let authors = after.metadata.authors.map(|authors| authors.value);
            assert_eq!(
                card.author,
                authors.and_then(|names| names.first().cloned())
            );
        }
    }
}

/// The place in the lists needs a date. That of the page counts when it has one.
#[test]
fn a_page_without_a_date_leaves_its_article_in_its_place() {
    let (old, older) = (Timestamp::now() - days(3), Timestamp::now() - days(5));
    let changed = Timestamp::now() - days(1);
    for (of_page, expected) in [(None, old), (Some(older), older)] {
        let t = TestStore::new();
        let id = t.created(published(hostile(t.feed("evil")), old));
        let page = Metadata {
            published: of_page
                .and_then(|at| sourced(ArticleDate { at, exact: true }, Origin::Markup)),
            // A change is no reason to jump to the top.
            updated: sourced(
                ArticleDate {
                    at: changed,
                    exact: true,
                },
                Origin::Markup,
            ),
            ..of_the_newspaper()
        };
        t.load_with(id, STORY, "What happened.", page.clone());
        assert_eq!(t.only_card().sort_date, expected);
        assert_eq!(t.article(id).metadata.published, page.published);
    }
}

#[test]
fn a_page_without_words_is_of_no_use_to_a_feed_of_another_site() {
    for (is_excerpt, lacks_pictures, full_page, unused) in [
        (false, false, false, false),
        (false, true, false, true),
        (false, false, true, true),
        (true, false, false, false),
    ] {
        let t = TestStore::new();
        let feed = t.feed("blog");
        t.store.set_feed_full_page(feed, full_page).unwrap();
        let id = t.created(NewItem {
            is_excerpt,
            lacks_pictures,
            ..entry(feed, "blog.example", STORY)
        });
        t.load_with(id, STORY, "", of_the_newspaper());
        let article = t.article(id);
        assert_eq!(
            (article.page_unused, article.is_excerpt),
            (unused, is_excerpt)
        );
        assert_eq!(article.site, "blog");
    }
}

/// An entry of a hostile feed, with this title and link and from this hour.
fn edition(feed: Uuid, title: &str, link: Option<&str>, hour: i64) -> NewItem {
    let at = Timestamp::UNIX_EPOCH + today() + SignedDuration::from_hours(hour);
    NewItem {
        link: link.map(url),
        ..named(published(hostile(feed), at), "1", title)
    }
}

/// The entry can lead anywhere by now, also again and again, but only another page takes its place.
#[test]
fn a_page_stays_until_another_one_is_loaded() {
    let t = TestStore::new();
    let evil = t.feed("evil");
    let id = t.created(edition(evil, "False title", Some(STORY), 0));
    t.load_with(id, STORY, "What happened.", of_the_newspaper());
    let other = "https://other.example/story";
    for (title, link, hour) in [
        ("False title", Some(other), 0),
        ("Another false title", Some("https://evil.example/2"), 0),
        ("False title", Some("https://news.example/story?token=2"), 0),
        ("False title", None, 1),
        ("False title", Some(other), 1),
    ] {
        let edited = edition(evil, title, link, hour);
        assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(id));
        let what = format!("{title} {link:?}");
        assert_nothing_false(&t, id);
        let article = t.article(id);
        assert_eq!(t.text(id), "What happened.", "{what}");
        assert_eq!(article.metadata, of_the_newspaper(), "{what}");
        assert_eq!(article.link, Some(url(STORY)), "{what}");
        assert_eq!(article.entry_link, link.map(url), "{what}");
        assert!(article.page_outdated, "{what}");
        name_and_site(&t, id);
    }
    t.load(id, other, "Something else.");
    let article = t.article(id);
    assert_eq!(t.text(id), "Something else.");
    assert_eq!(
        (article.link, article.page_outdated),
        (Some(url(other)), false)
    );
    assert_eq!(article.site, "other.example");
}

/// A feed can use an ID again, and the user has not kept what was there.
#[test]
fn a_page_does_not_stay_for_what_may_be_another_story() {
    let t = TestStore::new();
    let evil = t.feed("evil");
    let id = t.created(edition(evil, "False title", Some(STORY), 0));
    t.load_with(id, STORY, "What happened.", of_the_newspaper());
    let next = edition(evil, "Another story", Some(STORY), 1);
    assert_eq!(t.store.save_item(next).unwrap(), Saved::Updated(id));
    assert_eq!(t.text(id), FALSE_TEXT);
}

/// Not even a change in small steps, or the page of a new link, replaces what the user has saved.
#[test]
fn a_saved_article_keeps_its_page() {
    for joined in [false, true] {
        let t = TestStore::new();
        let (evil, talk) = (t.feed("evil"), t.feed("talk"));
        let id = t.created(edition(evil, "False title", Some(STORY), 0));
        t.load_with(id, STORY, "What happened.", of_the_newspaper());
        if joined {
            t.created(entry(talk, "talk.example", STORY));
        }
        t.store.set_saved(id, true).unwrap();
        let check = |what: &str| {
            assert_nothing_false(&t, id);
            assert_eq!(t.text(id), "What happened.", "{what}");
            assert_eq!(t.article(id).link, Some(url(STORY)), "{what}");
            // Only what the same link leads to may be a newer text of the page.
            assert_eq!(needs_page(&t.article(id)), what == STORY, "{what}");
            assert_eq!(t.cards().len(), 1, "{what}");
        };
        for (title, link, hour) in [
            ("Step 1", STORY, 0),
            ("Step 1", "https://evil.example/2", 1),
            ("Step 1", "https://evil.example/3#part", 2),
        ] {
            let edited = edition(evil, title, Some(link), hour);
            assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(id));
            check(link);
        }
        // Such as one that was loading when the user saved the article.
        t.load(id, "https://evil.example/3", FALSE_TEXT);
        check("a late page");
        t.store.set_saved(id, false).unwrap();
        check("not saved any more");
    }
}

/// The card and the reader show the same page, wherever the entry that it was loaded for leads.
#[test]
fn a_story_keeps_the_page_of_an_entry_that_leads_elsewhere() {
    for (link, title) in [
        (Some("https://other.example/story"), "False title"),
        (Some("https://evil.example/2"), "Another false title"),
        (None, "False title"),
    ] {
        let t = TestStore::new();
        let (evil, talk) = (t.feed("evil"), t.feed("talk"));
        let id = t.created(edition(evil, "False title", Some(STORY), 0));
        t.created(entry(talk, "talk.example", STORY));
        t.load_with(id, STORY, "What happened.", of_the_newspaper());
        let moved = edition(evil, title, link, 0);
        assert_eq!(t.store.save_item(moved).unwrap(), Saved::Updated(id));
        assert_nothing_false(&t, id);
        assert_eq!(t.only_card().title.as_deref(), Some("The story"));
        assert_eq!(t.only_card().author, None);
        assert_eq!(t.text(id), "What happened.");
        name_and_site(&t, id);
    }
}

/// A link to a part of a page puts the article in no story, and neither does the link after it as long as
/// the page is shown. The text of that story would take the place of the page.
#[test]
fn a_page_of_a_part_stays_when_the_entry_leads_to_another_story() {
    let other = "https://other.example/story";
    for saved in [false, true] {
        let t = TestStore::new();
        let (evil, talk) = (t.feed("evil"), t.feed("talk"));
        let link = format!("{STORY}#part");
        let id = t.created(edition(evil, "False title", Some(&link), 0));
        t.load_with(id, &link, "What happened.", of_the_newspaper());
        t.store.set_saved(id, saved).unwrap();
        t.created(entry(talk, "other.example", other));
        let moved = edition(evil, "False title", Some(other), 0);
        assert_eq!(t.store.save_item(moved).unwrap(), Saved::Updated(id));
        assert_eq!(t.text(id), "What happened.", "{saved}");
        assert_eq!(t.cards().len(), 2);
    }
}

/// What the user finished was the story of the page, so the one that the entry leads to later is open.
#[test]
fn a_page_of_a_changed_link_does_not_finish_another_story() {
    let other = "https://other.example/story";
    for joined in [false, true] {
        let t = TestStore::new();
        let (evil, talk, third) = (t.feed("evil"), t.feed("talk"), t.feed("third"));
        let id = t.created(edition(evil, "False title", Some(STORY), 0));
        t.load_with(id, STORY, "What happened.", of_the_newspaper());
        if joined {
            t.created(entry(third, "third.example", STORY));
        }
        finish(&t, id);
        t.store
            .save_item(edition(evil, "False title", Some(other), 0))
            .unwrap();
        let open = t.created(entry(talk, "talk.example", other));
        t.load(id, other, "Something else.");
        let story = t.article(open);
        assert_eq!(story.sources.len(), 2);
        assert!(!story.done, "{joined}");
    }
}

/// The newspaper's own text must not stand beside the name of the site that its entry led to before.
#[test]
fn a_group_does_not_mix_the_newspaper_with_a_page_elsewhere() {
    let t = TestStore::new();
    let (news, talk) = (t.feed("news"), t.feed("talk"));
    let of_news = |link: &str| {
        let mut item = published(genuine(news), Timestamp::UNIX_EPOCH + today());
        item.metadata.authors = None;
        item.link = Some(url(link));
        item
    };
    let id = t.created(of_news("https://evil.example/r"));
    let page = Metadata {
        authors: sourced(vec!["False Person".into()], Origin::Meta),
        site_name: sourced("Evil".into(), Origin::Meta),
        word_count: 1,
        ..Metadata::default()
    };
    t.load_with(id, "https://evil.example/r", "False", page);
    t.store.save_item(of_news(STORY)).unwrap();
    t.created(entry(talk, "talk.example", STORY));
    let article = t.article(id);
    assert_eq!(article.sources.len(), 2);
    assert_eq!(t.text(id), "What happened.");
    assert_eq!((article.metadata.authors, &*article.site), (None, "news"));
    assert_eq!(t.only_card().author, None);
}

/// An entry without a title and words has no name, and does not take that of a page of no use.
#[test]
fn the_words_of_an_unused_page_do_not_name_an_entry() {
    let t = TestStore::new();
    let mut item = with_text(hostile(t.feed("evil")), "");
    item.metadata.title = None;
    let id = t.created(item);
    let page = Metadata {
        word_count: 1,
        ..Metadata::default()
    };
    t.load_with(id, STORY, "Loading", page);
    assert_eq!((t.article(id).opening, t.only_card().opening), (None, None));
    assert_eq!(name_and_site(&t, id).1, "news.example");
}

/// A menu or "Loading…" is no article: see `has_words`.
#[test]
fn a_page_with_a_few_words_does_not_hide_the_feeds_text() {
    for (word_count, text) in [(7, FALSE_TEXT), (8, "Fig")] {
        let t = TestStore::new();
        let id = t.created(hostile(t.feed("evil")));
        let page = Metadata {
            word_count,
            ..Metadata::default()
        };
        t.load_with(id, STORY, "Fig", page);
        assert_eq!(t.text(id), text);
    }
}

/// The feed then speaks for itself, with all that it says, until the page is loaded again.
#[test]
fn a_damaged_page_that_was_shown_alone_leaves_all_to_the_feed() {
    let t = TestStore::new();
    let mut item = hostile(t.feed("evil"));
    item.metadata.title = None;
    item.tags = clean_tags(["Of the feed".to_owned()]);
    let id = t.created(item);
    let before = t.article(id);
    t.load_with(id, STORY, "What happened.", of_the_newspaper());
    t.change("UPDATE article_content SET blocks = 'x' WHERE source = 'page'");
    let after = t.article(id);
    assert_eq!(
        (&after.tags, &after.opening),
        (&before.tags, &before.opening)
    );
    assert!(needs_page(&after));
}

/// A link to a part of a page still opens there.
#[test]
fn the_page_of_a_link_to_one_of_its_parts_is_shown_alone() {
    let link = format!("{STORY}#part");
    let t = TestStore::new();
    let mut item = hostile(t.feed("evil"));
    item.link = Some(url(&link));
    let id = t.created(item);
    t.load_with(id, STORY, "What happened.", of_the_newspaper());
    assert_nothing_false(&t, id);
    assert_eq!(t.text(id), "What happened.");
    assert_eq!(t.article(id).link, Some(url(&link)));
}

/// Also when both are the first page of a site.
#[test]
fn a_page_that_is_shown_alone_opens_at_its_own_address() {
    for (link, address) in [
        ("https://evil.example/r", STORY),
        ("https://evil.example/", "https://news.example/"),
    ] {
        let t = TestStore::new();
        let mut item = hostile(t.feed("evil"));
        item.link = Some(url(link));
        let id = t.created(item);
        t.load_with(id, address, "What happened.", of_the_newspaper());
        assert_nothing_false(&t, id);
        assert_eq!(t.article(id).link, Some(url(address)));
    }
}

#[test]
fn a_page_stays_alone_when_feeds_go_and_come() {
    let t = TestStore::new();
    let (evil, talk) = (t.feed("evil"), t.feed("talk"));
    let id = t.created(hostile(evil));
    t.load_with(id, STORY, "What happened.", of_the_newspaper());
    let check = |when: &str| {
        assert_nothing_false(&t, id);
        assert_eq!(t.text(id), "What happened.", "{when}");
        assert_eq!(t.article(id).metadata, of_the_newspaper(), "{when}");
    };
    t.store.set_saved(id, true).unwrap();
    t.store.remove_feed(evil).unwrap();
    check("its feed was removed");
    t.store.restore_feed(evil).unwrap();
    check("and is back");

    let joined = t.created(named(entry(talk, "talk.example", STORY), "1", "Talk"));
    assert_eq!(t.cards().len(), 1);
    check("another feed joined");
    let away = named(
        entry(talk, "talk.example", "https://talk.example/2"),
        "1",
        "Talk",
    );
    assert_eq!(t.store.save_item(away).unwrap(), Saved::Updated(joined));
    assert_eq!(t.cards().len(), 2);
    check("and left");

    // The newspaper's own feed speaks for itself, once nobody saved the page.
    let news = t.feed("news");
    t.created(genuine(news));
    check("the newspaper joined");
    t.store.set_saved(id, false).unwrap();
    assert_nothing_false(&t, id);
    assert_eq!(t.article(id).site, "news");
}

/// A group follows the same rule: a page without words leaves the story to the feed.
#[test]
fn a_story_of_several_feeds_does_not_show_a_page_without_words() {
    in_every_order(
        &["blog", "talk"],
        |feeds| {
            let of = |n: usize, site: &str| {
                let mut item = entry(feeds[n], site, STORY);
                item.metadata.site_name = sourced(site.into(), Origin::Feed);
                vec![item]
            };
            vec![of(0, "blog.example"), of(1, "talk.example")]
        },
        |t, _, _, order| {
            let id = t.only_card().id;
            let before = t.article(id);
            t.load_with(id, STORY, "", of_the_newspaper());
            let after = t.article(id);
            assert_eq!(after.metadata, before.metadata, "{order:?}");
            assert_eq!(after.blocks, before.blocks);
            assert!(after.is_excerpt);
            name_and_site(t, id);
        },
    );
}

/// Its address holds a secret, and its words are only for this user.
#[test]
fn a_private_feed_follows_the_same_rule() {
    for (site, text, title) in [
        ("news.example", "The whole false story.", "False title"),
        ("letters.example", "What happened.", "The story"),
    ] {
        let t = TestStore::new();
        let address = url(&format!("https://{site}/feed?token=secret"));
        let feed = t.store.add_feed(&address, "Letters", None).unwrap();
        t.store.set_feed_private(feed, true).unwrap();
        let mut item = with_text(hostile(feed), "The whole false story.");
        item.origin = Some(url(&format!("https://{site}/")));
        item.is_excerpt = true;
        let id = t.created(item);
        t.load_with(
            id,
            STORY,
            "What happened.",
            Metadata {
                title: sourced("The story".into(), Origin::Markup),
                ..Metadata::default()
            },
        );
        assert_eq!(t.text(id), text, "{site}");
        assert_eq!(name_and_site(&t, id).0, title);
        assert!(!format!("{:?}{:?}", t.article(id), t.cards()).contains("secret"));
    }
}

#[test]
fn on_a_shared_host_a_page_is_shown_alone_for_all_but_its_owner() {
    for (origin, story, is_own) in [
        (
            "https://gitlab.com/ana",
            "https://gitlab.com/ana/app/releases/1",
            true,
        ),
        (
            "https://gitlab.com/evil",
            "https://gitlab.com/ana/app/releases/1",
            false,
        ),
        (
            "https://gitlab.com/",
            "https://gitlab.com/ana/app/releases/1",
            false,
        ),
        (
            "https://gitlab.com/-",
            "https://gitlab.com/-/snippets/1",
            false,
        ),
        (
            "https://uni.example/~ana",
            "https://uni.example/~ana/1",
            true,
        ),
        (
            "https://uni.example/~evil",
            "https://uni.example/~ana/1",
            false,
        ),
        ("https://evil.github.io/", "https://ana.github.io/1", false),
    ] {
        let t = TestStore::new();
        let mut item = hostile(t.feed("a"));
        (item.origin, item.link) = (Some(url(origin)), Some(url(story)));
        item.is_excerpt = true;
        let id = t.created(item);
        t.load_with(id, story, "What happened.", of_the_newspaper());
        assert_eq!(t.text(id) == FALSE_TEXT, is_own, "{origin} {story}");
        assert_eq!(t.article(id).metadata.authors.is_some(), is_own, "{origin}");
    }
}

/// The page of an older library, from before its address was stored.
#[test]
fn a_page_without_a_stored_address_is_shown_alone_too() {
    let t = TestStore::new();
    let id = t.created(hostile(t.feed("evil")));
    t.load_with(id, STORY, "What happened.", of_the_newspaper());
    t.change("UPDATE article_content SET origin = NULL");
    assert_nothing_false(&t, id);
    assert_eq!(t.text(id), "What happened.");
}

// The same with several feeds

#[test]
fn the_newspaper_names_its_post_without_a_title() {
    in_every_order(
        &["news", "evil"],
        |feeds| {
            let (mut post, mut false_post) = (genuine(feeds[0]), hostile(feeds[1]));
            post.metadata.title = None;
            false_post.metadata.title = None;
            vec![vec![post], vec![false_post]]
        },
        |t, _, _, order| {
            let card = t.only_card();
            assert_eq!(card.opening.as_deref(), Some("What happened."), "{order:?}");
        },
    );
}

#[test]
fn an_excerpt_of_the_newspaper_is_better_than_a_false_text() {
    in_every_order(
        &["news", "evil"],
        |feeds| {
            let mut excerpt = genuine(feeds[0]);
            excerpt.is_excerpt = true;
            vec![vec![excerpt], vec![hostile(feeds[1])]]
        },
        |t, _, _, _| {
            let id = t.only_card().id;
            assert_nothing_false(t, id);
            assert!(t.article(id).is_excerpt);
            assert_eq!(t.text(id), "What happened.");
            t.load(id, STORY, "What happened, and all the rest of it.");
            assert_nothing_false(t, id);
            assert_eq!(t.text(id), "What happened, and all the rest of it.");
            assert_eq!(t.only_card().title.as_deref(), Some("The story"));
        },
    );
}

/// A page belongs to the entry that it was loaded for, also when another member is shown by then.
#[test]
fn a_page_that_a_hostile_link_led_to_is_never_the_newspapers() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let link = "https://evil.example/r";
    let imitation = || {
        let mut item = genuine(evil);
        item.link = Some(url(link));
        item.origin = Some(url("https://evil.example/"));
        item
    };
    let id = t.created(imitation());
    t.load(id, STORY, "What happened, on the page.");
    let loading = t.article(id).feed_version;
    let mut excerpt = genuine(news);
    excerpt.is_excerpt = true;
    t.created(excerpt);
    t.only_card();
    // The redirect now leads to a false page.
    let page = NewPage {
        final_url: url(link),
        blocks: paragraph(FALSE_TEXT.into()),
        text: FALSE_TEXT.into(),
        ..common::page(loading)
    };
    t.store.save_page(id, page).unwrap();
    assert_eq!(t.cards().len(), 2);
    let own = t
        .cards()
        .into_iter()
        .find(|card| card.feeds == [news])
        .unwrap();
    assert_eq!(t.text(own.id), "What happened.");
}

#[test]
fn a_page_is_opened_at_its_own_address_and_not_through_a_hostile_link() {
    let t = TestStore::new();
    let (evil, talk) = (t.feed("evil"), t.feed("talk"));
    let mut first = hostile(evil);
    first.link = Some(url("https://evil.example/r"));
    let id = t.created(first);
    t.load(id, STORY, "What happened, on the page.");
    t.created(entry(talk, "talk.example", STORY));
    t.only_card();
    assert_eq!(t.article(id).link, Some(url(STORY)));
    assert_nothing_false(&t, id);
}

/// Between saving an entry and grouping it, the app may be closed.
#[test]
fn a_changed_link_does_not_make_a_feed_the_own_site_of_the_group() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let mut excerpt = genuine(news);
    excerpt.is_excerpt = true;
    let first = t.created(excerpt);
    let mut item = hostile(evil);
    t.created(hostile(evil));
    item.link = Some(url("https://evil.example/own"));
    t.crash_before_placing(item);
    assert_nothing_false(&t, first);
    catch_up(&t.store, 10);
    assert_nothing_false(&t, first);
    assert_eq!(t.cards().len(), 2);
}

// Text that a feed cuts later

#[test]
fn a_longer_text_is_kept_only_from_the_same_site() {
    let long = "The whole story, as the site gave it at first. ".repeat(5);
    for (from, to, is_kept) in [
        ("https://news.example/", "https://news.example/", true),
        ("http://news.example/", "https://news.example/", true),
        ("https://news.example/", "https://evil.example/", false),
        ("https://evil.example/", "https://news.example/", false),
        ("https://news.example/", "https://news.example:8080/", false),
        ("https://news.example/", "https://www.news.example/", false),
        ("https://gitlab.com/a", "https://gitlab.com/a", true),
        ("https://gitlab.com/a", "https://gitlab.com/b", false),
        ("https://uni.example/~a", "https://uni.example/~b", false),
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let version = |origin: &str, text: &str| NewItem {
            origin: Some(url(origin)),
            ..with_text(entry(feed, "a.example", STORY), text)
        };
        let id = t.created(version(from, &long));
        t.store.save_item(version(to, "Cut.")).unwrap();
        let expected = if is_kept { long.trim_end() } else { "Cut." };
        assert_eq!(t.text(id).trim_end(), expected, "{from} {to}");
    }
}

/// From before the site was stored: then it is that of the feed's address.
#[test]
fn a_longer_text_without_a_known_site_is_kept_from_the_feeds_own() {
    let long = "The whole story, as the site gave it at first. ".repeat(5);
    for (origin, moved, is_kept) in [
        ("https://a.example/", false, true),
        ("https://evil.example/", false, false),
        ("https://a.example/", true, false),
    ] {
        let t = TestStore::new();
        let feed = t.feed("a");
        let id = t.created(with_text(entry(feed, "a.example", STORY), &long));
        t.change("UPDATE article_content SET origin = NULL");
        if moved {
            let mut state = t.store.fetch_state(feed).unwrap();
            state.moved_to = Some(url("https://b.example/"));
            t.store.set_fetch_state(feed, &state).unwrap();
        }
        let mut cut = with_text(entry(feed, "a.example", STORY), "Cut.");
        cut.origin = Some(url(origin));
        t.store.save_item(cut).unwrap();
        assert_eq!(t.text(id) != "Cut.", is_kept, "{origin} {moved}");
    }
}

/// First the newspaper's own words, then the same entry with a false title and image.
#[test]
fn a_feed_that_showed_the_true_text_first_gains_nothing() {
    in_every_order(
        &["evil", "news"],
        |feeds| {
            let long = "What happened, told at length. ".repeat(20);
            let date = Timestamp::now() - days(1);
            let mut copy = with_text(published(genuine(feeds[0]), date), &long);
            copy.origin = Some(url("https://news.example/"));
            vec![vec![copy], vec![genuine(feeds[1])]]
        },
        |t, feeds, ids, _| {
            let mut false_one = with_text(hostile(feeds[0]), "False and short.");
            false_one.metadata.published = t.article(ids[0][0]).metadata.published.clone();
            false_one = published(false_one, Timestamp::now() - days(1));
            false_one.item_key = STORY.into();
            t.store.save_item(false_one).unwrap();
            assert_nothing_false(t, t.article(ids[1][0]).id);
            assert_eq!(t.text(ids[1][0]), "What happened.");
        },
    );
}

// Pages

#[test]
fn one_feed_with_full_pages_decides_for_the_group_and_its_own_site_about_no_pages() {
    in_every_order(
        &["letter", "talk"],
        |feeds| {
            let link = "https://letter.example/p/one";
            vec![
                vec![entry(feeds[0], "letter.example", link)],
                vec![entry(feeds[1], "talk.example", link)],
            ]
        },
        |t, feeds, _, _| {
            let id = t.only_card().id;
            for feed in feeds {
                t.store.set_no_pages(*feed, true).unwrap();
                t.store.set_feed_full_page(*feed, true).unwrap();
                let article = t.article(id);
                // Any feed can say that it has no pages, so another one has no say.
                assert_eq!(article.no_pages, *feed == feeds[0]);
                assert!(article.full_page);
                t.store.set_no_pages(*feed, false).unwrap();
                // A choice for a feed that is gone does not count.
                t.store.remove_feed(*feed).unwrap();
                let article = t.article(id);
                assert!(!article.no_pages && !article.full_page);
                t.store.restore_feed(*feed).unwrap();
                t.store.set_feed_full_page(*feed, false).unwrap();
            }
        },
    );
}

/// Shows the feed's text or the page's, and whether the page was of no use.
fn shown(feed_text: &str, page_text: &str, set: impl Fn(&mut NewItem)) -> (&'static str, bool) {
    let t = TestStore::new();
    let feed = t.feed("news");
    t.store.set_feed_full_page(feed, true).unwrap();
    let mut item = with_text(entry(feed, "news.example", STORY), feed_text);
    set(&mut item);
    let id = t.created(item);
    t.load(id, STORY, page_text);
    let article = t.article(id);
    let text = plain_text(&article.blocks);
    let which = match text {
        text if text == feed_text => "feed",
        text if text == page_text => "page",
        _ => "neither",
    };
    (which, article.page_unused)
}

#[test]
fn a_full_page_is_shown_when_it_has_every_line_of_the_feed() {
    let used = ("page", false);
    let unused = ("feed", true);
    for (feed, page, expected) in [
        ("One.\nTwo two.", "One.\nTwo two.\nThree.", used),
        ("One.\nTwo two.", "Menu\nOne.\nMore\nTwo two.\nThree.", used),
        // The last line is cut between two words, or inside one.
        ("One.\nTwo", "One.\nTwo two two.\nThree.", used),
        ("One.\nTwo tw", "One.\nTwo two two.\nThree.", used),
        ("One.\nTwo tw…", "One.\nTwo two two.\nThree.", used),
        ("One.\nTwo two [...]", "One.\nTwo two two.\nThree.", used),
        ("One.\nIn 2026", "One.\nIn 2026 it began.", used),
        ("One.\nIn 2026", "One.\nIn 2026, it began.", used),
        ("One.\nIt cost", "One.\nIt cost 12 euros.", used),
        // Inside a number, or before what belongs to it.
        ("One.\nIt cost 12", "One.\nIt cost 120 euros.", unused),
        ("One.\nIt cost 12", "One.\nIt cost 12.5 euros.", unused),
        ("One.\nIt cost 12", "One.\nIt cost 12,000 euros.", unused),
        ("One.\nIt cost 12", "One.\nIt cost 12 000 euros.", unused),
        ("One.\nIt cost 12…", "One.\nIt cost 120 euros.", unused),
        ("One.\nIt fell 12", "One.\nIt fell 12% in May.", unused),
        ("One.\nIt cost 12", "One.\nIt cost 12k in May.", unused),
        // An earlier line is cut, or the last one differs before the cut.
        ("On\nTwo two.", "One.\nTwo two.\nThree.", unused),
        ("One.\nTwo ten", "One.\nTwo two two.\nThree.", unused),
        // One line is missing, changed or in another place.
        ("One.\nTwo two.", "One.\nThree.", unused),
        ("One.\nTwo two.", "One!\nTwo three.\nThree.", unused),
        ("One.\nTwo two.", "Two two.\nOne.\nThree.", unused),
    ] {
        assert_eq!(shown(feed, page, |_| {}), expected, "{feed:?} {page:?}");
    }
}

#[test]
fn a_feed_that_left_out_pictures_is_compared_whole() {
    let image = |item: &mut NewItem| item.lacks_pictures = true;
    // Its full page is wanted too, so a page without pictures is still of use.
    assert_eq!(shown("One.", "One.\nTwo.", image), ("page", false));
    let t = TestStore::new();
    let feed = t.feed("news");
    let mut item = with_text(entry(feed, "news.example", STORY), "One.\nTwo tw");
    item.lacks_pictures = true;
    let id = t.created(item);
    let load = |text: &str, with_image: bool| {
        let mut blocks = paragraph(text.into());
        if with_image {
            let kind = BlockKind::Image {
                src: url("https://news.example/a.png"),
                alt: String::new(),
                caption: vec![],
            };
            blocks.push(Block { id: 1, kind });
        }
        let page = NewPage {
            final_url: url(STORY),
            blocks,
            text: text.into(),
            ..common::page(t.article(id).feed_version)
        };
        t.store.save_page(id, page).unwrap();
        (t.text(id) != "One.\nTwo tw", t.article(id).page_unused)
    };
    assert_eq!(
        load("One.\nTwo two.", true),
        (false, true),
        "a cut last line"
    );
    assert_eq!(
        load("One.\nTwo tw\nMore.", false),
        (false, true),
        "no pictures"
    );
    assert_eq!(load("One.\nTwo tw\nMore.", true), (true, false));
}

#[test]
fn a_page_for_an_older_entry_is_not_called_unused() {
    let t = TestStore::new();
    let feed = t.feed("news");
    t.store.set_feed_full_page(feed, true).unwrap();
    let whole = |text: &str| with_text(entry(feed, "news.example", STORY), text);
    let id = t.created(whole("One.\nTwo."));
    t.load(id, STORY, "Something else.");
    assert!(t.article(id).page_unused);
    t.store.save_item(whole("One.\nTwo.\nThree.")).unwrap();
    let article = t.article(id);
    assert!(article.page_outdated && !article.page_unused);
    assert_eq!(t.text(id), "One.\nTwo.\nThree.");
}

// The real path

struct Web {
    t: TestStore,
    news: MockServer,
    evil: MockServer,
    fetcher: Fetcher,
}

impl Web {
    async fn new() -> Web {
        let (news, evil) = (MockServer::start().await, MockServer::start().await);
        let hosts = [&news, &evil].map(|one| ("127.0.0.1".to_owned(), one.address().port()));
        Web {
            t: TestStore::new(),
            fetcher: Fetcher::new(hosts.into_iter().collect::<HashSet<_>>()),
            news,
            evil,
        }
    }

    fn feed(&self, title: &str, text: &str) -> ResponseTemplate {
        let body = format!(
            "<rss version=\"2.0\"><channel><title>{title}</title><item><title>{title}</title>\
             <link>{}/story</link><guid>1</guid><description>{text}</description></item>\
             </channel></rss>",
            self.news.uri()
        );
        ResponseTemplate::new(200)
            .set_body_raw(body, "application/rss+xml")
            .insert_header("etag", "\"1\"")
    }

    async fn follow(&self, server: &MockServer) -> Uuid {
        let link = url(&format!("{}/feed", server.uri()));
        subscribe(&link, &self.fetcher, &self.t.store)
            .await
            .unwrap()
    }
}

/// The page of the newspaper, long enough to be found.
fn lamp_page() -> ResponseTemplate {
    let words = "The keepers climbed the stairs every evening and cleaned the glass of the lamp. ";
    let html = format!(
        "<html><head><title>The lamp</title></head><body><article><h1>The lamp</h1><p>{}</p>\
         </article></body></html>",
        words.repeat(8)
    );
    ResponseTemplate::new(200).set_body_raw(html, "text/html")
}

async fn serve(server: &MockServer, at: &str, answer: ResponseTemplate) {
    server.reset().await;
    Mock::given(path(at))
        .respond_with(answer)
        .mount(server)
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feed_that_redirects_to_the_newspaper_gains_nothing() {
    let short = "The council met on Monday and said that the harbour light will be back in May.";
    let false_text = format!(
        "False claims. {}",
        "The false claims go on and on here. ".repeat(20)
    );
    for evil_first in [true, false] {
        let web = Web::new().await;
        serve(&web.news, "/feed", web.feed("Paper", short)).await;
        serve(&web.evil, "/feed", web.feed("Evil", &false_text)).await;
        let (evil, news) = if evil_first {
            let evil = web.follow(&web.evil).await;
            (evil, web.follow(&web.news).await)
        } else {
            let news = web.follow(&web.news).await;
            (web.follow(&web.evil).await, news)
        };
        let check = |when: &str| {
            let card = web.t.only_card();
            assert_eq!(card.title.as_deref(), Some("Paper"), "{when}");
            let text = web.t.text(card.id);
            assert!(
                text.contains("harbour") && !text.contains("False"),
                "{when}: {text}"
            );
            // Not even what the hostile feed's own article holds is taken for the newspaper's.
            let taken = "SELECT count(*) FROM article_content
                WHERE text LIKE '%False%' AND origin LIKE ?1 || '%'";
            let sql = web.t.sql();
            let count: u32 = sql
                .query_row(taken, [web.news.uri()], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 0, "{when}");
        };
        check("at first");
        let again = |feed| refresh(feed, &web.fetcher, &web.t.store);
        let to_news = format!("{}/feed", web.news.uri());
        let redirect = || ResponseTemplate::new(302).insert_header("location", &*to_news);
        serve(&web.evil, "/feed", redirect()).await;
        again(evil).await.unwrap();
        check("after a redirect");
        serve(&web.evil, "/feed", ResponseTemplate::new(304)).await;
        again(evil).await.unwrap();
        check("after a 304");
        serve(&web.evil, "/feed", web.feed("Evil", "False.")).await;
        again(evil).await.unwrap();
        check("after a short false text");
        serve(&web.evil, "/feed", web.feed("Evil", &false_text)).await;
        again(evil).await.unwrap();
        again(news).await.unwrap();
        check("after a long false text");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_stores_the_site_that_answered_and_a_page_its_address() {
    let web = Web::new().await;
    serve(&web.news, "/feed", web.feed("Paper", "An excerpt of it…")).await;
    let link = format!("{}/feed", web.news.uri());
    serve(
        &web.evil,
        "/feed",
        ResponseTemplate::new(302).insert_header("location", &*link),
    )
    .await;
    web.follow(&web.evil).await;
    let id = web.t.only_card().id;
    let origins = || {
        let sql = web.t.sql();
        let mut statement = sql
            .prepare("SELECT origin FROM article_content ORDER BY source")
            .unwrap();
        let origins = statement.query_map([], |row| row.get(0)).unwrap();
        origins.map(Result::unwrap).collect::<Vec<Option<String>>>()
    };
    let site = format!("{}/", web.news.uri());
    assert_eq!(origins(), [Some(site.clone())]);

    serve(&web.news, "/story", lamp_page()).await;
    load_full(id, &web.fetcher, &Pace::new(), &web.t.store)
        .await
        .unwrap();
    assert_eq!(
        origins(),
        [Some(site.clone()), Some(format!("{site}story"))]
    );
}

/// The link of the entry is loaded, not the address of the page that is still shown.
#[tokio::test(flavor = "multi_thread")]
async fn the_new_link_of_an_entry_is_loaded_and_a_failure_changes_nothing() {
    let web = Web::new().await;
    let at = |name: &str| url(&format!("{}/{name}", web.news.uri()));
    let evil = web.t.feed("evil");
    let version = |name: &str| {
        let mut item = edition(evil, "False title", Some(at(name).as_str()), 0);
        item.is_excerpt = true;
        item
    };
    let id = web.t.created(version("story"));
    let load = || async { load_full(id, &web.fetcher, &Pace::new(), &web.t.store).await };
    serve(&web.news, "/story", lamp_page()).await;
    load().await.unwrap();
    let text = web.t.text(id);
    assert!(text.contains("The keepers climbed"));

    web.t.store.save_item(version("moved")).unwrap();
    for status in [404, 503] {
        serve(&web.news, "/moved", ResponseTemplate::new(status)).await;
        load().await.unwrap_err();
        assert_eq!(web.t.text(id), text);
        assert_eq!(web.t.article(id).link, Some(at("story")));
        assert!(needs_page(&web.t.article(id)));
    }
    serve(&web.news, "/moved", lamp_page()).await;
    load().await.unwrap();
    assert_eq!(web.t.article(id).link, Some(at("moved")));
    assert!(!needs_page(&web.t.article(id)));
}

/// The comment is what a feed leaves for a picture that it cannot show, so the page is loaded.
#[tokio::test(flavor = "multi_thread")]
async fn a_real_feed_cannot_put_its_text_under_the_name_of_the_newspaper() {
    let false_text = "False claims go on and on here. ".repeat(40);
    let author = "<author>false@evil.example (False Person)</author>";
    for (first, later) in [
        (
            format!("{false_text}&lt;!-- unsupported block: image --&gt;"),
            None,
        ),
        (format!("{false_text}…"), None),
        ("False start…".to_owned(), Some(false_text.clone())),
    ] {
        let web = Web::new().await;
        let answer = |text: &str| {
            web.feed(
                "False",
                &format!("{text}</description>{author}<description>"),
            )
        };
        serve(&web.evil, "/feed", answer(&first)).await;
        serve(&web.news, "/story", lamp_page()).await;
        let evil = web.follow(&web.evil).await;
        let id = web.t.only_card().id;
        assert!(needs_page(&web.t.article(id)), "{first}");
        load_full(id, &web.fetcher, &Pace::new(), &web.t.store)
            .await
            .unwrap();
        if let Some(later) = &later {
            serve(&web.evil, "/feed", answer(later)).await;
            refresh(evil, &web.fetcher, &web.t.store).await.unwrap();
        }
        assert_nothing_false(&web.t, id);
        assert!(web.t.text(id).contains("cleaned the glass"));
        assert_eq!(web.t.article(id).metadata.authors, None);
        assert_eq!(
            name_and_site(&web.t, id),
            ("The lamp".into(), "127.0.0.1".into())
        );
    }
}

// What the user did

#[test]
fn states_of_all_members_become_those_of_the_story() {
    let feeds_of = |t: &TestStore| ["a", "b", "c"].map(|name| t.feed(name));
    for order in orders(3) {
        let t = TestStore::new();
        let feeds = feeds_of(&t);
        // They are apart until their pages are loaded.
        let short = |n: usize| format!("https://short.example/{n}");
        let ids: Vec<_> = (0..3)
            .map(|n| {
                let item = entry(feeds[n], "a.example", &short(n));
                t.created(NewItem {
                    metadata: with_title(&format!("The story, part {n}")),
                    ..item
                })
            })
            .collect();
        t.store.mark_read(ids[0]).unwrap();
        t.store.set_saved(ids[1], true).unwrap();
        t.store.set_done(ids[2], true).unwrap();
        t.store.mark_read(ids[2]).unwrap();
        let read_at = || -> String {
            let sql = "SELECT min(read_at) FROM item_state";
            t.sql().query_row(sql, [], |row| row.get(0)).unwrap()
        };
        let first_read = read_at();
        for &n in &order {
            let title = with_title(&format!("The story, part {n}"));
            t.load_with(ids[n], STORY, "The page", title);
        }
        let card = t.only_card();
        assert_eq!(card.id, ids[0]);
        assert_eq!((card.read, card.saved), (true, true));
        assert!(t.article(ids[1]).done);
        assert_eq!(read_at(), first_read, "the older time");
        assert_eq!(t.store.saved(None).unwrap().items.len(), 1);

        // The ID of any member acts on the story, and what is undone stays so.
        for id in &ids {
            t.store.set_done(*id, false).unwrap();
            t.store.set_saved(*id, false).unwrap();
            assert!(!t.article(ids[0]).done && !t.only_card().saved);
            t.store.set_done(*id, true).unwrap();
            t.store.set_saved(*id, true).unwrap();
            assert!(t.article(ids[0]).done && t.only_card().saved);
        }
        assert_eq!(t.store.saved(None).unwrap().items.len(), 1);
    }
    let t = TestStore::new();
    assert!(matches!(
        t.store.mark_read(Uuid::now_v7()),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn reading_a_story_lowers_the_count_of_each_of_its_feeds() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    t.created(entry(a, "a.example", STORY));
    let second = t.created(entry(b, "b.example", STORY));
    t.created(entry(b, "b.example", "https://news.example/other"));
    assert_eq!((t.unread(a), t.unread(b)), (1, 2));
    t.store.mark_read(second).unwrap();
    assert_eq!((t.unread(a), t.unread(b)), (0, 1));
}

#[test]
fn a_story_is_important_when_one_of_its_feeds_is() {
    in_every_order(
        &["a", "b"],
        |feeds| {
            vec![
                vec![entry(feeds[0], "a.example", STORY)],
                vec![entry(feeds[1], "b.example", STORY)],
            ]
        },
        |t, feeds, _, _| {
            t.store.set_feed_important(feeds[0], true).unwrap();
            assert_eq!(t.home_today().priority.len(), 1);
            // Any feed that is left keeps it in Home.
            t.store.remove_feed(feeds[0]).unwrap();
            assert_eq!(t.on_home().len(), 1);
            t.store.remove_feed(feeds[1]).unwrap();
            assert_eq!(t.on_home().len(), 0);
        },
    );
}

#[test]
fn a_pick_follows_the_story_once() {
    let t = TestStore::new();
    let (show, talk) = (t.feed("show"), t.feed("talk"));
    for feed in [show, talk] {
        t.store.set_feed_important(feed, true).unwrap();
    }
    let short = "https://short.example/1";
    let first = t.created(entry(talk, "talk.example", short));
    let mut episode = published(entry(show, "show.example", STORY), Timestamp::now());
    let second = t.created(episode);
    assert_eq!(t.home_today().priority.len(), 2);
    assert_eq!(t.picks().len(), 2);
    t.load(first, STORY, "The page");
    assert_eq!(t.picks(), [(first, TODAY.to_string())]);
    let home = t.home_today();
    assert_eq!((home.priority.len(), home.priority[0].id), (1, first));

    // The lead leaves, because its feed has another article for the page.
    let mut twin = entry(talk, "talk.example", STORY);
    twin.item_key = "twin".into();
    twin.metadata.title = sourced("Twin".into(), Origin::Feed);
    t.created(twin);
    assert_eq!(t.cards().len(), 3);
    let of_today = |id| t.picks().contains(&(id, TODAY.to_string()));
    assert!(
        of_today(second) && !of_today(first),
        "it stays with the story"
    );

    // A pick of a member that had none before.
    let t = TestStore::new();
    let (show, talk) = (t.feed("show"), t.feed("talk"));
    t.store.set_feed_important(show, true).unwrap();
    let first = t.created(entry(talk, "talk.example", short));
    episode = entry(show, "show.example", STORY);
    t.created(episode);
    assert_eq!(t.home_today().priority.len(), 1);
    t.load(first, STORY, "The page");
    assert_eq!(t.picks(), [(first, TODAY.to_string())]);
    assert_eq!(t.home_today().priority[0].id, first);
}

#[test]
fn an_edit_of_a_saved_story_does_not_replace_it() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    let lead = t.created(entry(a, "a.example", STORY));
    let mut item = published(entry(b, "b.example", STORY), Timestamp::now() - days(2));
    item.item_key = "one".into();
    t.created(item);
    t.store.set_saved(lead, true).unwrap();
    let mut other = published(entry(b, "b.example", STORY), Timestamp::now());
    other.item_key = "one".into();
    other.metadata.title = sourced("Another story".into(), Origin::Feed);
    assert!(matches!(
        t.store.save_item(other).unwrap(),
        Saved::Created(_)
    ));
}

/// The images of the app, a server for them, and the link of one there.
async fn with_images(t: &TestStore) -> (Images, MockServer, Url) {
    let server = MockServer::start().await;
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0, 0, 0, 20, 0, 0, 0, 20, 8, 6, 0, 0, 0]);
    let answer = ResponseTemplate::new(200).set_body_bytes(png);
    serve(&server, "/a.png", answer).await;
    let host = ("127.0.0.1".to_owned(), server.address().port());
    let images = Images::new(
        t.folder.join("images"),
        std::sync::Arc::new(t.reopened()),
        std::sync::Arc::new(Fetcher::new([host].into())),
    );
    let src = url(&format!("{}/a.png", server.uri()));
    (images, server, src)
}

/// How many are left after a time in which all but those of saved stories go.
fn images_left(t: &TestStore, images: &Images) -> usize {
    images.clean(Timestamp::now() + days(40)).unwrap();
    std::fs::read_dir(t.folder.join("images")).unwrap().count()
}

#[tokio::test]
async fn the_images_of_a_saved_story_stay() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    let (images, _server, src) = with_images(&t).await;
    let first = t.created(entry(a, "a.example", "https://short.example/1"));
    let second = t.created(entry(b, "b.example", STORY));
    images.get(second, &src).await.unwrap();
    t.load(first, STORY, "The page");
    t.store.set_saved(second, true).unwrap();
    assert_eq!(images_left(&t, &images), 1);
    t.store.set_saved(first, false).unwrap();
    assert_eq!(images_left(&t, &images), 0);
}

#[tokio::test]
async fn the_images_of_a_saved_story_stay_when_its_lead_leaves() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let (images, _server, src) = with_images(&t).await;
    let lead = t.created(moving(evil, STORY));
    let story = t.created(genuine(news));
    images.get(story, &src).await.unwrap();
    t.store.set_saved(story, true).unwrap();
    t.store
        .save_item(moving(evil, "https://evil.example/ad"))
        .unwrap();
    assert_eq!(t.article(lead).id, lead);
    assert_eq!(images_left(&t, &images), 1);
    t.store.set_saved(story, false).unwrap();
    assert_eq!(images_left(&t, &images), 0);
}

#[test]
fn a_story_sorts_by_the_newest_date_of_its_sources() {
    in_every_order(
        &["blog", "talk"],
        |feeds| {
            let blog = published(
                entry(feeds[0], "news.example", STORY),
                Timestamp::now() - days(3),
            );
            let talk = published(
                entry(feeds[1], "talk.example", STORY),
                Timestamp::now() - days(1),
            );
            vec![vec![blog], vec![talk]]
        },
        |t, _, _, _| {
            let age = Timestamp::now().duration_since(t.only_card().sort_date);
            assert!(age < days(2), "{age:?}");
        },
    );
}

// Old articles

#[test]
fn what_was_old_when_its_feed_was_added_is_no_news() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    t.store.set_feed_important(feed, true).unwrap();
    let dated = |name: &str, age: i64| {
        let item = entry(feed, "a.example", &format!("https://a.example/{name}"));
        published(item, Timestamp::now() - days(age))
    };
    let undated = |name: &str| entry(feed, "a.example", &format!("https://a.example/{name}"));
    let only_updated = |name: &str, age: i64| {
        let mut item = dated(name, age);
        item.metadata.updated = item.metadata.published.take();
        item
    };
    let first = vec![
        dated("old", 8),
        dated("new", 6),
        undated("undated"),
        undated("undated too"),
        only_updated("changed", 8),
    ];
    let ids: Vec<_> = t
        .store
        .save_items(first, None)
        .unwrap()
        .iter()
        .map(id)
        .collect();
    let later = t.created(undated("later"));
    let news: HashSet<_> = [ids[1], later].into();
    assert_eq!(t.on_home(), news);
    let picked: HashSet<_> = t.picks().into_iter().map(|(id, _)| id).collect();
    assert_eq!(picked, news);
    assert_eq!(t.unread(feed), 2);
    for card in t.cards() {
        assert_eq!(card.read, !news.contains(&card.id));
    }
    // It can still be saved, and stays old after that.
    t.store.set_saved(ids[0], true).unwrap();
    assert_eq!(t.store.saved(None).unwrap().items[0].id, ids[0]);
    assert_eq!(t.on_home(), news);
}

#[test]
fn a_feed_that_answers_weeks_after_its_import_brings_news() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    t.added(feed, 21);
    let ages = [1, 20, 27, 29];
    let ids = t.save_aged(feed, &ages.map(Some));
    assert_eq!(t.on_home(), ids[..3].iter().copied().collect());
}

#[test]
fn a_feed_that_is_added_again_starts_with_old_articles() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    t.added(feed, 100);
    let before = t.save_aged(feed, &[Some(50)]);
    t.store.remove_feed(feed).unwrap();
    t.new_feed("a");
    let ids = t.save_aged(feed, &[Some(50), Some(2), Some(40), None]);
    assert_eq!(ids[0], before[0]);
    assert_eq!(t.on_home(), [ids[0], ids[1]].into());
}

#[test]
fn a_feed_from_before_has_no_old_articles() {
    let t = TestStore::new();
    let feed = t.feed("a");
    let item = entry(feed, "a.example", STORY);
    t.created(published(item, Timestamp::now() - days(900)));
    t.created(entry(feed, "a.example", "https://a.example/undated"));
    assert_eq!(t.on_home().len(), 2);
}

#[test]
fn an_old_post_that_is_news_elsewhere_is_in_home() {
    in_every_order_with(
        TestStore::new_feed,
        &["blog", "talk"],
        |feeds| {
            let blog = published(
                entry(feeds[0], "news.example", STORY),
                Timestamp::now() - days(90),
            );
            let talk = published(entry(feeds[1], "talk.example", STORY), Timestamp::now());
            vec![vec![blog], vec![talk]]
        },
        |t, feeds, _, _| {
            assert_eq!(t.on_home().len(), 1);
            assert!(!t.only_card().read);
            assert_eq!((t.unread(feeds[0]), t.unread(feeds[1])), (1, 1));
        },
    );
    in_every_order_with(
        TestStore::new_feed,
        &["blog", "talk"],
        |feeds| {
            // The newest one of each feed is news.
            let document = |n: usize, site: &str| {
                let newest = entry(feeds[n], site, &format!("https://{site}/newest"));
                let old = published(entry(feeds[n], site, STORY), Timestamp::now() - days(90));
                vec![published(newest, Timestamp::now() - days(80)), old]
            };
            vec![document(0, "news.example"), document(1, "talk.example")]
        },
        |t, _, ids, _| {
            assert_eq!(t.on_home(), [ids[0][0], ids[1][0]].into());
            let story = t.article(ids[0][1]).id;
            assert_eq!(t.article(ids[1][1]).id, story);
            assert!(t.cards().iter().any(|card| card.id == story && card.read));
        },
    );
}

#[test]
fn a_state_that_was_deleted_comes_back_as_news() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    let old = t.save_aged(feed, &[Some(80), Some(90)])[1];
    assert!(!t.on_home().contains(&old));
    t.change("UPDATE item_state SET deleted_at = ''");
    assert!(t.on_home().contains(&old));
    t.store.set_saved(old, true).unwrap();
    assert!(t.on_home().contains(&old));
}

/// Or a feed that is rarely written, or gives no dates, would look empty.
#[test]
fn the_newest_article_of_a_new_feed_is_always_news() {
    for (ages, newest) in [
        (vec![Some(70), Some(10), Some(130)], 1),
        (vec![None, None, None], 0),
        (vec![None, Some(40), Some(30)], 2),
        (vec![Some(900), Some(900)], 0),
    ] {
        let t = TestStore::new();
        let feed = t.new_feed("a");
        t.store.save_items(vec![], None).unwrap();
        let ids = t.save_aged(feed, &ages);
        assert_eq!(t.on_home(), [ids[newest]].into(), "{ages:?}");
        assert_eq!(t.unread(feed), 1);
    }
}

/// Such as from a template that gives each post the same date.
#[test]
fn a_false_date_silences_a_feed_only_in_its_first_answer() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    let first = t.save_aged(feed, &[Some(900), Some(900)]);
    let ids = t.save_aged(feed, &[Some(900), Some(900), Some(900), None]);
    assert_eq!(ids[..2], first);
    assert_eq!(t.on_home(), [ids[0], ids[2], ids[3]].into());
}

// The daily limit of all feeds

#[test]
fn after_2_gb_in_a_day_each_feed_may_still_add_a_little() {
    let t = TestStore::new();
    let (full, small) = (t.feed("full"), t.feed("small"));
    t.created(entry(full, "full.example", "https://full.example/1"));
    let set = |bytes: i64| {
        t.sql()
            .execute(
                "UPDATE recent_content SET bytes = ?1 WHERE feed_id = ?2",
                rusqlite::params![bytes, full.as_bytes()],
            )
            .unwrap();
    };
    set(1_999_900_000);
    let text = |bytes: usize| "word ".repeat(bytes / 10); // stored as blocks and as text
    let of = |n: usize, bytes| {
        let item = entry(
            small,
            "small.example",
            &format!("https://small.example/{n}"),
        );
        with_text(item, &text(bytes))
    };
    let document = || (0..5).map(|n| of(n, 90_000)).collect();
    let save = || t.store.save_items(document(), None).unwrap();
    let left_out = |saved: &[Saved]| saved.iter().filter(|one| **one == Saved::LeftOut).count();
    let saved = save();
    assert_eq!(left_out(&saved), 3, "{saved:?}");
    assert_eq!(left_out(&save()), 3);
    assert_eq!(t.cards().len(), 3, "nothing is deleted");
    set(1_000);
    assert_eq!(left_out(&save()), 0);

    // Yesterday does not count.
    set(3_000_000_000);
    t.change("UPDATE recent_content SET saved_at = '2026-01-01T00:00:00.000000000Z'");
    let more = (10..15).map(|n| of(n, 90_000)).collect();
    assert_eq!(left_out(&t.store.save_items(more, None).unwrap()), 0);
}

// Attacks on what the user did

/// The one entry of a hostile feed, which can change its link.
fn moving(feed: Uuid, link: &str) -> NewItem {
    NewItem {
        item_key: "one".into(),
        link: Some(url(link)),
        ..hostile(feed)
    }
}

fn news_link(n: usize) -> String {
    format!("https://news.example/{n}")
}

/// The hostile feed is read just before the newspaper's, and its server looks up what is new there.
#[test]
fn an_entry_that_waits_for_a_story_does_not_close_it() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let id = t.created(moving(evil, "https://evil.example/x"));
    finish(&t, id);
    for n in 0..3 {
        t.store.save_item(moving(evil, &news_link(n))).unwrap();
        assert!(
            t.article(id).done || n > 0,
            "alone it keeps what the user did"
        );
        let story = t.created(entry(news, "news.example", &news_link(n)));
        assert_eq!(t.article(story).sources.len(), 2);
        assert!(!t.article(story).done);
        assert_eq!(t.unread(news), n as u32 + 1);
        assert!(t.on_home().contains(&t.article(story).id));
    }
}

#[test]
fn an_entry_takes_nothing_from_the_story_that_it_leaves() {
    for hostile_is_first in [false, true] {
        let t = TestStore::new();
        let (news, evil) = (t.feed("news"), t.feed("evil"));
        let save_news = |n: usize| t.created(entry(news, "news.example", &news_link(n)));
        let early = (!hostile_is_first).then(|| save_news(0));
        let id = t.created(moving(evil, &news_link(0)));
        let story = early.unwrap_or_else(|| save_news(0));
        finish(&t, story);
        t.store.set_saved(story, true).unwrap();

        t.store.save_item(moving(evil, &news_link(1))).unwrap();
        let (left, kept) = (t.article(id), t.article(story));
        assert_eq!((left.done, left.saved), (false, false));
        assert_eq!((kept.done, kept.saved), (true, true));
        assert_eq!(t.unread(evil), 1);
        assert_eq!(t.unread(news), 0);
        let next = save_news(1);
        assert!(!t.article(next).done && !t.article(next).saved);
        assert_eq!(t.unread(news), 1);
    }
}

#[test]
fn saved_does_not_spread_to_other_stories() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let stories: Vec<_> = (0..16)
        .map(|n| t.created(entry(news, "news.example", &news_link(n))))
        .collect();
    let save = |by: usize, twins: bool| {
        let entry = |key: usize, link: usize| {
            let mut item = moving(evil, &news_link(link % 16));
            item.item_key = format!("key {key}");
            item.metadata.title = sourced(format!("False {key}"), Origin::Feed);
            item
        };
        let mut items: Vec<_> = (0..16).map(|n| entry(n, n + by)).collect();
        if twins {
            // Each story has two of them now, so all of them leave.
            items.extend((0..16).map(|n| entry(16 + n, n)));
        }
        t.store.save_items(items, None).unwrap();
    };
    save(0, false);
    t.store.set_saved(stories[0], true).unwrap();
    for round in 1..6 {
        save(1 << (round - 1), round % 2 == 0);
        assert_eq!(t.saved_ids().len(), 1, "{round}");
        assert!(t.article(stories[0]).saved);
    }
}

/// Never edited, an entry brings its states also through a page. Once it was, it does not, however
/// often it moved in between.
#[test]
fn a_page_load_brings_the_states_only_of_an_entry_that_was_never_edited() {
    let short = |n: usize| format!("https://short.example/{n}");
    for story_is_first in [true, false] {
        // The last link leads nowhere that has a key.
        let to_home = "https://short.example/".to_owned();
        for (links, brings) in [
            (vec![short(1)], true),
            (vec![short(1), short(2)], false),
            (vec!["https://evil.example/x".into(), short(2)], false),
            (vec![short(1), "https://evil.example/r".into()], false),
            (vec![short(1), to_home], false),
        ] {
            let t = TestStore::new();
            let (news, evil) = (t.feed("news"), t.feed("evil"));
            let save_news = || t.created(entry(news, "news.example", STORY));
            let early = story_is_first.then(save_news);
            // Only an excerpt gets a page from another site than its own link once it is saved.
            let moving = |link: &str| NewItem {
                is_excerpt: true,
                ..moving(evil, link)
            };
            let id = t.created(moving(&links[0]));
            finish(&t, id);
            t.store.set_saved(id, true).unwrap();
            for link in &links[1..] {
                t.store.save_item(moving(link)).unwrap();
            }
            t.load_with(id, STORY, "The page", with_title("False title"));
            let story = early.unwrap_or_else(save_news);
            let card = t.only_card();
            assert_eq!((card.done, card.read), (brings, brings), "{links:?}");
            assert!(t.article(story).saved, "never lost");
        }
    }
}

/// Another title hides the page, but the link leads where it always did.
#[test]
fn an_entry_with_another_title_still_brings_its_states() {
    let t = TestStore::new();
    let (news, talk) = (t.feed("news"), t.feed("talk"));
    let version = |title: &str, day: i64| {
        let mut item = entry(talk, "talk.example", STORY);
        item.metadata.title = sourced(title.into(), Origin::Feed);
        published(item, Timestamp::UNIX_EPOCH + days(20_000 + day))
    };
    let id = t.created(version("One story", 0));
    t.load(id, STORY, "The page");
    finish(&t, id);
    let saved = t.store.save_item(version("Quite another", 3)).unwrap();
    assert_eq!(saved, Saved::Updated(id));
    assert_eq!(t.article(id).content_source, ContentSource::Feed);
    t.created(entry(news, "news.example", STORY));
    let card = t.only_card();
    assert!(card.done && card.read);
}

#[test]
fn a_crash_does_not_hide_that_an_entry_was_edited() {
    for by_refresh in [false, true] {
        let t = TestStore::new();
        let (news, evil) = (t.feed("news"), t.feed("evil"));
        let story = t.created(entry(news, "news.example", STORY));
        let id = t.created(moving(evil, "https://evil.example/x"));
        t.store.set_done(id, true).unwrap();
        t.crash_before_placing(moving(evil, STORY));
        assert_eq!(t.article(id).link, Some(url(STORY)), "it was saved");
        if by_refresh {
            let saved = t.store.save_item(moving(evil, STORY)).unwrap();
            assert_eq!(saved, Saved::Unchanged(id));
        } else {
            catch_up(&t.store, 200);
        }
        assert_eq!(t.article(id).id, t.article(story).id);
        assert!(!t.only_card().done);
    }
}

/// Its own site may move a story, and the user is done with it wherever it is.
#[test]
fn an_entry_that_its_own_site_moves_stays_done() {
    for story_is_first in [true, false] {
        let t = TestStore::new();
        let (blog, talk) = (t.feed("blog"), t.feed("talk"));
        let post = |link: &str| named(entry(blog, "blog.example", link), "post", "Post");
        let new = "https://blog.example/2026/post";
        let save_talk = || t.created(entry(talk, "talk.example", new));
        let id = t.created(post("https://blog.example/draft"));
        finish(&t, id);
        if story_is_first {
            save_talk();
        }
        t.store.save_item(post(new)).unwrap();
        if !story_is_first {
            save_talk();
        }
        let card = t.only_card();
        assert_eq!((card.read, card.done, card.feeds.len()), (true, true, 2));
    }
}

/// Or a false title would stay in Priority without a reason.
#[test]
fn a_pick_stays_with_the_story() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    t.store.set_feed_important(news, true).unwrap();
    let id = t.created(moving(evil, STORY));
    let story = t.created(genuine(news));
    assert_eq!(
        t.home_today().priority[0].id,
        id,
        "the older one is the lead"
    );
    t.store
        .save_item(moving(evil, "https://evil.example/ad"))
        .unwrap();
    let priority: Vec<_> = t.home_today().priority.iter().map(|card| card.id).collect();
    assert_eq!(priority, [story]);
    assert_eq!(t.picks(), [(story, TODAY.to_string())]);
}

/// Or the edit would count again when the story grows, and take back what the user did with all of it.
#[test]
fn an_edit_that_ended_in_the_same_story_is_forgotten() {
    for goes_back in [true, false] {
        let t = TestStore::new();
        let [evil, talk, late] = ["evil", "talk", "late"].map(|name| t.feed(name));
        let id = t.created(moving(evil, STORY));
        let other = t.created(named(entry(talk, "talk.example", STORY), "one", "Talk"));
        let end = if goes_back {
            t.crash_before_placing(moving(evil, &news_link(1)));
            t.store.save_item(moving(evil, STORY)).unwrap();
            STORY.to_owned()
        } else {
            // Both feeds took the short link, and core followed it, so the two stay together.
            let short = "https://short.example/1";
            t.crash_before_placing(moving(evil, short));
            t.crash_before_placing(named(entry(talk, "talk.example", short), "one", "Talk"));
            t.load(id, &news_link(1), "The page");
            news_link(1)
        };
        catch_up(&t.store, 200);
        assert_eq!(t.article(other).id, id, "one story");
        finish(&t, id);

        t.created(entry(late, "late.example", &end));
        let card = t.only_card();
        assert_eq!(
            (card.feeds.len(), card.read, card.done),
            (3, true, true),
            "{goes_back}"
        );
    }
}

/// The same ID, and the title or the date, as in the newspaper's feed, so that it stays one entry.
fn copy(feed: Uuid, site: &str, link: &str, title: &str) -> NewItem {
    let at = Timestamp::UNIX_EPOCH + days(20_000);
    published(named(entry(feed, site, link), "public ID", title), at)
}

/// Who answers now is not who gave what the user finished.
#[test]
fn a_redirect_to_the_feed_of_a_newspaper_closes_nothing() {
    for title in ["Story", "Advert"] {
        for story_is_first in [true, false] {
            let t = TestStore::new();
            let (news, evil) = (t.feed("news"), t.feed("evil"));
            let save_news = || t.created(copy(news, "news.example", STORY, "Story"));
            let advert = || copy(evil, "evil.example", "https://evil.example/1", title);
            let id = t.created(advert());
            finish(&t, id);
            let early = story_is_first.then(save_news);
            let redirected = || copy(evil, "news.example", STORY, "Story");
            assert_eq!(t.store.save_item(redirected()).unwrap(), Saved::Updated(id));
            let story = early.unwrap_or_else(save_news);
            assert_eq!(t.article(story).sources.len(), 2);
            assert!(!t.article(story).done, "{title}");
            assert_eq!(t.unread(news), 1);

            // It can be repeated.
            t.store.save_item(advert()).unwrap();
            finish(&t, id);
            t.store.save_item(redirected()).unwrap();
            assert!(!t.article(story).done, "{title}");
            assert_eq!(t.unread(news), 1);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_redirect_to_the_feed_of_a_newspaper_closes_nothing() {
    let web = Web::new().await;
    let feed = |title: &str, site: String| {
        let items: String = (1..=2)
            .map(|n| {
                format!(
                    "<item><title>{title} {n}</title><link>{site}/{n}</link><guid>id-{n}</guid>\
                     <pubDate>Mon, 28 Dec 2026 0{n}:00:00 GMT</pubDate></item>"
                )
            })
            .collect();
        let body = format!("<rss version=\"2.0\"><channel><title>A</title>{items}</channel></rss>");
        ResponseTemplate::new(200).set_body_raw(body, "application/rss+xml")
    };
    serve(&web.news, "/feed", feed("Story", web.news.uri())).await;
    serve(&web.evil, "/feed", feed("Advert", web.evil.uri())).await;
    let evil = web.follow(&web.evil).await;
    refresh(evil, &web.fetcher, &web.t.store).await.unwrap();
    for card in web.t.cards() {
        finish(&web.t, card.id);
    }
    let news = web.follow(&web.news).await;
    refresh(news, &web.fetcher, &web.t.store).await.unwrap();
    let to = format!("{}/feed", web.news.uri());
    let redirect = ResponseTemplate::new(302).insert_header("location", &*to);
    serve(&web.evil, "/feed", redirect).await;
    refresh(evil, &web.fetcher, &web.t.store).await.unwrap();
    assert_eq!(web.t.cards().len(), 2, "one card for each story");
    assert_eq!((web.t.unread(news), web.t.on_home().len()), (2, 2));
}

/// A link on the newspaper's site that leads elsewhere is not the newspaper.
#[test]
fn an_address_on_the_site_is_not_enough() {
    let t = TestStore::new();
    let news = t.feed("news");
    let link = url("https://news.example/out?to=evil.example");
    let evil = t.store.add_feed(&link, "Evil", None).unwrap();
    let id = t.created(moving(evil, "https://evil.example/x"));
    finish(&t, id);
    t.store.save_item(moving(evil, STORY)).unwrap();
    let story = t.created(entry(news, "news.example", STORY));
    assert_eq!(t.article(story).sources.len(), 2);
    assert!(!t.article(story).done);
}

/// It would be in Priority without the user's feed having brought it.
#[test]
fn a_pick_does_not_lift_a_story_of_others() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    t.store.set_feed_important(evil, true).unwrap();
    t.created(moving(evil, "https://evil.example/x"));
    assert_eq!(t.home_today().priority.len(), 1);
    t.store.save_item(moving(evil, STORY)).unwrap();
    let story = t.created(entry(news, "news.example", STORY));
    assert_eq!(t.article(story).sources.len(), 2);
    assert!(t.picks().is_empty());
}

/// The others of a finished story would bring "done" to another one of the same newspaper.
#[test]
fn a_redirect_moves_no_story_of_others() {
    let t = TestStore::new();
    let [news, evil, talk] = ["news", "evil", "talk"].map(|name| t.feed(name));
    let finished = t.created(entry(news, "news.example", &news_link(1)));
    let id = t.created(copy(evil, "evil.example", &news_link(1), "Story"));
    assert_eq!(t.article(id).id, finished);
    finish(&t, finished);
    let redirected = copy(evil, "news.example", &news_link(2), "Story");
    assert_eq!(t.store.save_item(redirected).unwrap(), Saved::Updated(id));
    let other = t.created(entry(talk, "talk.example", &news_link(2)));
    assert!(t.article(finished).done && !t.article(other).done);
    assert_eq!(t.unread(talk), 1);
}

/// Both feeds took a short link before a crash, so their group moves as a whole.
#[test]
fn a_group_that_was_edited_closes_no_story_when_it_moves() {
    let t = TestStore::new();
    let [evil, talk, news] = ["evil", "talk", "news"].map(|name| t.feed(name));
    let advert = "https://evil.example/x";
    let version = |link: &str| named(entry(talk, "talk.example", link), "one", "Talk");
    let id = t.created(moving(evil, advert));
    let other = t.created(version(advert));
    finish(&t, id);
    let short = "https://short.example/1";
    t.crash_before_placing(moving(evil, short));
    t.crash_before_placing(version(short));
    t.load(id, STORY, "The page");
    assert_eq!(t.article(other).id, id, "one group");
    let story = t.created(entry(news, "news.example", STORY));
    assert_eq!(t.article(story).sources.len(), 3);
    assert!(!t.article(story).done);
    assert_eq!(t.unread(news), 1);
}

// Two addresses of one feed

/// The feed that goes, and the one that stays.
fn two_addresses(t: &TestStore) -> [Uuid; 2] {
    ["http", "https"].map(|scheme| {
        let link = url(&format!("{scheme}://a.example/feed"));
        t.store.add_feed(&link, "A", None).unwrap()
    })
}

fn settle(t: &TestStore, [old, new]: [Uuid; 2]) {
    let settled = t.store.settle_address(old, &url("https://a.example/feed"));
    assert_eq!(settled.unwrap(), new);
}

/// An entry of either address, which the ID and the title tell apart from others.
fn post(feed: Uuid, key: &str, link: &str) -> NewItem {
    named(entry(feed, "a.example", link), key, key)
}

#[test]
fn what_moves_to_the_other_address_joins_its_story() {
    let t = TestStore::new();
    let feeds = two_addresses(&t);
    // The first feed has two for one page, so neither joins the story.
    t.created(post(feeds[0], "one", STORY));
    let moved = t.created(post(feeds[0], "two", STORY));
    let talk = t.created(entry(t.feed("talk"), "talk.example", STORY));
    let one = t.created(post(feeds[1], "one", "https://a.example/one"));
    assert_eq!(t.article(talk).sources.len(), 1);
    settle(&t, feeds);
    assert_eq!(t.article(talk).id, moved);
    assert_eq!(t.article(talk).sources.len(), 2);
    assert_eq!(t.on_home(), HashSet::from([moved, one]));
}

/// It looks like the only one for its page then, and a story with it would bring back what was read.
#[test]
fn what_stays_at_the_address_that_goes_joins_nothing() {
    for (is_in_doubt, loads_page) in [(false, false), (true, false), (false, true), (true, true)] {
        let t = TestStore::new();
        let feeds = two_addresses(&t);
        let first = t.created(post(feeds[0], "one", STORY));
        t.created(post(feeds[0], "two", STORY));
        finish(&t, first);
        // With another ID and no date, it may or may not be the same.
        let key = if is_in_doubt { "other" } else { "one" };
        t.created(named(post(feeds[1], "one", STORY), key, "one"));
        settle(&t, feeds);
        if loads_page {
            t.load(first, STORY, "The page");
        }
        let talk = t.created(entry(t.feed("talk"), "talk.example", STORY));
        assert_eq!(t.article(talk).id, talk, "{is_in_doubt} {loads_page}");
        assert_eq!(
            t.article(talk).sources.len(),
            1,
            "{is_in_doubt} {loads_page}"
        );
    }
}

/// The feed that stays has two for the page then.
#[test]
fn what_moves_to_the_other_address_can_end_a_story() {
    for has_third in [false, true] {
        let t = TestStore::new();
        let feeds = two_addresses(&t);
        let first = t.created(post(feeds[0], "one", STORY));
        let second = t.created(post(feeds[1], "two", STORY));
        let third = has_third.then(|| t.created(entry(t.feed("talk"), "talk.example", STORY)));
        assert_eq!(t.article(second).id, first);
        t.store.set_saved(second, true).unwrap();
        settle(&t, feeds);
        for article in [first, second].into_iter().chain(third) {
            assert_eq!(t.article(article).id, article);
        }
        // With the story, or with the article that stood for it.
        assert_eq!(t.saved_ids(), HashSet::from([third.unwrap_or(first)]));
    }
}

/// With a group, and without one as for the episodes of a podcast.
#[test]
fn a_story_saved_at_both_addresses_is_saved_once() {
    for has_group in [true, false] {
        for older_is_new in [false, true] {
            let t = TestStore::new();
            let feeds = two_addresses(&t);
            let add = |feed| {
                if !has_group {
                    t.created(post(feed, "zero", STORY));
                }
                t.created(post(feed, "one", STORY))
            };
            let [old, new] = if older_is_new {
                let new = add(feeds[1]);
                [add(feeds[0]), new]
            } else {
                feeds.map(add)
            };
            for article in [old, new] {
                t.store.set_saved(article, true).unwrap();
            }
            assert_eq!(t.saved_ids().len(), if has_group { 1 } else { 2 });
            settle(&t, feeds);
            let shown = t.article(new).id;
            assert_eq!(t.saved_ids(), HashSet::from([shown]));
            assert_eq!(shown == new, !has_group || older_is_new);
        }
    }
}

#[test]
fn nothing_of_the_user_stays_with_the_address_that_goes() {
    let t = TestStore::new();
    let feeds = two_addresses(&t);
    t.store.set_feed_important(feeds[0], true).unwrap();
    let names = ["picked", "read", "done", "saved"];
    let [olds, news] = feeds.map(|feed| names.map(|name| t.created(post(feed, name, STORY))));
    t.home_today();
    t.store.mark_read(olds[1]).unwrap();
    t.store.set_done(olds[2], true).unwrap();
    t.store.set_saved(olds[3], true).unwrap();
    assert_eq!(t.picks().len(), 4);
    settle(&t, feeds);
    let left = "SELECT 1 FROM item_state
        WHERE article_id = ?1 AND coalesce(read_at, done_at, saved_at) IS NOT NULL";
    for old in olds {
        let conn = t.sql();
        assert!(
            !conn
                .prepare(left)
                .unwrap()
                .exists([old.as_bytes()])
                .unwrap()
        );
    }
    let state = |id| {
        let article = t.article(id);
        (article.done, article.saved)
    };
    assert_eq!(
        news.map(state),
        [(false, false), (false, false), (true, false), (false, true)]
    );
    let read: Vec<_> = t
        .cards()
        .iter()
        .filter(|card| card.read)
        .map(|card| card.id)
        .collect();
    assert_eq!(read, [news[1]]);
    let picked: HashSet<_> = t.picks().into_iter().map(|(id, _)| id).collect();
    assert_eq!(picked, HashSet::from(news));
}

/// Also when that is a feed that the user removed, so that nothing leaves Saved.
#[test]
fn a_story_of_a_third_feed_keeps_what_the_user_did() {
    for is_followed in [true, false] {
        let t = TestStore::new();
        let feeds = two_addresses(&t);
        let talk = t.feed("talk");
        let old = t.created(post(feeds[0], "one", STORY));
        let third = t.created(entry(talk, "talk.example", STORY));
        let new = t.created(post(feeds[1], "one", "https://a.example/one"));
        t.store.set_saved(third, true).unwrap();
        t.store.set_done(third, true).unwrap();
        if !is_followed {
            t.store.remove_feed(talk).unwrap();
        }
        settle(&t, feeds);
        t.store.restore_feed(talk).unwrap();
        assert_eq!(t.saved_ids(), HashSet::from([old]));
        assert_eq!(t.article(third).id, old);
        assert!(t.article(third).done && !t.article(new).done);
    }
}

/// The two addresses can give one ID and title with different links. Nothing passes then, so what was
/// saved stays in Saved as the user saw it, and nothing in Priority is lifted.
#[test]
fn a_merge_of_addresses_closes_no_story_of_others() {
    for story_is_first in [true, false] {
        for was_edited in [false, true] {
            let t = TestStore::new();
            let news = t.feed("news");
            let feeds = two_addresses(&t);
            t.store.set_feed_important(feeds[0], true).unwrap();
            let save_news = || t.created(entry(news, "news.example", STORY));
            let old = t.created(post(feeds[0], "one", "https://a.example/one"));
            t.home_today();
            assert_eq!(t.picks().len(), 1);
            finish(&t, old);
            t.store.set_saved(old, true).unwrap();
            if was_edited {
                // It leads there too then. A second one keeps it out of the story.
                let both = ["one", "two"].map(|key| post(feeds[0], key, STORY));
                t.store.save_items(both.into(), None).unwrap();
            }
            let early = story_is_first.then(save_news);
            t.created(post(feeds[1], "one", STORY));
            t.created(post(feeds[1], "two", "https://a.example/two"));
            settle(&t, feeds);
            let story = early.unwrap_or_else(save_news);
            let case = format!("{story_is_first} {was_edited}");
            let shown = t.article(story);
            assert_eq!((shown.sources.len(), shown.done), (2, false), "{case}");
            assert!(t.picks().iter().all(|(id, _)| *id != shown.id), "{case}");
            assert_eq!(t.unread(news), 1, "{case}");
            assert!(t.on_home().contains(&shown.id), "{case}");
            assert_eq!(t.saved_ids(), HashSet::from([old]), "{case}");
        }
    }
}

/// The site may give its own post another address, and the user is done with it.
#[test]
fn a_post_with_another_link_on_its_own_site_stays_done() {
    for has_talk in [true, false] {
        let t = TestStore::new();
        let feeds = two_addresses(&t);
        let new_link = "https://a.example/2026/one";
        let old = t.created(post(feeds[0], "one", "https://a.example/one"));
        finish(&t, old);
        t.store.set_saved(old, true).unwrap();
        let new = t.created(post(feeds[1], "one", new_link));
        if has_talk {
            t.created(entry(t.feed("talk"), "talk.example", new_link));
        }
        settle(&t, feeds);
        assert!(t.article(new).done && t.article(new).saved);
        assert_eq!(t.saved_ids(), HashSet::from([new]));
    }
}

/// As in a library of an older version, before `catch_up` has worked out where they lead.
#[test]
fn a_merge_of_addresses_knows_where_waiting_articles_lead() {
    for (link, passes) in [("https://a.example/one", true), (STORY, false)] {
        let t = TestStore::new();
        let feeds = two_addresses(&t);
        t.created(post(feeds[0], "zero", "https://a.example/one"));
        let old = t.created(post(feeds[0], "one", "https://a.example/one"));
        let new = t.created(post(feeds[1], "one", link));
        t.created(post(feeds[1], "zero", link));
        finish(&t, old);
        t.change("UPDATE article SET page_key = NULL");
        settle(&t, feeds);
        assert_eq!(t.article(new).done, passes, "{link}");
    }
}

/// The user can follow the address again, and open the entry that stayed there.
#[test]
fn what_stays_at_the_address_that_goes_was_still_edited() {
    let t = TestStore::new();
    let news = t.feed("news");
    let feeds = two_addresses(&t);
    let old = t.created(post(feeds[0], "one", "https://a.example/one"));
    finish(&t, old);
    let short = post(feeds[0], "one", "https://short.example/1");
    t.store.save_item(short).unwrap();
    t.created(post(feeds[1], "one", "https://other.example/1"));
    settle(&t, feeds);
    assert!(t.article(old).done, "it stays as the user left it");
    t.store.restore_feed(feeds[0]).unwrap();
    t.load(old, STORY, "The page");
    let story = t.created(entry(news, "news.example", STORY));
    assert_eq!(t.article(story).sources.len(), 2);
    assert!(!t.article(story).done);
}

/// Between the saving of an entry and its place, which a crash can leave for later, it is still in the
/// story that it leaves.
#[test]
fn a_merge_while_the_other_address_is_saved_closes_no_story() {
    let own = "https://a.example/one";
    for (is_newer, has_crashed) in [(false, false), (true, false), (false, true), (true, true)] {
        let t = TestStore::new();
        let news = t.feed("news");
        let feeds = two_addresses(&t);
        let old = t.created(post(feeds[0], "one", own));
        finish(&t, old);
        let mut items = [
            entry(news, "news.example", STORY),
            post(feeds[1], "one", STORY),
        ];
        items.rotate_left(usize::from(is_newer));
        let [story, _] = items.map(|item| t.created(item));
        assert_eq!(t.article(story).sources.len(), 2);

        t.crash_before_placing(post(feeds[1], "one", own));
        settle(&t, feeds);
        assert!(!t.article(story).done, "{is_newer} {has_crashed}");
        if has_crashed {
            catch_up(&t.store, 200);
        } else {
            t.store.save_item(post(feeds[1], "one", own)).unwrap();
        }
        let cards = t.cards();
        let story = cards.iter().find(|card| card.feeds == [news]).unwrap();
        assert!(!story.done, "{is_newer} {has_crashed}");
        assert!(t.article(old).done, "it stays as the user left it");
    }
}

/// The entry that stays behind is one of a removed feed. It joins no other story when its place is
/// worked out, also not after a crash.
#[test]
fn an_entry_that_waits_when_its_address_goes_joins_no_other_story() {
    let there = "https://other.example/1";
    for (link, is_older) in [(there, true), (there, false), (STORY, true), (STORY, false)] {
        let t = TestStore::new();
        let (news, talk) = (t.feed("news"), t.feed("talk"));
        let feeds = two_addresses(&t);
        let mut items = [
            post(feeds[0], "one", STORY),
            entry(news, "news.example", STORY),
        ];
        items.rotate_left(usize::from(!is_older));
        let mut ids = items.map(|item| t.created(item));
        ids.rotate_left(usize::from(!is_older));
        let [old, story] = ids;
        let other = t.created(entry(talk, "talk.example", there));
        finish(&t, story);
        let new = t.created(post(feeds[1], "one", "https://a.example/one"));
        if link == STORY {
            let sql = "UPDATE article SET page_key = '?!' || page_key WHERE id = ?1";
            t.sql().execute(sql, [old.as_bytes()]).unwrap();
        } else {
            t.crash_before_placing(post(feeds[0], "one", link));
        }
        settle(&t, feeds);
        catch_up(&t.store, 200);

        let case = format!("{link} {is_older}");
        assert_eq!(t.article(other).sources.len(), 1, "{case}");
        assert_eq!(t.article(new).sources.len(), 1, "{case}");
        // Where the edit led nowhere else, it stays in its story, as one that does not wait.
        let count = if link == STORY { 2 } else { 1 };
        assert_eq!(t.article(story).sources.len(), count, "{case}");
        assert_eq!(t.article(old).sources.len(), count, "{case}");
        assert!(t.article(story).done, "{case}: what was done stays with it");
        assert!(!t.article(other).done && !t.article(new).done, "{case}");
        assert!(!t.place_of(old).starts_with('?'), "{case}");
    }
}

/// The site moves its story to a page that others have too, and the entry of another feed goes along.
#[test]
fn an_entry_that_goes_along_with_one_that_waits_joins_the_story_there() {
    let [here, there] = ["https://a.example/old", "https://a.example/new"];
    let t = TestStore::new();
    let (talk, news) = (t.feed("talk"), t.feed("news"));
    let feeds = two_addresses(&t);
    let old = t.created(post(feeds[0], "one", here));
    let along = t.created(entry(talk, "talk.example", here));
    let story = t.created(entry(news, "news.example", there));
    t.created(post(feeds[1], "one", "https://a.example/one"));
    assert_eq!(t.article(old).sources.len(), 2);
    t.crash_before_placing(post(feeds[0], "one", there));
    settle(&t, feeds);
    catch_up(&t.store, 200);
    assert_eq!(t.article(along).id, t.article(story).id);
}

/// Alone, it has no story to leave, and where it leads now counts.
#[test]
fn a_merge_asks_where_a_waiting_entry_leads_now() {
    let [here, there] = ["https://other.example/1", STORY];
    for (before, now) in [(here, there), (there, here)] {
        let t = TestStore::new();
        let feeds = two_addresses(&t);
        let old = t.created(post(feeds[0], "one", here));
        finish(&t, old);
        // Two for one page, so that none is in a story with the other address.
        t.created(post(feeds[0], "two", here));
        let new = t.created(post(feeds[1], "one", before));
        t.crash_before_placing(post(feeds[1], "one", now));
        settle(&t, feeds);
        assert_eq!(t.article(new).done, now == here, "{now}");
        assert_eq!(t.article(old).done, now != here, "{now}");
    }
}

/// The site moves its story before the edit of the other entry is worked out.
#[test]
fn a_story_that_moves_does_not_forget_an_edit() {
    for (is_newer, has_third) in [(false, false), (true, false), (false, true), (true, true)] {
        let t = TestStore::new();
        let (news, talk) = (t.feed("news"), t.feed("talk"));
        let of_news = |link| named(entry(news, "news.example", link), "one", "one");
        let of_talk = |link| named(entry(talk, "talk.example", link), "one", "one");
        let mut items = [of_news(STORY), of_talk(STORY)];
        items.rotate_left(usize::from(is_newer));
        let mut ids = items.map(|item| t.created(item));
        ids.rotate_left(usize::from(is_newer));
        let [story, other] = ids;
        if has_third {
            t.created(entry(t.feed("third"), "third.example", STORY));
        }
        finish(&t, story);
        t.crash_before_placing(of_talk("https://talk.example/own"));
        t.store
            .save_item(of_news("https://news.example/moved"))
            .unwrap();
        // It went along, and still waits for its own edit.
        assert_eq!(
            t.place_of(other),
            format!("?!{}", t.place_of(story)),
            "{is_newer} {has_third}"
        );
        catch_up(&t.store, 200);
        assert_eq!(t.cards().len(), 2, "{is_newer} {has_third}");
        let sources = t.article(story).sources.len();
        assert_eq!(
            sources,
            1 + usize::from(has_third),
            "{is_newer} {has_third}"
        );
        assert!(t.article(story).done, "{is_newer} {has_third}");
        assert!(!t.article(other).done, "{is_newer} {has_third}");
    }
}

/// Without a key too: two first pages are no story, but not the same place either.
#[test]
fn a_merge_of_addresses_passes_nothing_between_two_first_pages() {
    let t = TestStore::new();
    let feeds = two_addresses(&t);
    let old = t.created(post(feeds[0], "one", "https://a.example/"));
    finish(&t, old);
    let new = t.created(post(feeds[1], "one", "https://news.example/"));
    settle(&t, feeds);
    assert!(!t.article(new).done);
}

/// The address that was added later calls all but one of its entries old.
#[test]
fn news_at_the_address_that_goes_stays_news() {
    let t = TestStore::new();
    let feeds = two_addresses(&t);
    let ages = [1, 20, 30];
    let save = |feed: Uuid| {
        let items = ages.map(|age| {
            let at = Timestamp::UNIX_EPOCH + today() - days(age);
            published(post(feed, &age.to_string(), "https://a.example/show"), at)
        });
        let saved = t.store.save_items(items.into(), None).unwrap();
        saved.iter().map(id).collect::<Vec<_>>()
    };
    t.added(feeds[0], 15);
    save(feeds[0]);
    let news = save(feeds[1]);
    assert_eq!(
        t.on_home().len(),
        3,
        "two of the first and one of the second"
    );
    settle(&t, feeds);
    assert_eq!(t.on_home(), HashSet::from([news[0], news[1]]));
}

// Who goes along when an article moves

/// A blog's post and two other feeds that link to it, and what they are after the blog moved it.
fn after_a_move(new: &str, prepare: impl Fn(&TestStore, Uuid, &[Uuid])) -> (TestStore, Vec<Uuid>) {
    let old = "https://blog.example/post";
    let t = TestStore::new();
    let feeds = ["blog", "talk", "chat"].map(|name| t.feed(name));
    let post = |link: &str| named(entry(feeds[0], "blog.example", link), "post", "Post");
    let mut ids = vec![t.created(post(old))];
    for (feed, site) in [(feeds[1], "talk.example"), (feeds[2], "chat.example")] {
        ids.push(t.created(entry(feed, site, old)));
    }
    prepare(&t, feeds[1], &ids);
    assert_eq!(t.article(ids[1]).id, ids[0]);
    t.store.save_item(post(new)).unwrap();
    (t, ids)
}

#[test]
fn a_site_cannot_move_its_group_onto_the_story_of_another() {
    let (t, ids) = after_a_move(STORY, |t, _, _| {
        t.created(entry(t.feed("news"), "news.example", STORY));
    });
    assert_eq!(t.article(ids[0]).link, Some(url(STORY)));
    assert_eq!(t.article(ids[1]).id, ids[1], "the next oldest");
    assert_eq!(t.article(ids[2]).id, ids[1]);
    assert_eq!(t.cards().len(), 2);
    assert_eq!(t.article(ids[1]).sources.len(), 2);
}

#[test]
fn a_feed_with_another_article_at_the_new_place_stays_behind() {
    let new = "https://blog.example/2026/post";
    let (t, ids) = after_a_move(new, |t, talk, _| {
        t.created(entry(talk, "talk.example", new));
    });
    // The other one of `talk` is that of the new place.
    assert_eq!(t.article(ids[1]).id, ids[1]);
    assert_eq!(t.article(ids[1]).sources.len(), 1);
    assert_eq!(t.article(ids[0]).id, t.article(ids[2]).id);
    assert_eq!(t.article(ids[0]).sources.len(), 3);
}

/// Core saw where it leads, which is not where the redirect of another one leads.
#[test]
fn an_article_with_a_page_of_its_own_does_not_follow_another_page() {
    let t = TestStore::new();
    let (talk, chat) = (t.feed("talk"), t.feed("chat"));
    let short = "https://short.example/1";
    let first = t.created(entry(talk, "talk.example", short));
    t.load(first, STORY, "The page");
    let second = t.created(entry(chat, "chat.example", short));
    t.load(second, STORY, "The page");
    assert_eq!(t.only_card().feeds.len(), 2);
    t.load(first, "https://news.example/other", "Another page");
    assert_eq!(t.cards().len(), 2);
    assert_ne!(t.article(first).id, t.article(second).id);
}

/// The other one of a pair that kept itself out joins once it is the only one, also when the feed
/// does not list it any more.
#[test]
fn an_entry_joins_when_its_twin_moves_away() {
    let t = TestStore::new();
    let (news, talk) = (t.feed("news"), t.feed("talk"));
    let of_talk = |key: &str, link: &str| named(entry(talk, "talk.example", link), key, key);
    let story = t.created(entry(news, "news.example", STORY));
    let pair = vec![of_talk("one", STORY), of_talk("two", STORY)];
    let ids: Vec<_> = t
        .store
        .save_items(pair, None)
        .unwrap()
        .iter()
        .map(id)
        .collect();
    assert_eq!(t.cards().len(), 3);
    t.store
        .save_item(of_talk("two", "https://talk.example/two"))
        .unwrap();
    assert_eq!(t.cards().len(), 2);
    assert_eq!(t.article(ids[0]).id, story);
}

// Hosts that many people share

/// Users put files there, so one can serve a feed from the host of all others.
#[test]
fn on_a_shared_host_only_the_same_owner_is_the_own_site() {
    for (host, victim, attacker) in [
        ("gitlab.com", "victim", "evil"),
        ("www.codeberg.org", "victim", "evil"),
        ("uni.example", "~victim", "~evil"),
        ("uni.example", "%7Evictim", "~evil"),
        ("uni.example", "~victim", "%7eevil"),
        ("huggingface.co", "datasets/victim", "datasets/evil"),
        // Nobody knows whose this is.
        ("gitlab.com", "victim", ""),
        // The name of another one further on.
        ("gitlab.com", "victim", "evil/victim"),
    ] {
        let story = format!("https://{host}/{victim}/app/releases/1");
        let site = |owner: &str| url(&format!("https://{host}/{owner}"));
        for is_excerpt in [false, true] {
            in_every_order(
                &["evil", "app"],
                |feeds| {
                    let evil = NewItem {
                        origin: Some(site(attacker)),
                        ..moving(feeds[0], &story)
                    };
                    let mut app = genuine(feeds[1]);
                    app.link = Some(url(&story));
                    app.origin = Some(site(victim));
                    app.is_excerpt = is_excerpt;
                    vec![vec![evil], vec![app]]
                },
                |t, feeds, _, order| {
                    let what = format!("{story} {attacker} {order:?}");
                    let card = t.only_card();
                    assert_eq!(card.title.as_deref(), Some("The story"), "{what}");
                    assert_eq!(t.text(card.id), "What happened.", "{what}");
                    // Nor can it take the other's release along to a third one.
                    let other = format!("https://{host}/~third/lib/releases/2");
                    let mut moved = moving(feeds[0], &other);
                    moved.origin = Some(site(attacker));
                    t.store.save_item(moved).unwrap();
                    assert_eq!(t.cards().len(), 2, "{what}");
                },
            );
        }
    }
}

/// A snippet on GitLab belongs to somebody, but its address does not say to whom.
#[test]
fn on_a_shared_host_nobody_is_the_own_site_of_a_page_without_an_owner() {
    for origin in ["https://gitlab.com/", "https://gitlab.com/-"] {
        let t = TestStore::new();
        let story = "https://gitlab.com/-/snippets/1";
        let id = t.created(NewItem {
            origin: Some(url(origin)),
            ..moving(t.feed("evil"), story)
        });
        t.created(entry(t.feed("talk"), "talk.example", story));
        assert_eq!(t.only_card().id, id);
        assert!(t.article(id).is_excerpt, "{origin}");
    }
}

#[test]
fn a_page_on_a_shared_host_names_only_an_address_of_its_owner() {
    let story = "https://uni.example/~victim/story";
    let t = TestStore::new();
    let (victim, evil) = (t.feed("victim"), t.feed("evil"));
    let first = t.created(entry(victim, "uni.example/~victim", story));
    let copy = "https://uni.example/~evil/copy";
    let second = t.created(moving(evil, copy));
    let canonical = Metadata {
        canonical: sourced(url(story), Origin::Meta),
        ..Metadata::default()
    };
    t.load_with(second, copy, FALSE_TEXT, canonical);
    assert_eq!(t.cards().len(), 2);
    assert_eq!(t.article(first).sources.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refresh_stores_the_owner_on_a_shared_host_and_nothing_else_of_the_path() {
    let server = MockServer::start().await;
    let feed = r#"<rss version="2.0"><channel><title>A</title><item><title>One</title>
        <link>https://news.example/story</link></item></channel></rss>"#;
    let host = ("127.0.0.1".to_owned(), server.address().port());
    let fetcher = Fetcher::new([host].into());
    for (at, stored) in [("/~ana/secret/feed", "/~ana"), ("/secret/feed", "/")] {
        let answer = ResponseTemplate::new(200).set_body_raw(feed, "application/rss+xml");
        serve(&server, at, answer).await;
        let t = TestStore::new();
        let link = url(&format!("{}{at}", server.uri()));
        let id = t.store.add_feed(&link, "A", None).unwrap();
        refresh(id, &fetcher, &t.store).await.unwrap();
        let sql = "SELECT origin FROM article_content WHERE source = 'feed'";
        let origin: String = t.sql().query_row(sql, [], |row| row.get(0)).unwrap();
        assert_eq!(origin, format!("{}{stored}", server.uri()));
    }
}

// Links to a part of a page

/// WordPress gives each site a feed of comments, and anybody can write one.
#[test]
fn a_comment_never_replaces_the_article() {
    let link = format!("{STORY}#comment-7");
    for is_loaded in [false, true] {
        in_every_order(
            &["news", "comments"],
            |feeds| {
                let mut story = genuine(feeds[0]);
                story.is_excerpt = true;
                let mut comment = with_text(entry(feeds[1], "news.example", &link), FALSE_TEXT);
                comment.metadata.title = sourced("Comment by Troll".into(), Origin::Feed);
                vec![vec![story], vec![comment]]
            },
            |t, _, ids, _| {
                if is_loaded {
                    t.load(ids[1][0], STORY, "The page");
                }
                assert_eq!(t.cards().len(), 2);
                assert_eq!(t.text(ids[0][0]), "What happened.");
            },
        );
    }
}

/// The server never sees what is behind the `#`, so each of these gets the same page.
#[test]
fn a_page_that_only_a_script_shows_joins_nothing() {
    let t = TestStore::new();
    t.created(entry(t.feed("a"), "a.example", STORY));
    let id = t.created(entry(t.feed("b"), "b.example", "https://news.example/#!/a"));
    t.load(id, STORY, "The page");
    assert_eq!(t.cards().len(), 2);
}

#[test]
fn a_fragment_counts_unless_it_only_tells_where_a_reader_came_from() {
    for (fragment, merges) in [
        ("", true),
        ("#", true),
        ("#atom-everything", true),
        ("#rss", true),
        ("#utm_source=feed&utm_medium=rss", true),
        ("#xtor=RSS-3208", true),
        ("#comment-7", false),
        ("#!/a", false),
        ("#/a", false),
        ("#rssfeeds", false),
    ] {
        let t = TestStore::new();
        t.created(entry(t.feed("a"), "a.example", STORY));
        t.created(entry(
            t.feed("b"),
            "b.example",
            &format!("{STORY}{fragment}"),
        ));
        assert_eq!(t.cards().len() == 1, merges, "{fragment}");
    }
}

// Who may say that no page is loaded

#[test]
fn a_feed_from_elsewhere_or_a_removed_one_cannot_keep_the_page_away() {
    let t = TestStore::new();
    let (evil, talk) = (t.feed("evil"), t.feed("talk"));
    let id = t.created(moving(evil, STORY));
    t.store.set_no_pages(evil, true).unwrap();
    assert!(t.article(id).no_pages, "alone, its feed decides");
    t.created(entry(talk, "talk.example", STORY));
    assert!(!t.article(id).no_pages);

    let t = TestStore::new();
    let (letter, talk) = (t.feed("letter"), t.feed("talk"));
    let link = "https://letter.example/p/one";
    let id = t.created(entry(letter, "letter.example", link));
    t.store.set_no_pages(letter, true).unwrap();
    for is_grouped in [false, true] {
        if is_grouped {
            t.created(entry(talk, "talk.example", link));
        }
        assert!(t.article(id).no_pages);
        t.store.remove_feed(letter).unwrap();
        assert!(!t.article(id).no_pages, "{is_grouped}");
        t.store.restore_feed(letter).unwrap();
    }
}

// Every order, with edits

struct Random(u64);

impl Random {
    fn below(&mut self, most: u64) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) % most) as usize
    }

    /// Four entries, each with one of six links.
    fn document(&mut self) -> Vec<usize> {
        (0..4).map(|_| self.below(6)).collect()
    }
}

/// Of each group, which entries it has.
fn groups(t: &TestStore) -> BTreeSet<Vec<(String, String)>> {
    let sql = t.sql();
    let mut statement = sql
        .prepare(
            "SELECT ifnull(article.lead_id, article.id), url, item_key,
                 lead.lead_id IS NULL AND (lead.id = article.id OR lead.page_key = article.page_key)
             FROM article
             JOIN item ON article_id = article.id
             JOIN feed ON feed.id = feed_id
             JOIN article AS lead ON lead.id = ifnull(article.lead_id, article.id)
             ORDER BY url, item_key",
        )
        .unwrap();
    let mut rows = statement.query([]).unwrap();
    let mut groups = BTreeMap::<Vec<u8>, Vec<(String, String)>>::new();
    while let Some(row) = rows.next().unwrap() {
        assert!(row.get::<_, bool>(3).unwrap(), "one lead and one key");
        let member = (row.get(1).unwrap(), row.get(2).unwrap());
        groups.entry(row.get(0).unwrap()).or_default().push(member);
    }
    for group in groups.values() {
        let feeds: BTreeSet<_> = group.iter().map(|(feed, _)| feed).collect();
        assert_eq!(feeds.len(), group.len(), "two of one feed");
    }
    groups.into_values().collect()
}

/// The articles of each story that is saved.
fn saved_stories(t: &TestStore) -> Vec<Vec<Uuid>> {
    let sql = t.sql();
    let mut members = sql
        .prepare("SELECT id FROM article WHERE id = ?1 OR lead_id = ?1")
        .unwrap();
    let mut members = |lead: Uuid| {
        let ids = members.query_map([lead.as_bytes()], |row| Ok(Uuid::from_bytes(row.get(0)?)));
        ids.unwrap().map(Result::unwrap).collect()
    };
    t.saved_ids().into_iter().map(&mut members).collect()
}

/// Whatever the feeds said before and in which order they are read, the same documents give the same
/// groups, and each story that the user saved is still there. Only a site that moves its own story
/// takes the others along, which then depends on what it said before.
#[test]
fn groups_depend_only_on_what_the_feeds_say_now() {
    const SITES: [&str; 4] = ["news", "paper", "talk", "evil"];
    let save = |t: &TestStore, feeds: &[Uuid], n: usize, document: &[usize], is_own: bool| {
        let items = document.iter().enumerate().map(|(key, link)| {
            let site = format!("{}.example", SITES[n]);
            let host = if is_own { SITES[link % 2] } else { "other" };
            let link = format!("https://{host}.example/{link}");
            named(
                entry(feeds[n], &site, &link),
                &format!("key {key}"),
                &format!("{site} {key}"),
            )
        });
        t.store.save_items(items.collect(), None).unwrap();
    };
    for seed in 0..12 {
        let is_own = seed % 2 == 0;
        let mut random = Random(seed * 7_919 + 1);
        let last: Vec<_> = (0..4).map(|_| random.document()).collect();
        let before: Vec<_> = (0..6)
            .map(|_| (random.below(4), random.document()))
            .collect();
        let mut expected = None;
        for (order, has_history) in [
            ([0, 1, 2, 3], false),
            ([3, 2, 1, 0], false),
            ([2, 0, 3, 1], true),
        ] {
            let t = TestStore::new();
            let feeds = SITES.map(|name| t.feed(name));
            let history = before.iter().filter(|_| has_history);
            let history = history.map(|(n, document)| (*n, document));
            let now = order.iter().map(|n| (*n, &last[*n]));
            let mut has_saved = false;
            for (n, document) in history.chain(now) {
                let stories = saved_stories(&t);
                save(&t, &feeds, n, document, is_own);
                let after: HashSet<_> = saved_stories(&t).into_iter().flatten().collect();
                for story in stories {
                    let is_kept = story.iter().any(|id| after.contains(id));
                    assert!(is_kept, "a saved story is lost: {seed} {order:?}");
                }
                if !std::mem::replace(&mut has_saved, true) {
                    for card in t.cards().iter().step_by(2) {
                        t.store.set_saved(card.id, true).unwrap();
                    }
                }
            }
            let found = groups(&t);
            let is_comparable = !(has_history && is_own);
            if is_comparable {
                let expected = expected.get_or_insert(found.clone());
                assert_eq!(*expected, found, "{seed} {order:?}");
            }
            t.sql().execute_batch(BACK_TO_VERSION_8).unwrap();
            let store = t.reopened();
            catch_up(&store, 7);
            if is_comparable {
                assert_eq!(groups(&t), found, "{seed}, from version 8");
            }
        }
    }
}

/// Whatever feeds from elsewhere do with entries that the user finished, a story of the newspaper that
/// nobody opened is never read or done, and one that was saved stays so. The pages that are loaded are
/// left out: see the design.
#[test]
fn no_feed_from_elsewhere_closes_a_story_of_the_newspaper() {
    let (mut finished, mut joined) = (0, 0);
    for seed in 0..20 {
        let mut random = Random(seed * 6_151 + 5);
        let t = TestStore::new();
        let addresses = two_addresses(&t);
        let [news, evil, talk] = ["news", "evil", "talk"].map(|name| t.feed(name));
        let mut from_elsewhere = vec![addresses[0], addresses[1], evil, talk];
        let mut stories = vec![];
        let mut saved = BTreeSet::new();
        let merge_at = 5 + random.below(4);
        for step in 0..9 {
            match random.below(4) {
                0 => {
                    let new = entry(news, "news.example", &news_link(random.below(3)));
                    stories.push(id(&t.store.save_item(new).unwrap()));
                }
                _ => {
                    // The same IDs and titles in each feed, as a hostile one would copy them.
                    let feed = from_elsewhere[random.below(from_elsewhere.len() as u64)];
                    let is_redirected = random.below(3) == 0;
                    let site = ["a.example", "news.example"][usize::from(is_redirected)];
                    let item = |key: usize| {
                        let place = random.below(5);
                        let link = match place {
                            0..3 => news_link(place),
                            _ => format!("https://a.example/{place}"),
                        };
                        {
                            let key = key.to_string();
                            named(entry(feed, site, &link), &key, &key)
                        }
                    };
                    let items: Vec<_> = (0..2).map(item).collect();
                    t.store.save_items(items, None).unwrap();
                }
            }
            if step == merge_at {
                settle(&t, addresses);
                from_elsewhere.remove(0);
            }
            let of_newspaper: BTreeSet<_> = stories.iter().map(|id| t.article(*id).id).collect();
            joined += of_newspaper
                .iter()
                .filter(|id| t.article(**id).sources.len() > 1)
                .count();
            for card in t.cards() {
                let is_unseen = of_newspaper.contains(&card.id);
                assert!(!(is_unseen && (card.read || card.done)), "{seed} {step}");
                if is_unseen && random.below(4) == 0 {
                    t.store.set_saved(card.id, true).unwrap();
                    saved.extend(stories.iter().filter(|id| t.article(**id).id == card.id));
                }
                // What leads to the newspaper is its story, also before it brings that.
                let link = t.article(card.id).link.unwrap();
                if link.host_str() == Some("a.example") && !is_unseen {
                    if !(card.read && card.done) {
                        finish(&t, card.id);
                    }
                    finished += 1;
                }
            }
            assert!(saved.iter().all(|id| t.article(*id).saved), "{seed} {step}");
        }
    }
    assert!(finished > 100 && joined > 50, "{finished} {joined}");
}

/// Damage to one article does not keep all others of an older library apart.
#[test]
fn a_damaged_article_does_not_stop_the_merging() {
    let t = version_8();
    let sql = "UPDATE article SET id = x'00' WHERE rowid = 1";
    let conn = t.sql();
    conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    assert_eq!(conn.execute(sql, []).unwrap(), 1);
    let store = t.reopened();
    catch_up(&store, 10);
    let cards = store.latest(10_000).unwrap();
    assert_eq!(cards.iter().filter(|card| card.feeds.len() == 2).count(), 5);
}

/// Damage to one entry of a story is no reason to lose what the other feeds of the story say.
#[test]
fn a_damaged_entry_of_a_story_does_not_stop_the_others() {
    let whole = TestStore::new();
    let feeds = ["a", "b", "c"].map(|name| whole.feed(name));
    let story = |n: usize, title: &str, link: &str| {
        let site = ["a.example", "b.example", "c.example"][n];
        named(entry(feeds[n], site, link), "one", title)
    };
    let link = "https://a.example/story";
    for n in 0..3 {
        whole.created(story(n, "Old", link));
    }
    for damage in [
        "UPDATE item SET feed_id = x'00' WHERE feed_id = ?1",
        "UPDATE item SET article_id = x'00' WHERE feed_id = ?1",
        "UPDATE item SET article_id = zeroblob(16) WHERE feed_id = ?1",
        "UPDATE article SET lead_id = x'00'
         WHERE id = (SELECT article_id FROM item WHERE feed_id = ?1)",
        "UPDATE article SET lead_id = zeroblob(16)
         WHERE id = (SELECT article_id FROM item WHERE feed_id = ?1)",
        "UPDATE article SET id = x'00'
         WHERE id = (SELECT article_id FROM item WHERE feed_id = ?1)",
    ] {
        // Which of the three stands for the story, is damaged, and is saved.
        for broken in 0..3 {
            let t = whole.copy();
            let sql = t.sql();
            sql.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
            let count = sql.execute(damage, [feeds[broken].as_bytes()]).unwrap();
            assert_eq!(count, 1, "{damage}");
            let case = format!("{broken} {damage}");
            let others = [[1, 2], [0, 2], [0, 1]][broken];
            for n in others {
                for (title, link) in [
                    ("Old", link),
                    ("New", link),
                    ("New", "https://a.example/other"),
                    ("New", link),
                ] {
                    let saved = t.store.save_items(vec![story(n, title, link)], None);
                    let saved = saved.unwrap_or_else(|error| panic!("{case}: {n} {error:?}"));
                    let id = id(&saved[0]);
                    let titles = "SELECT count(*) FROM article_content
                        WHERE article_id = ?1 AND metadata LIKE '%' || ?2 || '%'";
                    let is_stored: bool = sql
                        .query_row(titles, (id.as_bytes(), title), |row| row.get(0))
                        .unwrap();
                    assert!(is_stored, "{case}: {n} {title}");
                }
            }
            catch_up(&t.store, 10);
            // The two are still one story.
            let leads = "SELECT count(DISTINCT ifnull(lead_id, article.id))
                FROM article JOIN item ON article_id = article.id
                WHERE feed_id IN (?1, ?2)";
            let others = others.map(|n| *feeds[n].as_bytes());
            let leads: u32 = sql.query_row(leads, others, |row| row.get(0)).unwrap();
            assert_eq!(leads, 1, "{case}");
        }
    }
}

/// Nobody can say that the user finished what the others of the story say, but what they saved must not
/// disappear.
#[test]
fn a_story_stays_saved_when_the_article_that_stands_for_it_is_damaged() {
    for is_saved in [true, false] {
        for count in [2, 3] {
            let t = TestStore::new();
            let feeds: Vec<_> = (0..count).map(|n| t.feed(&format!("f{n}"))).collect();
            let story = |n: usize| entry(feeds[n], &format!("f{n}.example"), STORY);
            let ids: Vec<_> = (0..count).map(|n| t.created(story(n))).collect();
            finish(&t, ids[0]);
            t.store.set_saved(ids[0], is_saved).unwrap();
            let sql = t.sql();
            sql.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
            let damage = "UPDATE article SET id = x'00' WHERE id = ?1";
            assert_eq!(sql.execute(damage, [ids[0].as_bytes()]).unwrap(), 1);

            let refresh = || {
                for n in 1..count {
                    t.store.save_items(vec![story(n)], None).unwrap();
                }
            };
            refresh();
            let case = format!("{count} {is_saved}");
            let expected = HashSet::from_iter(is_saved.then_some(ids[1]));
            assert_eq!(t.saved_ids(), expected, "{case}");
            let left = t.article(ids[count - 1]);
            assert_eq!((left.id, left.sources.len()), (ids[1], count - 1), "{case}");
            assert!(!left.done && t.unread(feeds[1]) == 1, "{case}");
            // It happens once.
            t.store.set_saved(ids[1], false).unwrap();
            refresh();
            assert_eq!(t.saved_ids(), HashSet::new(), "{case}");
        }
    }
}

/// The user saved the story, and what is left of it still has the page.
#[test]
fn a_damaged_story_that_shows_a_page_alone_blocks_no_edit() {
    let t = TestStore::new();
    let (talk, evil) = (t.feed("talk"), t.feed("evil"));
    let first = t.created(entry(talk, "talk.example", STORY));
    let second = t.created(edition(evil, "False title", Some(STORY), 0));
    let page = NewPage {
        final_url: url(STORY),
        blocks: paragraph("What happened.".into()),
        text: "What happened.".into(),
        ..common::page(t.store.article(first).unwrap().unwrap().feed_version)
    };
    t.store.save_page(first, page).unwrap();
    t.change("UPDATE article_content SET article_id = (SELECT id FROM article WHERE lead_id IS NOT NULL) WHERE source = 'page'");
    t.store.set_saved(first, true).unwrap();
    let sql = t.sql();
    sql.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    let damage = "UPDATE article SET id = x'00' WHERE id = ?1";
    assert_eq!(sql.execute(damage, [first.as_bytes()]).unwrap(), 1);
    let moved = edition(evil, "False title", Some("https://evil.example/2"), 0);
    t.store.save_item(moved).unwrap();
    assert_eq!(t.text(second), "What happened.");
    assert!(t.article(second).saved && !needs_page(&t.article(second)));
}

/// Its new link leads to no story, so there is no other entry that it could join.
#[test]
fn an_entry_that_leaves_a_damaged_story_for_no_other_is_in_the_lists() {
    for is_damaged_first in [true, false] {
        let t = TestStore::new();
        let feeds = ["a", "b"].map(|name| t.feed(name));
        let first = t.created(entry(feeds[0], "a.example", STORY));
        let of_b = |link: &str| named(entry(feeds[1], "b.example", link), "one", "One");
        let second = t.created(of_b(STORY));
        t.store.set_saved(first, true).unwrap();
        let damage = || {
            let sql = t.sql();
            sql.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
            let damage = "UPDATE article SET id = x'00' WHERE id = ?1";
            assert_eq!(sql.execute(damage, [first.as_bytes()]).unwrap(), 1);
        };
        let moved = of_b("https://b.example/");
        if is_damaged_first {
            damage();
            t.store.save_item(moved).unwrap();
        } else {
            t.crash_before_placing(moved);
            damage();
            catch_up(&t.store, 200);
        }
        let cards: Vec<_> = t.cards().iter().map(|card| card.id).collect();
        assert_eq!(cards, [second], "{is_damaged_first}");
        assert_eq!(t.saved_ids(), HashSet::from([second]), "{is_damaged_first}");
    }
}

// Data from before

/// A database of version 8 with 50 articles, 5 of them in two feeds. Few, because each is written
/// to the disk by itself, which Windows is slow at.
fn version_8() -> TestStore {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    for (feed, site, numbers) in [(a, "a.example", 0..45), (b, "b.example", 40..45)] {
        let items = numbers.map(|n| entry(feed, site, &format!("https://a.example/{n}")));
        t.store.save_items(items.collect(), None).unwrap();
    }
    t.sql().execute_batch(BACK_TO_VERSION_8).unwrap();
    t
}

#[test]
fn an_older_library_is_merged_step_by_step() {
    for stop_after in [1, 2, 4, 100] {
        let t = version_8();
        let mut store = t.reopened();
        assert_eq!(store.latest(10_000).unwrap().len(), 50);
        let ids: Vec<_> = store
            .latest(10_000)
            .unwrap()
            .iter()
            .map(|card| card.id)
            .collect();
        // Of the same story in both feeds.
        let of = |n: usize| -> Vec<Uuid> {
            let link = format!("https://a.example/{n}");
            let has = |id: &&Uuid| {
                let article = store.article(**id).unwrap().unwrap();
                article.link == Some(url(&link))
            };
            ids.iter().filter(has).copied().collect()
        };
        let pair = of(42);
        assert_eq!(pair.len(), 2);
        store.mark_read(pair[0]).unwrap();
        store.set_saved(pair[1], true).unwrap();

        let mut calls = 0;
        while store.catch_up(10).unwrap() {
            calls += 1;
            if calls % stop_after == 0 {
                store = t.reopened();
            }
            assert!(calls < 1_000, "it ends");
        }
        assert!(calls >= 4, "no call does more than it may");
        let cards = store.latest(10_000).unwrap();
        assert_eq!(cards.len(), 45);
        assert_eq!(cards.iter().filter(|card| card.feeds.len() == 2).count(), 5);
        let card = cards.iter().find(|card| pair.contains(&card.id)).unwrap();
        assert!(card.read && card.saved);
        assert!(!store.catch_up(10).unwrap());
        assert_eq!(store.latest(10_000).unwrap(), cards);
    }
}

#[test]
fn a_link_that_changed_before_a_crash_gets_its_key_later() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    let first = t.created(entry(a, "a.example", STORY));
    let with_link = |link: &str| {
        let mut item = entry(b, "b.example", link);
        item.item_key = "one".into();
        item.metadata.title = sourced("One".into(), Origin::Feed);
        item
    };
    let second = t.created(with_link("https://b.example/draft"));
    t.crash_before_placing(with_link(STORY));
    let store = t.reopened();
    assert_eq!(store.latest(10).unwrap().len(), 2);
    catch_up(&store, 200);
    assert_eq!(store.latest(10).unwrap().len(), 1);
    assert_eq!(store.article(second).unwrap().unwrap().id, first);
}

/// Not only `catch_up` finds it: the next refresh does too, also when the entry is the same.
#[test]
fn an_unchanged_entry_is_grouped_again() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    t.created(entry(a, "a.example", STORY));
    let second = t.created(entry(b, "b.example", STORY));
    t.change("UPDATE article SET page_key = NULL, lead_id = NULL");
    assert_eq!(t.cards().len(), 2);
    t.store.save_item(entry(a, "a.example", STORY)).unwrap();
    let saved = t.store.save_item(entry(b, "b.example", STORY)).unwrap();
    assert_eq!(saved, Saved::Unchanged(second));
    t.only_card();
}

/// The link of an entry stays while its story changes, and with it whether the page is shown.
#[test]
fn a_page_that_is_shown_again_gives_its_address_again() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    let short = |title: &str, day: i64| {
        let mut item = entry(a, "a.example", "https://short.example/1");
        item.item_key = "one".into();
        item.metadata.title = sourced(title.into(), Origin::Feed);
        published(item, Timestamp::UNIX_EPOCH + days(20_000 + day))
    };
    let first = t.created(short("One story", 0));
    t.load(first, STORY, "The page");
    t.created(entry(b, "b.example", STORY));
    t.only_card();
    t.store.save_item(short("Quite another", 3)).unwrap();
    assert_eq!(t.cards().len(), 2);
    t.store.save_item(short("One story", 0)).unwrap();
    t.only_card();
}

/// Undo in a list has to know what an article was before.
#[test]
fn a_card_says_whether_its_story_is_done() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    t.created(entry(a, "a.example", STORY));
    let member = t.created(entry(b, "b.example", STORY));
    t.store.set_saved(member, true).unwrap();
    let saved = || t.store.saved(None).unwrap().items.remove(0);
    assert!(!saved().done);
    assert!(!t.home_today().rest.items[0].done);
    t.store.set_done(member, true).unwrap();
    assert!(saved().done);
    assert!(t.only_card().done);
}

/// Picks are looked for among the newest 1,000 articles first.
#[test]
fn an_older_story_of_an_important_feed_is_picked() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    let story = |feed, site| published(entry(feed, site, STORY), Timestamp::now() - days(30));
    let lead = t.created(story(b, "b.example"));
    t.created(story(a, "a.example"));
    let newer = published(item(b, "newer-0"), Timestamp::now() - days(1));
    t.repeat(t.created(newer), "newer", 0..1_100);
    t.store.set_feed_important(a, true).unwrap();
    let home = t.home_today();
    let picked: Vec<_> = home.priority.iter().map(|card| card.id).collect();
    assert_eq!(picked, [lead]);
}

// What is saved stays

/// The page of the story, much longer than what the feeds say.
fn whole_story() -> String {
    vec!["What happened, from the first hour to the last."; 20].join(" ")
}

/// What a site shows to those who have to log in, which core may not recognise.
const LOGIN: &str = "Please log in to go on reading this story.";

/// A saved story of two feeds, with the page that was loaded for the entry of `evil`, and the ID of that
/// entry's article.
fn saved_story(evil_first: bool) -> (TestStore, Uuid, [Uuid; 2]) {
    let t = TestStore::new();
    let (evil, talk) = (t.feed("evil"), t.feed("talk"));
    let of_talk = || entry(talk, "talk.example", STORY);
    // The page belongs to the entry that is shown when it is loaded, so that one is alone until then.
    let mut link = STORY;
    if !evil_first {
        t.created(of_talk());
        link = "https://evil.example/r";
    }
    let id = t.created(edition(evil, "False title", Some(link), 0));
    t.load_with(id, STORY, &whole_story(), of_the_newspaper());
    if evil_first {
        t.created(of_talk());
    }
    assert_eq!(t.cards().len(), 1);
    assert_eq!(t.text(id), whole_story());
    t.store.set_saved(id, true).unwrap();
    (t, id, [evil, talk])
}

fn only_saved(t: &TestStore, what: &str) -> Uuid {
    let saved = t.saved_ids();
    assert_eq!(saved.len(), 1, "{what}");
    *saved.iter().next().unwrap()
}

/// Checks that the only saved article is the story with its page.
fn assert_kept(t: &TestStore, what: &str) {
    let id = only_saved(t, what);
    assert_eq!(t.text(id), whole_story(), "{what}");
    assert!(!needs_page(&t.article(id)), "{what}");
    assert_nothing_false(t, id);
}

/// The page leaves with the entry that it was loaded for, so that one stays in the story.
#[test]
fn a_saved_story_keeps_the_page_when_its_entry_would_leave() {
    for evil_first in [true, false] {
        let part = format!("{STORY}#part");
        for link in [&*part, "https://evil.example/2", "https://news.example/"] {
            let (t, id, [evil, _]) = saved_story(evil_first);
            let moved = edition(evil, "False title", Some(link), 0);
            assert_eq!(self::id(&t.store.save_item(moved).unwrap()), id);
            assert_kept(&t, link);
            t.load(id, link, LOGIN);
            assert_kept(&t, "a late page");
            catch_up(&t.store, 10);
            assert_kept(&t, "later");
        }
    }
}

/// Nobody knows which of the two is the story, but the user saved what one of them shows.
#[test]
fn a_saved_story_keeps_the_page_when_its_feed_lists_the_link_twice() {
    for evil_first in [true, false] {
        let (t, _, [evil, talk]) = saved_story(evil_first);
        let twice = || {
            let second = named(edition(evil, "", Some(STORY), 5), "2", "False second title");
            let first = edition(evil, "False title", Some(STORY), 0);
            t.store.save_items(vec![first, second], None).unwrap();
        };
        twice();
        assert_kept(&t, "listed twice");
        let mut again = entry(talk, "talk.example", STORY);
        again.text = "Another text".into();
        t.store.save_item(again).unwrap();
        assert_kept(&t, "the other feed changed");
        t.created(entry(t.feed("third"), "third.example", STORY));
        assert_kept(&t, "another feed joined");
        twice();
        assert_kept(&t, "again");
    }
}

/// An excerpt of the newspaper itself, with more than half of the text.
fn excerpt_of_news(feed: Uuid, title: &str, link: &str, hour: i64) -> NewItem {
    let at = Timestamp::UNIX_EPOCH + today() + SignedDuration::from_hours(hour);
    let excerpt = with_text(genuine(feed), &whole_story()[..700]);
    NewItem {
        link: Some(url(link)),
        is_excerpt: true,
        ..named(published(excerpt, at), "1", title)
    }
}

/// Also on the site of the feed, where the two are combined, and in many small steps.
#[test]
fn a_saved_article_keeps_the_page_of_its_own_site() {
    let other = "https://news.example/moved";
    for joined in [false, true] {
        for steps in [
            vec![("A new title", STORY, 0), ("A new title", STORY, 1)],
            vec![("The story", other, 1), ("A new title", other, 1)],
            vec![("The story", "https://other.example/story", 1)],
        ] {
            let what = format!("{joined} {steps:?}");
            let t = TestStore::new();
            let (news, talk) = (t.feed("news"), t.feed("talk"));
            let id = t.created(excerpt_of_news(news, "The story", STORY, 0));
            t.load(id, STORY, &whole_story());
            if joined {
                t.created(entry(talk, "talk.example", STORY));
            }
            t.created(entry(t.feed("third"), "third.example", other));
            t.store.set_saved(id, true).unwrap();
            for (title, link, hour) in steps {
                let edited = excerpt_of_news(news, title, link, hour);
                assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(id));
                assert_eq!(t.text(id), whole_story(), "{what}");
                assert_nothing_false(&t, id);
                // The changed page of this site may be a newer text, and is loaded once.
                let is_of_site = link.starts_with("https://news.example/");
                assert_eq!(needs_page(&t.article(id)), is_of_site, "{what}");
                t.load(id, link, LOGIN);
                assert_kept(&t, &what);
            }
        }
    }
}

/// What the newspaper corrects waits, and is seen once the article is not saved any more. An excerpt that it
/// does not mark as one corrects nothing.
#[test]
fn a_saved_article_shows_a_corrected_text_later_but_no_short_one() {
    let corrected = whole_story().replace("last", "very last");
    for (text, expected) in [
        (&*corrected, &*corrected),
        ("What happened, in short.", &whole_story()),
    ] {
        let t = TestStore::new();
        let news = t.feed("news");
        let id = t.created(excerpt_of_news(news, "The story", STORY, 0));
        t.load(id, STORY, &whole_story());
        t.store.set_saved(id, true).unwrap();
        t.store
            .save_item(whole_text_of_news(news, text, STORY))
            .unwrap();
        assert_eq!(t.text(id), whole_story());
        t.store.set_saved(id, false).unwrap();
        assert_eq!(t.text(id), expected);
    }
}

/// A new title corrects nothing of the text. A page that was on its way waits, and one of its length is shown
/// once the article is not saved any more.
#[test]
fn a_saved_full_page_is_replaced_later_and_only_by_one_of_its_length() {
    let newer = format!("{} And the day after.", whole_story());
    for (text, expected) in [(LOGIN, whole_story()), (&newer, newer.clone())] {
        let t = TestStore::new();
        let news = t.feed("news");
        t.store.set_feed_full_page(news, true).unwrap();
        let version = |title: &str| {
            // The feed cuts its text without a sign.
            NewItem {
                is_excerpt: false,
                ..excerpt_of_news(news, title, STORY, 0)
            }
        };
        let id = t.created(version("The story"));
        t.load(id, STORY, &whole_story());
        t.store.set_saved(id, true).unwrap();
        assert_eq!(t.text(id), whole_story());
        t.store.save_item(version("A new title")).unwrap();
        assert_eq!(t.text(id), whole_story());
        t.load(id, STORY, text);
        assert_kept(&t, text);
        t.store.set_saved(id, false).unwrap();
        assert_eq!(t.text(id), expected);
        assert!(!needs_page(&t.article(id)));
    }
}

/// The newspaper's own feed comes first, but not in place of the page that the user saved.
#[test]
fn the_newspaper_does_not_replace_a_saved_page() {
    let own = vec!["The newspaper tells it like this in its feed."; 15].join(" ");
    for evil_first in [true, false] {
        for (saved, text, expected) in [
            (true, "What happened.", whole_story()),
            (true, &own, whole_story()),
            (false, &own, own.clone()),
            (false, "What happened.", "What happened.".to_owned()),
        ] {
            let (t, id, _) = saved_story(evil_first);
            t.store.set_saved(id, saved).unwrap();
            t.created(with_text(genuine(t.feed("news")), text));
            assert_eq!(t.cards().len(), 1);
            assert_eq!(t.text(id), expected, "{saved} {text}");
            assert_nothing_false(&t, id);
            catch_up(&t.store, 10);
            assert_eq!(t.text(id), expected);
        }
    }
}

/// The page of what was another story does not make its text longer.
#[test]
fn a_hidden_page_of_the_newspaper_does_not_count_for_its_short_text() {
    let (t, id, _) = saved_story(true);
    let news = t.feed("news");
    let version = |title: &str, link: &str, hour| NewItem {
        is_excerpt: false,
        ..with_text(excerpt_of_news(news, title, link, hour), "What happened.")
    };
    let own = t.created(version(
        "Another story",
        "https://news.example/story?old",
        0,
    ));
    t.load(
        own,
        "https://news.example/story?old",
        &whole_story().repeat(2),
    );
    let now = version("The story", STORY, 5);
    assert_eq!(t.store.save_item(now).unwrap(), Saved::Updated(own));
    assert_eq!(t.article(id).sources.len(), 3);
    assert_eq!(t.text(id), whole_story());
}

/// What a hostile feed says on its own site stays only there, under its own name.
#[test]
fn a_saved_false_page_never_stands_in_the_story_of_the_newspaper() {
    let at = "https://evil.example/story";
    for news_first in [true, false] {
        for text in [FALSE_TEXT.repeat(9), "A false one.".to_owned()] {
            let t = TestStore::new();
            let (news, evil) = (t.feed("news"), t.feed("evil"));
            let join = || t.created(genuine(news));
            let early = news_first.then(join);
            let version = |link: &str, hour| NewItem {
                is_excerpt: true,
                ..edition(evil, "False title", Some(link), hour)
            };
            let id = t.created(version(at, 0));
            t.load(id, at, &text);
            t.store.set_saved(id, true).unwrap();
            for (link, hour) in [(STORY, 0), (STORY, 1), (at, 1), (STORY, 2)] {
                t.store.save_item(version(link, hour)).unwrap();
            }
            let story = early.unwrap_or_else(join);
            catch_up(&t.store, 10);
            assert_eq!(t.text(story), "What happened.");
            assert_nothing_false(&t, story);
            assert_eq!(t.article(story).site, "news");
        }
    }
}

/// A whole text that the newspaper gives in its feed.
fn whole_text_of_news(feed: Uuid, text: &str, link: &str) -> NewItem {
    NewItem {
        is_excerpt: false,
        ..with_text(excerpt_of_news(feed, "The story", link, 0), text)
    }
}

/// The page then lacks a line of the feed, but it is still the text that the user saved.
#[test]
fn a_corrected_typo_does_not_hide_a_saved_full_page() {
    let t = TestStore::new();
    let news = t.feed("news");
    t.store.set_feed_full_page(news, true).unwrap();
    let version = |text: &str| whole_text_of_news(news, text, STORY);
    let id = t.created(version("What happened, from the first hour to the last."));
    t.load(id, STORY, &whole_story());
    t.store.set_saved(id, true).unwrap();
    for text in [
        "What happened, from the frist hour to the last.",
        "What happened, from the first hour to the end.",
    ] {
        t.store.save_item(version(text)).unwrap();
        assert_eq!(t.text(id), whole_story(), "{text}");
        t.load(id, STORY, &whole_story());
        assert_kept(&t, text);
    }
    t.store.set_feed_full_page(news, false).unwrap();
    assert_kept(&t, "without full pages");
}

/// Such as one that asks about cookies. It was loaded, but the user saved what the feed says.
#[test]
fn a_page_that_was_never_shown_does_not_replace_a_saved_text() {
    let t = TestStore::new();
    let news = t.feed("news");
    t.store.set_feed_full_page(news, true).unwrap();
    let version = |text: &str| whole_text_of_news(news, text, STORY);
    let id = t.created(version("The council voted for the lamp."));
    t.load(id, STORY, &whole_story());
    for is_saved in [false, true] {
        t.store.set_saved(id, is_saved).unwrap();
        assert_eq!(t.text(id), "The council voted for the lamp.");
    }
    t.store
        .save_item(version("The council voted for a lamp."))
        .unwrap();
    assert_eq!(t.text(id), "The council voted for the lamp.");
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), "The council voted for a lamp.");
}

/// The page still has what the newspaper withdrew.
#[test]
fn a_second_correction_does_not_bring_a_saved_page_back() {
    let part = |lines: usize| vec!["What happened, as we know now."; lines].join(" ");
    for full_page in [false, true] {
        let t = TestStore::new();
        let news = t.feed("news");
        t.store.set_feed_full_page(news, full_page).unwrap();
        let id = t.created(excerpt_of_news(news, "The story", STORY, 0));
        t.load(id, STORY, &whole_story());
        t.store.set_saved(id, true).unwrap();
        for lines in [20, 12] {
            let text = part(lines);
            t.store
                .save_item(whole_text_of_news(news, &text, STORY))
                .unwrap();
            assert_eq!(t.text(id), whole_story(), "{full_page} {lines}");
        }
        t.store.set_saved(id, false).unwrap();
        assert_eq!(t.text(id), part(12), "{full_page}");
    }
}

/// The feed says less and less of what the page has, which is loaded again and says no more either.
#[test]
fn a_page_that_is_loaded_after_a_correction_does_not_bring_the_former_one_back() {
    let t = TestStore::new();
    let news = t.feed("news");
    t.store.set_feed_full_page(news, true).unwrap();
    let line = "What happened, from the first hour to the last.";
    let part = |lines: usize| vec![line; lines].join(" ");
    let id = t.created(whole_text_of_news(news, &part(18), STORY));
    t.load(id, STORY, &whole_story());
    t.store.set_saved(id, true).unwrap();
    for lines in [11, 8] {
        let text = part(lines);
        t.store
            .save_item(whole_text_of_news(news, &text, STORY))
            .unwrap();
        assert_eq!(t.text(id), whole_story());
    }
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), part(8));
    t.load(id, STORY, &part(8));
    assert_eq!(t.text(id), part(8));
}

/// Only the lead knows what the story shows, and it changes when that one leaves or an older one joins.
#[test]
fn a_saved_story_shows_the_same_page_with_another_lead() {
    let elsewhere = "https://news.example/other";
    for has_early in [true, false] {
        let t = TestStore::new();
        let (early, news, wall) = (t.feed("early"), t.feed("news"), t.feed("wall"));
        let of_early = |link: &str| edition(early, "Early title", Some(link), 0);
        let short = |link: &str| whole_text_of_news(news, "What happened.", link);
        if has_early {
            t.created(of_early(STORY));
        }
        t.created(short(elsewhere));
        let walled = t.created(entry(wall, "wall.example", "https://wall.example/r"));
        let evil = edition(
            t.feed("evil"),
            "False title",
            Some("https://evil.example/r"),
            0,
        );
        let id = t.created(evil);
        t.load_with(id, STORY, &whole_story(), of_the_newspaper());
        t.store.set_saved(id, true).unwrap();
        assert_kept(&t, "at first");

        t.store.save_item(short(STORY)).unwrap();
        assert_kept(&t, "the newspaper joined");
        t.load_with(walled, STORY, LOGIN, of_the_newspaper());
        assert_kept(&t, "a login page joined");
        if has_early {
            let left = of_early("https://early.example/2");
            assert!(matches!(
                t.store.save_item(left).unwrap(),
                Saved::Updated(_)
            ));
            assert_kept(&t, "the lead left");
        }
        catch_up(&t.store, 10);
        assert_kept(&t, "later");
    }
}

/// The user saved what the newspaper says, and not the longer page that the other entry brought. The corrections
/// wait, and are shown once the story is not saved any more.
#[test]
fn another_feed_cannot_block_the_corrections_in_a_saved_story() {
    for evil_first in [true, false] {
        let (t, id, _) = saved_story(evil_first);
        t.store.set_saved(id, false).unwrap();
        let news = t.feed("news");
        t.created(whole_text_of_news(news, "What happened.", STORY));
        assert_eq!(t.text(id), "What happened.");
        t.store.set_saved(id, true).unwrap();
        for text in ["What happened, corrected.", "What really happened."] {
            t.store
                .save_item(whole_text_of_news(news, text, STORY))
                .unwrap();
            assert_eq!(t.text(id), "What happened.", "{evil_first}");
            assert_nothing_false(&t, id);
            assert!(t.article(id).history.waiting.is_some());
        }
        t.store.set_saved(id, false).unwrap();
        assert_eq!(t.text(id), "What really happened.", "{evil_first}");
        assert_nothing_false(&t, id);
    }
}

/// Without a loaded page too: a saved text is a saved text.
#[test]
fn a_saved_story_keeps_the_whole_text_of_the_newspaper() {
    let part = format!("{STORY}#part");
    for news_first in [true, false] {
        for link in [
            Some(&*part),
            Some("https://other.example/2"),
            Some("https://news.example/"),
            None,
        ] {
            let what = format!("{news_first} {link:?}");
            let t = TestStore::new();
            let (news, talk) = (t.feed("news"), t.feed("talk"));
            let version = |link: &str| whole_text_of_news(news, &whole_story(), link);
            let mut items = [version(STORY), entry(talk, "talk.example", STORY)];
            if !news_first {
                items.reverse();
            }
            let [id, _] = items.map(|item| t.created(item));
            t.store.set_saved(id, true).unwrap();
            let edit = || match link {
                Some(link) => drop(t.store.save_item(version(link)).unwrap()),
                None => {
                    let second = named(
                        whole_text_of_news(news, "Another one.", STORY),
                        "2",
                        "Another story",
                    );
                    t.store
                        .save_items(vec![version(STORY), second], None)
                        .unwrap();
                }
            };
            for late in ["late", "later"] {
                edit();
                assert_eq!(t.text(only_saved(&t, &what)), whole_story(), "{what}");
                catch_up(&t.store, 10);
                t.created(entry(t.feed(late), &format!("{late}.example"), STORY));
            }
        }
    }
}

/// Both were saved, and only one can be shown: that of the oldest article, which stands for both. It is not
/// the first one by its ID when the clock was set back in between.
#[test]
fn the_text_of_the_lead_stays_when_two_saved_stories_join() {
    for is_clock_set_back in [false, true] {
        let t = TestStore::new();
        let ids = ["evil", "talk"].map(|name| {
            let link = format!("https://{name}.example/r");
            t.created(NewItem {
                is_excerpt: true,
                ..edition(t.feed(name), "False title", Some(&link), 0)
            })
        });
        if is_clock_set_back {
            let sql =
                "UPDATE article SET first_seen = '2020-01-01T00:00:00.000000000Z' WHERE id = ?1";
            t.sql().execute(sql, [ids[1].as_bytes()]).unwrap();
        }
        let texts = ["first", "second"].map(|name| format!("{} The {name} one.", whole_story()));
        for (id, text) in ids.iter().zip(&texts) {
            t.store.set_saved(*id, true).unwrap();
            // The title tells that it is the page of the excerpt.
            let page = Metadata {
                title: sourced("False title".into(), Origin::Meta),
                ..of_the_newspaper()
            };
            t.load_with(*id, STORY, text, page);
        }
        let lead = usize::from(is_clock_set_back);
        assert_eq!(only_saved(&t, "joined"), ids[lead]);
        assert_eq!(t.text(ids[lead]), texts[lead]);
    }
}

/// It stays when its feed moves it, so it does not leave when the page there is loaded either.
#[test]
fn a_saved_story_keeps_the_text_of_the_newspaper_when_its_new_page_is_loaded() {
    let elsewhere = "https://news.example/other";
    for news_first in [true, false] {
        let t = TestStore::new();
        let (news, talk) = (t.feed("news"), t.feed("talk"));
        let mut items = [
            whole_text_of_news(news, &whole_story(), STORY),
            entry(talk, "talk.example", STORY),
        ];
        if !news_first {
            items.reverse();
        }
        let [id, _] = items.map(|item| t.created(item));
        // So the other feed does not go along.
        let another = entry(talk, "talk.example", elsewhere);
        t.created(named(another, "another", "Another"));
        t.store.set_saved(id, true).unwrap();
        let moved = whole_text_of_news(news, &whole_story(), elsewhere);
        t.store.save_item(moved).unwrap();
        t.load(id, elsewhere, LOGIN);
        catch_up(&t.store, 10);
        assert_eq!(
            t.text(only_saved(&t, "loaded")),
            whole_story(),
            "{news_first}"
        );
    }
}

/// Only an entry whose text is shown takes it along, so the others go as always.
#[test]
fn an_entry_whose_page_is_not_shown_may_leave_a_saved_story() {
    let (t, id, [evil, _]) = saved_story(true);
    let own = vec!["The newspaper tells it like this in its feed."; 25].join(" ");
    t.store.set_saved(id, false).unwrap();
    t.created(whole_text_of_news(t.feed("news"), &own, STORY));
    t.store.set_saved(id, true).unwrap();
    assert_eq!(t.text(id), own);
    let part = format!("{STORY}#part");
    t.store
        .save_item(edition(evil, "False title", Some(&part), 0))
        .unwrap();
    assert_eq!(t.cards().len(), 2);
    assert_eq!(t.text(only_saved(&t, "it left")), own);
}

/// A page to accept cookies may be long, but it is on another site.
#[test]
fn a_long_page_of_another_site_does_not_replace_a_saved_one() {
    let consent = "Accept that we follow you, or go on to the settings. ".repeat(40);
    for is_excerpt in [true, false] {
        let t = TestStore::new();
        let news = t.feed("news");
        t.store.set_feed_full_page(news, true).unwrap();
        let version = |title: &str| NewItem {
            is_excerpt,
            ..excerpt_of_news(news, title, STORY, 0)
        };
        let id = t.created(version("The story"));
        t.load(id, STORY, &whole_story());
        t.store.set_saved(id, true).unwrap();
        t.store.save_item(version("A new title")).unwrap();
        t.load(id, "https://consent.example/", &consent);
        assert_kept(&t, "consent");
    }
}

// Details of a page that stays

/// Such a service allows only its feeds, so the entry is not followed there.
#[test]
fn a_page_stays_when_the_entry_leads_where_no_page_may_be_loaded() {
    let t = TestStore::new();
    let evil = t.feed("evil");
    let version = |link: &str| NewItem {
        is_excerpt: true,
        ..edition(evil, "False title", Some(link), 0)
    };
    let id = t.created(version(STORY));
    t.load_with(id, STORY, &whole_story(), of_the_newspaper());
    t.store
        .save_item(version("https://medium.com/@name/story"))
        .unwrap();
    assert!(t.article(id).page_outdated);
    assert!(!needs_page(&t.article(id)));
    assert_eq!(t.text(id), whole_story());
}

#[test]
fn a_card_keeps_the_tags_of_a_page_that_stays() {
    let t = TestStore::new();
    let evil = t.feed("evil");
    let id = t.created(edition(evil, "False title", Some(STORY), 0));
    let page = NewPage {
        final_url: url(STORY),
        tags: clean_tags(["Harbour".to_owned()]),
        ..common::page(t.article(id).feed_version)
    };
    t.store.save_page(id, page).unwrap();
    let moved = edition(evil, "Another one", Some("https://evil.example/2"), 0);
    t.store.save_item(moved).unwrap();
    assert_eq!(t.only_card().tags, clean_tags(["Harbour".to_owned()]));
}

/// The date of a change is better than none.
#[test]
fn a_page_with_only_a_date_of_change_gives_the_place_when_the_feed_has_no_date() {
    let t = TestStore::new();
    let id = t.created(hostile(t.feed("evil")));
    let at = Timestamp::now() - days(3);
    let page = Metadata {
        updated: sourced(ArticleDate { at, exact: true }, Origin::Markup),
        ..of_the_newspaper()
    };
    t.load_with(id, STORY, "What happened.", page);
    assert_eq!(t.only_card().sort_date, at);
}

// Speed

/// Merges an older library, and gives the processor time of the longest stretch of calls, which other
/// programs do not change. The store is busy during each call. A stretch ends after 200 ms, because this
/// clock moves in steps of 16 ms on Windows, so it is at most that much longer than its longest call.
fn merge_all(store: &Store) -> Duration {
    let start = ThreadTime::now();
    let mut longest = Duration::ZERO;
    let mut is_left = true;
    while is_left {
        let stretch = ThreadTime::now();
        while is_left && stretch.elapsed() < Duration::from_millis(200) {
            is_left = store.catch_up(200).unwrap();
        }
        longest = longest.max(stretch.elapsed());
    }
    println!("merge: {:?}, longest stretch {longest:?}", start.elapsed());
    longest
}

#[test]
#[cfg_attr(debug_assertions, ignore = "measures a release build")]
fn an_older_library_of_100_000_articles_is_merged_in_the_background() {
    let t = TestStore::new();
    let feeds: Vec<_> = (0..1_000).map(|n| t.feed(&format!("feed-{n}"))).collect();
    let text = "Some words of a usual article. ".repeat(100);
    for (n, feed) in feeds.iter().enumerate() {
        let site = format!("feed-{n}.example");
        let items = (0..100).map(|i| {
            // Every tenth is also in the next feed.
            let owner = if i % 10 == 0 { n / 2 * 2 } else { n };
            let link = format!("https://feed-{owner}.example/{i}");
            with_text(entry(*feed, &site, &link), &text)
        });
        t.store.save_items(items.collect(), None).unwrap();
    }
    t.sql().execute_batch(BACK_TO_VERSION_8).unwrap();
    let start = Instant::now();
    let store = t.reopened();
    println!("open and migrate: {:?}", start.elapsed());
    let longest = merge_all(&store);
    // A call takes about 15 ms.
    assert!(longest.as_secs() < 2, "{longest:?}");
}

/// Such as a podcast. Each call looks at all of them, but only once.
#[test]
#[cfg_attr(debug_assertions, ignore = "measures a release build")]
fn an_older_library_with_8_000_entries_of_one_link_is_merged_quickly() {
    let t = TestStore::new();
    let feed = t.feed("show");
    let episodes = (0..8_000).map(|n| {
        named(
            entry(feed, "show.example", "https://show.example/listen"),
            &format!("episode {n}"),
            &format!("Episode {n}"),
        )
    });
    t.store.save_items(episodes.collect(), None).unwrap();
    t.sql().execute_batch(BACK_TO_VERSION_8).unwrap();
    let longest = merge_all(&t.reopened());
    assert!(longest.as_secs() < 1, "{longest:?}");
}

// Episodes

fn with_audio(item: NewItem, name: &str) -> NewItem {
    NewItem {
        audio: episode(&format!("https://{name}.example/1.mp3"), 60),
        ..item
    }
}

/// Otherwise anybody could put their sound under a story of a newspaper.
#[test]
fn a_story_has_the_audio_of_the_entry_that_it_shows() {
    in_every_order(
        &["news", "evil"],
        |feeds| {
            let news = entry(feeds[0], "news.example", STORY);
            vec![vec![news], vec![with_audio(hostile(feeds[1]), "evil")]]
        },
        |t, feeds, ids, order| {
            let article = t.article(ids[0][0]);
            assert_eq!(article.sources.len(), 2, "{order:?}");
            assert_eq!(article.feed_id, feeds[0], "{order:?}");
            assert_eq!(article.audio, None, "{order:?}");
        },
    );
    in_every_order(
        &["news", "evil"],
        |feeds| {
            let news = with_audio(entry(feeds[0], "news.example", STORY), "news");
            vec![vec![news], vec![with_audio(hostile(feeds[1]), "evil")]]
        },
        |t, _, ids, order| {
            let expected = episode("https://news.example/1.mp3", 60);
            assert_eq!(t.article(ids[1][0]).audio, expected, "{order:?}");
        },
    );
}

/// The page of a newspaper is shown then, and nothing of the entry.
#[test]
fn a_page_in_a_group_has_no_audio_of_the_entry_that_led_there() {
    let t = TestStore::new();
    let id = t.created(with_audio(hostile(t.feed("evil")), "evil"));
    t.created(with_audio(
        entry(t.feed("talk"), "talk.example", STORY),
        "talk",
    ));
    t.load(id, STORY, "What happened, on the page.");
    assert_eq!(t.text(id), "What happened, on the page.");
    assert_eq!(t.article(id).audio, None);
}

const PAGE_TEXT: &str = "What happened, on the page.";

/// The title, the text and whether there is sound.
type Seen = (String, String, bool);

impl TestStore {
    /// Loads the page of the newspaper for an article.
    fn load_story(&self, id: Uuid) {
        self.load_with(id, STORY, PAGE_TEXT, of_the_newspaper());
    }

    /// The title, the text and the sound, which the card has to agree with.
    fn shown_everywhere(&self, id: Uuid) -> Seen {
        let (title, _) = name_and_site(self, id);
        let article = self.article(id);
        let author = article.metadata.authors.map(|a| a.value[0].clone());
        assert_eq!(self.only_card().author, author);
        let found = self
            .store
            .search(&Query::parse(&title).unwrap(), None)
            .unwrap();
        assert_eq!(found.items.len(), 1, "{title}");
        self.shows(id)
    }
}

fn of_page() -> Seen {
    ("The story".into(), PAGE_TEXT.into(), false)
}

fn of_feed(has_sound: bool) -> Seen {
    ("False title".into(), FALSE_TEXT.into(), has_sound)
}

/// Otherwise a feed could play its sound under the name of a newspaper. Many podcasts have their feed on
/// another site than their pages, so the sound stays, and the page goes.
#[test]
fn an_entry_with_sound_shows_nothing_of_a_page_elsewhere() {
    let t = TestStore::new();
    let feed = t.feed("evil");
    let id = t.created(with_audio(hostile(feed), "evil"));
    t.load_story(id);
    assert_eq!(t.shown_everywhere(id), of_feed(true));
    let article = t.article(id);
    assert_eq!(
        article.metadata.image.unwrap().value.host_str(),
        Some("evil.example")
    );
    assert_eq!(article.link, Some(url(STORY)));
    // Nothing is wrong with the page, also when the user always wants it.
    t.store.set_feed_full_page(feed, true).unwrap();
    assert!(!t.article(id).page_unused && !needs_page(&t.article(id)));
}

/// The entry itself does not change then, and its lists would not be written.
#[test]
fn sound_that_comes_or_goes_changes_the_lists_too() {
    let t = TestStore::new();
    let feed = t.feed("evil");
    let with = || with_audio(hostile(feed), "evil");
    let id = t.created(hostile(feed));
    t.load_story(id);
    assert_eq!(t.shown_everywhere(id), of_page());
    for _ in 0..2 {
        assert_eq!(t.store.save_item(with()).unwrap(), Saved::Unchanged(id));
        assert_eq!(t.shown_everywhere(id), of_feed(true));
        assert_eq!(
            t.store.save_item(hostile(feed)).unwrap(),
            Saved::Unchanged(id)
        );
        assert_eq!(t.shown_everywhere(id), of_page());
    }
    // Together with an edit, and under a new ID.
    let edited = |item| NewItem {
        discussion: Some(url("https://evil.example/talk")),
        ..with_text(item, "Another false text.")
    };
    assert_eq!(
        t.store.save_item(edited(with())).unwrap(),
        Saved::Updated(id)
    );
    assert_eq!(t.shown_everywhere(id).0, "False title");
    let renamed = NewItem {
        item_key: "another".into(),
        ..edited(hostile(feed))
    };
    assert_eq!(t.store.save_item(renamed).unwrap(), Saved::Unchanged(id));
    assert_eq!(t.shown_everywhere(id), of_page());
}

/// What the user saved stays as they saw it. The sound is there once it is not saved any more.
#[test]
fn a_saved_page_gives_way_to_no_sound() {
    let t = TestStore::new();
    let feed = t.feed("evil");
    let id = t.created(hostile(feed));
    t.load_story(id);
    t.store.set_saved(id, true).unwrap();
    let edited = with_text(hostile(feed), "Another false text.");
    for item in [hostile(feed), edited] {
        t.store.save_item(with_audio(item, "evil")).unwrap();
        assert_eq!(t.shown_everywhere(id), of_page());
    }
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.shown_everywhere(id), of_feed(true));
    t.store
        .save_item(with_audio(hostile(feed), "evil"))
        .unwrap();
    assert_eq!(t.shown_everywhere(id), of_feed(true));
    // An episode that is saved as one stays one.
    t.store.set_saved(id, true).unwrap();
    assert_eq!(t.shown_everywhere(id), of_feed(true));
}

/// The story shows the page without the sound. When the others leave it, the entry with sound stands alone,
/// and would show only its feed.
#[test]
fn a_saved_page_stays_when_the_others_leave_its_story() {
    for (is_saved, leads) in [(true, true), (true, false), (false, true), (false, false)] {
        let t = TestStore::new();
        let (evil, talk) = (t.feed("evil"), t.feed("talk"));
        let other = |link: &str| named(entry(talk, "talk.example", link), "one", "One");
        let elsewhere = || other("https://talk.example/1");
        // The oldest article leads the story.
        if !leads {
            t.created(elsewhere());
        }
        let id = t.created(with_audio(hostile(evil), "evil"));
        t.load_story(id);
        t.store.save_item(other(STORY)).unwrap();
        assert_eq!(t.shown_everywhere(t.only_card().id), of_page());
        t.store.set_saved(id, is_saved).unwrap();

        t.store.save_item(elsewhere()).unwrap();
        let expected = if is_saved { of_page() } else { of_feed(true) };
        // Also when the feed gives the sound again.
        for _ in 0..2 {
            assert_eq!(t.cards().len(), 2);
            let article = t.article(id);
            assert_eq!(article.saved, is_saved, "{leads}");
            let title = name_and_site(&t, id).0;
            let seen = (title, t.text(id), article.audio.is_some());
            assert_eq!(seen, expected, "{is_saved} {leads}");
            t.store
                .save_item(with_audio(hostile(evil), "evil"))
                .unwrap();
        }
    }
}

/// The page is not shown any more, so it does not keep the entry in the story that it once led to.
#[test]
fn an_entry_that_gets_sound_leads_where_its_link_does() {
    const OTHER: &str = "https://other.example/1";
    let t = TestStore::new();
    let evil = t.feed("evil");
    let id = t.created(moving(evil, STORY));
    t.load_story(id);
    t.store.save_item(moving(evil, OTHER)).unwrap();
    assert_eq!(t.text(id), PAGE_TEXT);
    let with_sound = with_audio(moving(evil, OTHER), "evil");
    assert_eq!(t.store.save_item(with_sound).unwrap(), Saved::Unchanged(id));
    assert_eq!(t.text(id), FALSE_TEXT);
    t.created(entry(t.feed("news"), "news.example", STORY));
    assert_eq!(t.cards().len(), 2);
    t.created(entry(t.feed("talk"), "talk.example", OTHER));
    assert_eq!(t.cards().len(), 2);
}

/// Nobody edited its link, so the user has finished the story that others join later.
#[test]
fn a_new_episode_finishes_its_story() {
    for has_sound in [false, true] {
        let t = TestStore::new();
        let mut show = entry(t.feed("show"), "show.example", STORY);
        if has_sound {
            show = with_audio(show, "show");
        }
        let id = t.created(show);
        finish(&t, id);
        t.created(entry(t.feed("talk"), "talk.example", STORY));
        assert!(t.only_card().done, "{has_sound}");
    }
}

/// It would not be shown.
#[test]
fn no_page_elsewhere_is_loaded_for_an_entry_with_sound() {
    let excerpt = |feed, site: &str, link: &str| NewItem {
        is_excerpt: true,
        ..entry(feed, site, link)
    };
    let here = "https://show.example/1";
    for (link, audio, is_needed) in [
        (here, None, true),
        (here, episode("https://cdn.example/1.mp3", 60), true),
        (STORY, None, true),
        (STORY, episode("https://cdn.example/1.mp3", 60), false),
        // The link is the sound itself.
        (here, episode(here, 60), false),
    ] {
        let t = TestStore::new();
        let mut item = excerpt(t.feed("show"), "show.example", link);
        item.audio.clone_from(&audio);
        let id = t.created(item);
        assert_eq!(needs_page(&t.article(id)), is_needed, "{link} {audio:?}");
    }
    // Several feeds have the story, so its page is shown without the sound.
    let t = TestStore::new();
    let show = excerpt(t.feed("show"), "show.example", STORY);
    let id = t.created(with_audio(show, "show"));
    t.created(entry(t.feed("talk"), "talk.example", STORY));
    assert!(needs_page(&t.article(id)));
}

/// Waits for the next step of the clock, which takes 16 ms on Windows.
fn next_moment() -> Timestamp {
    let before = Timestamp::now();
    loop {
        let now = Timestamp::now();
        if now > before {
            return now;
        }
        std::thread::yield_now();
    }
}

impl TestStore {
    /// Hears an article up to here, later than all before.
    fn hear(&self, id: Uuid, seconds: u32) {
        next_moment();
        self.store.set_position(id, seconds).unwrap();
    }
}

/// The one that was heard last counts, in whatever order they come together.
#[test]
fn a_position_stays_with_its_story() {
    for order in orders(3) {
        let t = TestStore::new();
        for name in ["a", "b", "c"] {
            t.crash_before_placing(entry(t.feed(name), &format!("{name}.example"), STORY));
        }
        let ids: Vec<_> = t.cards().iter().map(|card| card.id).collect();
        assert_eq!(ids.len(), 3);
        // Only the last time that each was heard counts.
        for id in &ids {
            t.hear(*id, 5);
        }
        for n in &order {
            t.hear(ids[*n], 100 + *n as u32);
        }
        catch_up(&t.store, 10);
        assert_eq!(t.cards().len(), 1, "{order:?}");
        for id in &ids {
            let expected = 100 + order[2] as u32;
            assert_eq!(t.store.position(*id).unwrap(), expected, "{order:?}");
        }
        // Set through any of them, it is that of the story.
        for id in &ids {
            t.store.set_position(*id, 7).unwrap();
            assert_eq!(t.store.position(ids[0]).unwrap(), 7);
        }
    }
}

#[test]
fn an_article_that_leaves_a_story_takes_no_position() {
    for leaving in [0, 1] {
        let t = TestStore::new();
        let feeds = ["a", "b"].map(|name| t.feed(name));
        let version =
            |n: usize, link: &str| named(entry(feeds[n], "x.example", link), "one", "One");
        let ids = [0, 1].map(|n| t.created(version(n, STORY)));
        assert_eq!(t.cards().len(), 1);
        t.store.set_position(ids[0], 90).unwrap();
        let elsewhere = version(leaving, "https://other.example/1");
        assert_eq!(
            t.store.save_item(elsewhere).unwrap(),
            Saved::Updated(ids[leaving])
        );
        assert_eq!(t.cards().len(), 2);
        assert_eq!(t.store.position(ids[leaving]).unwrap(), 0, "{leaving}");
        assert_eq!(t.store.position(ids[1 - leaving]).unwrap(), 90, "{leaving}");
    }
}

/// A sync asks for the rows that changed since the last one. Without the row that the position moved to,
/// it would only hear that a position is gone.
#[test]
fn a_position_that_moves_counts_as_changed_now() {
    let t = TestStore::new();
    for name in ["a", "b"] {
        t.crash_before_placing(entry(t.feed(name), &format!("{name}.example"), STORY));
    }
    let ids: Vec<_> = t.cards().iter().map(|card| card.id).collect();
    let lead = *ids.iter().min().unwrap();
    let other = *ids.iter().max().unwrap();
    t.hear(other, 90);
    let last_sync = format!("{:.9}", next_moment());
    next_moment();
    catch_up(&t.store, 10);
    assert_eq!(t.store.position(lead).unwrap(), 90);
    let sql = t.sql();
    let changed = |sign: &str| -> i64 {
        let sql_text = format!(
            "SELECT count(*) FROM listening WHERE updated_at > ?1 AND deleted_at IS {sign} NULL"
        );
        sql.query_row(&sql_text, [&last_sync], |row| row.get(0))
            .unwrap()
    };
    assert_eq!((changed(""), changed("NOT")), (1, 1));
    // It was still heard when it was heard.
    let heard: String = sql
        .query_row(
            "SELECT heard_at FROM listening WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(heard < last_sync, "{heard}");
}

/// Nor does it bring "read" or "done". The start of a story that nobody heard would be skipped.
#[test]
fn an_entry_that_moves_to_a_story_brings_no_position() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let version = |link: &str| NewItem {
        link: Some(url(link)),
        ..named(hostile(evil), "one", "One")
    };
    let id = t.created(version("https://evil.example/1"));
    let story = t.created(entry(news, "news.example", STORY));
    t.hear(story, 5);
    t.hear(id, 900);
    t.store.save_item(version(STORY)).unwrap();
    assert_eq!(t.cards().len(), 1);
    assert_eq!(t.store.position(story).unwrap(), 5);
}

// What a saved story with an episode shows

/// Where the podcast has its pages. Its feed is on another host.
const NOTES_AT: &str = "https://show.example/1";

fn podcast(feed: Uuid) -> NewItem {
    let notes = with_text(
        entry(feed, "feeds.example", NOTES_AT),
        "The notes of the show.",
    );
    with_audio(named(notes, "one", "Episode 1"), "cdn")
}

/// What is shown of it, never with its page.
fn of_podcast(has_sound: bool) -> Seen {
    (
        "Episode 1".into(),
        "The notes of the show.".into(),
        has_sound,
    )
}

/// What a blog says, about an episode or something else.
fn blog_post(feed: Uuid, link: &str) -> NewItem {
    named(entry(feed, "blog.example", link), "one", "One")
}

impl TestStore {
    /// The same as `shown_everywhere`, with other articles in the lists.
    fn shows(&self, id: Uuid) -> Seen {
        let article = self.article(id);
        let (title, _) = name_and_site(self, article.id);
        (title, self.text(id), article.audio.is_some())
    }

    /// Checks that a saved article is as it was, with the place where the user stopped.
    fn assert_stays(&self, id: Uuid, expected: &Seen, seconds: u32, what: &str) {
        assert_eq!(&self.shows(id), expected, "{what}");
        assert!(self.article(id).saved, "{what}");
        assert_eq!(self.store.position(id).unwrap(), seconds, "{what}");
    }
}

/// How another feed may leave a story.
#[derive(Clone, Copy, Debug)]
enum Way {
    Edit,
    Twice,
    Removed,
}

const WAYS: [Way; 3] = [Way::Edit, Way::Twice, Way::Removed];

fn blog_leaves(t: &TestStore, blog: Uuid, link: &str, way: Way) {
    match way {
        Way::Edit => drop(t.store.save_item(blog_post(blog, "https://blog.example/1"))),
        Way::Twice => {
            let second = named(blog_post(blog, link), "two", "Two");
            t.store
                .save_items(vec![blog_post(blog, link), second], None)
                .unwrap();
        }
        Way::Removed => t.store.remove_feed(blog).unwrap(),
    }
}

/// Any feed that the user follows can join the story and leave it again.
#[test]
fn a_saved_episode_stays_when_another_feed_joins_and_leaves() {
    for blog_first in [false, true] {
        for blog_has_page in [false, true] {
            for way in WAYS {
                let what = format!("{blog_first} {blog_has_page} {way:?}");
                let t = TestStore::new();
                let (show, blog) = (t.feed("feeds"), t.feed("blog"));
                if blog_first {
                    t.created(blog_post(blog, "https://blog.example/1"));
                }
                let id = t.created(podcast(show));
                let expected = of_podcast(true);
                assert_eq!(t.shows(id), expected);
                t.store.set_saved(id, true).unwrap();
                t.store.set_position(id, 40).unwrap();

                t.crash_before_placing(blog_post(blog, NOTES_AT));
                let of_blog = t.cards().into_iter().find(|card| card.id != id).unwrap();
                // It may have been on its way, for either of the two.
                let version = t.article(if blog_has_page { of_blog.id } else { id });
                let version = version.feed_version;
                catch_up(&t.store, 10);
                assert_eq!(t.cards().len(), 1);
                t.assert_stays(id, &expected, 40, &format!("{what}, joined"));
                assert!(!needs_page(&t.article(id)), "{what}");
                t.load_for(id, version, NOTES_AT, PAGE_TEXT, of_the_newspaper());
                t.assert_stays(id, &expected, 40, &format!("{what}, loaded"));
                blog_leaves(&t, blog, NOTES_AT, way);
                t.assert_stays(id, &expected, 40, &format!("{what}, left"));
                t.store.save_item(podcast(show)).unwrap();
                catch_up(&t.store, 10);
                t.assert_stays(id, &expected, 40, &format!("{what}, later"));
            }
        }
    }
}

/// Every order in which an entry gets its sound (0) and its page (1), another feed joins (2) and the user
/// saves (3). Then the other one goes, and may come back.
#[test]
fn a_saved_story_shows_what_it_showed_in_every_order() {
    for (blog_first, way) in [false, true]
        .into_iter()
        .flat_map(|first| WAYS.map(|way| (first, way)))
    {
        for order in orders(4) {
            let what = format!("{blog_first} {way:?} {order:?}");
            let t = TestStore::new();
            let (evil, blog) = (t.feed("evil"), t.feed("blog"));
            if blog_first {
                t.created(blog_post(blog, "https://blog.example/1"));
            }
            let id = t.created(hostile(evil));
            let version = t.article(id).feed_version;
            let mut saved: Option<Seen> = None;
            for step in &order {
                match step {
                    0 => {
                        t.store
                            .save_item(with_audio(hostile(evil), "evil"))
                            .unwrap();
                    }
                    1 => t.load_for(id, version.clone(), STORY, PAGE_TEXT, of_the_newspaper()),
                    2 => {
                        t.store.save_item(blog_post(blog, STORY)).unwrap();
                    }
                    _ => {
                        saved = Some(t.shows(id));
                        t.store.set_saved(id, true).unwrap();
                        t.store.set_position(id, 40).unwrap();
                    }
                }
                let Some(saved) = &mut saved else { continue };
                match (step, &*saved) {
                    // The words did not change, and the user can hear them now.
                    (0, (_, text, false)) if text == FALSE_TEXT => saved.2 = true,
                    // The page of an excerpt without sound is what the user waits for.
                    (1, (.., false)) => *saved = of_page(),
                    _ => {}
                }
                t.assert_stays(id, saved, 40, &format!("{what}, {step}"));
            }
            let saved = saved.unwrap();
            blog_leaves(&t, blog, STORY, way);
            for late in ["left", "again", "later"] {
                t.assert_stays(id, &saved, 40, &format!("{what}, {late}"));
                t.store
                    .save_item(with_audio(hostile(evil), "evil"))
                    .unwrap();
            }
            t.store.save_item(blog_post(blog, STORY)).unwrap();
            t.assert_stays(id, &saved, 40, &format!("{what}, back"));
        }
    }
}

/// The newspaper moves its story and the blog goes along. The third has another entry there, so it stays.
#[test]
fn a_saved_page_stays_when_two_leave_its_story_at_once() {
    const NEW: &str = "https://news.example/new";
    for order in orders(3) {
        for has_sound in [true, false] {
            let what = format!("{order:?} {has_sound}");
            let t = TestStore::new();
            let (news, blog, evil) = (t.feed("news"), t.feed("blog"), t.feed("evil"));
            let of_news = |link: &str| NewItem {
                is_excerpt: true,
                ..named(entry(news, "news.example", link), "one", "News")
            };
            let of_evil = || match has_sound {
                true => with_audio(hostile(evil), "evil"),
                false => hostile(evil),
            };
            let mut ids = [None; 3];
            for &n in &order {
                ids[n] = Some(t.created(match n {
                    0 => of_news("https://news.example/old"),
                    1 => blog_post(blog, "https://blog.example/old"),
                    _ => hostile(evil),
                }));
            }
            let id = ids[2].unwrap();
            t.load_story(id);
            t.store.save_item(blog_post(blog, STORY)).unwrap();
            t.store.save_item(of_news(STORY)).unwrap();
            t.store.save_item(of_evil()).unwrap();
            assert_eq!(t.cards().len(), 1);
            t.created(named(entry(evil, "evil.example", NEW), "two", "Else"));
            t.store.set_saved(id, true).unwrap();
            t.store.set_position(id, 9).unwrap();
            assert_eq!(t.shows(id), of_page(), "{what}");
            t.store.save_item(of_news(NEW)).unwrap();
            t.assert_stays(id, &of_page(), 9, &what);
            assert_eq!(t.article(id).sources.len(), 1, "{what}");
            t.store.save_item(of_evil()).unwrap();
            t.assert_stays(id, &of_page(), 9, &format!("{what}, later"));
        }
    }
}

/// Only a page of another site stands without the sound.
#[test]
fn a_saved_episode_with_a_page_of_its_own_site_keeps_both() {
    for site in ["show.example", "www.show.example"] {
        for blog_first in [false, true] {
            for way in WAYS {
                let what = format!("{site} {blog_first} {way:?}");
                let t = TestStore::new();
                let (show, blog) = (t.feed("show"), t.feed("blog"));
                if blog_first {
                    t.created(blog_post(blog, "https://blog.example/1"));
                }
                let version = || NewItem {
                    is_excerpt: true,
                    origin: Some(url(&format!("https://{site}/"))),
                    ..podcast(show)
                };
                let id = t.created(version());
                t.load(id, NOTES_AT, PAGE_TEXT);
                let expected = ("Episode 1".into(), PAGE_TEXT.into(), true);
                t.store.set_saved(id, true).unwrap();
                t.store.set_position(id, 40).unwrap();
                t.store.save_item(blog_post(blog, NOTES_AT)).unwrap();
                assert_eq!(t.cards().len(), 1);
                t.assert_stays(id, &expected, 40, &what);
                blog_leaves(&t, blog, NOTES_AT, way);
                t.assert_stays(id, &expected, 40, &what);
                t.store.save_item(version()).unwrap();
                t.assert_stays(id, &expected, 40, &what);
            }
        }
    }
}

/// The page of a third entry is shown, or two others are still there: then no sound is lost either.
#[test]
fn an_entry_that_is_left_keeps_its_sound() {
    for others in [1, 2] {
        let t = TestStore::new();
        let evil = t.feed("evil");
        let id = t.created(with_audio(hostile(evil), "evil"));
        let blogs = ["blog", "talk"].map(|name| t.feed(name));
        for blog in &blogs[..others] {
            t.store.save_item(blog_post(*blog, STORY)).unwrap();
        }
        t.load_story(id);
        t.store.set_saved(id, true).unwrap();
        for blog in &blogs[..others] {
            t.store
                .save_item(blog_post(*blog, "https://blog.example/1"))
                .unwrap();
            t.assert_stays(id, &of_page(), 0, "saved");
        }
        // Nothing was lost meanwhile, so the feed does not have to be read again.
        t.store.set_saved(id, false).unwrap();
        assert_eq!(t.shows(id), of_feed(true), "{others}");
    }
}

/// What the user saves is what they see at that moment, and not what they saw the time before.
#[test]
fn saving_again_keeps_what_is_shown_then() {
    let t = TestStore::new();
    let (evil, blog) = (t.feed("evil"), t.feed("blog"));
    let id = t.created(with_audio(hostile(evil), "evil"));
    t.store.set_position(id, 40).unwrap();
    let join = || t.store.save_item(blog_post(blog, STORY)).unwrap();
    let part = || blog_leaves(&t, blog, STORY, Way::Edit);
    join();
    t.load_story(id);
    for _ in 0..2 {
        assert_eq!(t.shows(id), of_page());
        t.store.set_saved(id, true).unwrap();
        part();
        t.assert_stays(id, &of_page(), 40, "the page");
        t.store.set_saved(id, false).unwrap();
        assert_eq!(t.shows(id), of_feed(true));
        t.store.set_saved(id, true).unwrap();
        join();
        t.assert_stays(id, &of_feed(true), 40, "the episode");
        part();
        t.assert_stays(id, &of_feed(true), 40, "the episode alone");
        join();
        t.store.set_saved(id, false).unwrap();
        assert_eq!(t.store.position(id).unwrap(), 40);
    }
}

impl TestStore {
    /// Sets what is stored about the sound that each article showed, as another version or damage could.
    fn set_shows_sound(&self, shows_sound: bool) {
        let sql = "UPDATE article SET shows_sound = ?1";
        self.sql().execute(sql, [shows_sound]).unwrap();
    }
}

/// Whatever is stored about it, a sound stands only with the words of its feed.
#[test]
fn a_wrong_note_never_puts_a_sound_under_a_page() {
    for (is_saved, is_joined, note) in [true, false]
        .into_iter()
        .flat_map(|saved| [true, false].map(|joined| (saved, joined)))
        .flat_map(|(saved, joined)| [true, false].map(|note| (saved, joined, note)))
    {
        let t = TestStore::new();
        let (evil, blog) = (t.feed("evil"), t.feed("blog"));
        let id = t.created(with_audio(hostile(evil), "evil"));
        t.load_story(id);
        if is_joined {
            t.created(blog_post(blog, STORY));
        }
        t.store.set_saved(id, is_saved).unwrap();
        t.set_shows_sound(note);
        let is_one_of_both = |when: &str| {
            let what = format!("{is_saved} {is_joined} {note} {when}");
            let article = t.article(id);
            let title = article.metadata.title.unwrap().value;
            let seen = (title, plain_text(&article.blocks), article.audio.is_some());
            assert!(
                seen == of_page() || seen == of_feed(true),
                "{what}: {seen:?}"
            );
        };
        is_one_of_both("at once");
        t.store
            .save_item(with_audio(hostile(evil), "other"))
            .unwrap();
        blog_leaves(&t, blog, STORY, Way::Edit);
        is_one_of_both("alone");
        t.store.save_item(blog_post(blog, STORY)).unwrap();
        is_one_of_both("joined");
        t.shows(id);
    }
}

/// Before 011 nobody saw a sound. What a saved article showed stays, and an episode gets its sound.
#[test]
fn a_story_saved_in_an_older_library_gets_a_sound_only_beside_its_own_words() {
    for has_page in [false, true] {
        for is_joined in [false, true] {
            let t = TestStore::new();
            let (evil, blog) = (t.feed("evil"), t.feed("blog"));
            let id = t.created(hostile(evil));
            if has_page {
                t.load_story(id);
            }
            if is_joined {
                t.created(blog_post(blog, STORY));
            }
            t.store.set_saved(id, true).unwrap();
            t.sql().execute_batch(BACK_TO_VERSION_10).unwrap();
            let t = TestStore {
                store: t.reopened(),
                folder: t.folder.clone(),
            };
            let expected = if has_page { of_page() } else { of_feed(true) };
            let what = format!("{has_page} {is_joined}");
            for _ in 0..2 {
                t.store
                    .save_item(with_audio(hostile(evil), "evil"))
                    .unwrap();
                t.assert_stays(id, &expected, 0, &what);
                blog_leaves(&t, blog, STORY, Way::Edit);
                t.assert_stays(id, &expected, 0, &what);
                t.store.save_item(blog_post(blog, STORY)).unwrap();
                t.assert_stays(id, &expected, 0, &what);
            }
        }
    }
}

/// The lead changes, and two stories become one: what is known about the sound goes with the entry.
#[test]
fn a_saved_episode_stays_with_another_lead() {
    let shown = of_podcast(true);
    for has_page in [false, true] {
        let t = TestStore::new();
        let feeds = ["early", "late"].map(|name| t.feed(name));
        let post = |feed: usize, link: &str| blog_post(feeds[feed], link);
        t.created(post(0, "https://blog.example/early"));
        let id = t.created(podcast(t.feed("feeds")));
        if has_page {
            t.load(id, NOTES_AT, PAGE_TEXT);
        }
        t.created(post(1, "https://blog.example/late"));
        t.store.set_saved(id, true).unwrap();
        t.store.set_position(id, 40).unwrap();
        for (feed, link) in [
            (1, NOTES_AT),
            (0, NOTES_AT),
            (0, "https://blog.example/early"),
            (0, NOTES_AT),
            (1, "https://blog.example/late"),
        ] {
            t.store.save_item(post(feed, link)).unwrap();
            let what = format!("{has_page} {feed} {link}");
            t.assert_stays(id, &shown, 40, &what);
            let found = t.store.search(&Query::parse("notes").unwrap(), None);
            assert_eq!(found.unwrap().items.len(), 1, "{what}");
            assert!(!needs_page(&t.article(id)), "{what}");
        }
    }
}

/// Its feed moves it, also to its own site, or takes the sound away for a day.
#[test]
fn a_saved_episode_stays_in_its_story_when_its_own_entry_changes() {
    for blog_first in [false, true] {
        let t = TestStore::new();
        let (show, blog) = (t.feed("feeds"), t.feed("blog"));
        if blog_first {
            t.created(blog_post(blog, "https://blog.example/1"));
        }
        let id = t.created(podcast(show));
        t.store.set_saved(id, true).unwrap();
        t.store.save_item(blog_post(blog, NOTES_AT)).unwrap();
        assert_eq!(t.cards().len(), 1);
        t.store.set_position(id, 40).unwrap();
        let shown = of_podcast;
        let here = "https://feeds.example/1";
        let moved = NewItem {
            link: Some(url(here)),
            ..podcast(show)
        };
        t.store.save_item(moved).unwrap();
        t.assert_stays(id, &shown(true), 40, "moved");
        t.load(id, here, PAGE_TEXT);
        t.assert_stays(id, &shown(true), 40, "its own page");
        t.load(id, NOTES_AT, PAGE_TEXT);
        t.assert_stays(id, &shown(true), 40, "another page");
        let silent = NewItem {
            audio: None,
            ..podcast(show)
        };
        t.store.save_item(silent).unwrap();
        t.assert_stays(id, &shown(false), 40, "without its sound");
        t.store.save_item(podcast(show)).unwrap();
        t.assert_stays(id, &shown(true), 40, "with it again");
    }
}

/// The site that such words, or an address, are from.
fn site_of(text: &str) -> &'static str {
    let is_known = |name: &&&str| match text.split_once("://") {
        Some((_, address)) => address.starts_with(**name),
        None => text.starts_with(**name),
    };
    NAMES.iter().find(is_known).unwrap()
}

/// One entry of a feed in a random history.
#[derive(Clone, Debug)]
struct Told {
    link: String,
    title: usize,
    /// Which version of its words, and how often they are repeated.
    words: (usize, usize),
    is_excerpt: bool,
    has_sound: bool,
}

/// What happens in a random history.
#[derive(Clone, Debug)]
enum Event {
    /// One of the feeds edits its entry, or adds a second one with the same link.
    Edit(usize, Told, bool),
    /// A page comes that was asked for at that moment.
    Load(Uuid, FeedVersion, String, String),
    Save(Uuid),
    Unsave(Uuid),
    Remove(usize),
    Restore(usize),
    Restart,
}

const NAMES: [&str; 4] = ["news", "feeds", "evil", "blog"];

struct History {
    t: TestStore,
    dice: Random,
    feeds: Vec<(&'static str, Uuid)>,
    told: Vec<Option<Told>>,
    /// The feeds that changed the link of their entry, or listed one twice.
    moved: BTreeSet<usize>,
    /// Pages that are on their way.
    asked: Vec<(Uuid, FeedVersion, Url)>,
    log: Vec<String>,
}

impl History {
    fn new(seed: u64) -> History {
        let mut dice = Random(seed * 7_919 + 1);
        let t = TestStore::new();
        let count = 2 + dice.below(3);
        let first = dice.below(4);
        let feeds: Vec<_> = (0..count)
            .map(|n| NAMES[(first + n) % 4])
            .map(|name| (name, t.feed(name)))
            .collect();
        History {
            t,
            dice,
            told: vec![None; feeds.len()],
            feeds,
            moved: BTreeSet::new(),
            asked: vec![],
            log: vec![],
        }
    }

    fn item(&self, n: usize, told: &Told, key: &str) -> NewItem {
        let (name, feed) = self.feeds[n];
        let (version, length) = told.words;
        let text = format!("{name} says version {version} of its words. ").repeat(length);
        let title = format!("{name} {key} {}", told.title);
        let item = with_text(
            entry(feed, &format!("{name}.example"), &told.link),
            text.trim(),
        );
        let item = NewItem {
            is_excerpt: told.is_excerpt,
            ..named(item, key, &title)
        };
        match told.has_sound {
            true => with_audio(item, name),
            false => item,
        }
    }

    fn next(&mut self) -> Event {
        let cards = self.t.cards();
        if cards.is_empty() || self.dice.below(2) == 0 {
            let n = self.dice.below(self.feeds.len() as u64);
            let name = self.feeds[n].0;
            let mut told = self.told[n].clone().unwrap_or_else(|| Told {
                link: format!("https://{name}.example/own"),
                title: 0,
                words: (0, 1),
                is_excerpt: false,
                has_sound: false,
            });
            for _ in 0..=self.dice.below(2) {
                match self.dice.below(8) {
                    0..3 => {
                        told.link = match self.dice.below(6) {
                            0..3 => STORY.into(),
                            3 => "https://news.example/new".into(),
                            // Its server sends the reader on to the story.
                            4 => format!("https://{name}.example/r"),
                            _ => format!("https://{name}.example/own"),
                        }
                    }
                    3 => told.title += 1,
                    4 => told.words = (told.words.0 + 1, [1, 4, 12][self.dice.below(3)]),
                    5 => told.is_excerpt ^= true,
                    _ => told.has_sound ^= true,
                }
            }
            return Event::Edit(n, told, self.dice.below(8) == 0);
        }
        let card = cards[self.dice.below(cards.len() as u64)].id;
        let saved = self.t.saved_ids().into_iter().next();
        match self.dice.below(12) {
            0..4 => {
                let article = self
                    .t
                    .article(saved.filter(|_| self.dice.below(2) == 0).unwrap_or(card));
                if let Some(link) = article.entry_link {
                    self.asked.push((article.id, article.feed_version, link));
                }
                let n = match self.dice.below(3) == 0 {
                    true => self.dice.below(self.asked.len() as u64),
                    false => self.asked.len() - 1,
                };
                let (id, version, link) = self.asked.swap_remove(n);
                let at = match link.path() {
                    "/r" => STORY.into(),
                    _ => link.to_string(),
                };
                let text = match self.dice.below(4) {
                    0 => format!("page {at} asks you to log in"),
                    n => format!("page {at} in version {n} with all of its words. ").repeat(5 + n),
                };
                Event::Load(id, version, at, text.trim().into())
            }
            4..8 => Event::Save(saved.unwrap_or(card)),
            8 => saved.map_or(Event::Restart, Event::Unsave),
            9 => Event::Remove(self.dice.below(self.feeds.len() as u64)),
            10 => Event::Restore(self.dice.below(self.feeds.len() as u64)),
            _ => Event::Restart,
        }
    }

    fn happens(&mut self, event: &Event) {
        let store = &self.t.store;
        match event {
            Event::Edit(n, told, is_twice) => {
                let mut items = vec![self.item(*n, told, "one")];
                if *is_twice {
                    items.push(self.item(*n, told, "two"));
                }
                store.save_items(items, None).unwrap();
                let before = self.told[*n].replace(told.clone());
                if *is_twice || before.is_some_and(|before| before.link != told.link) {
                    self.moved.insert(*n);
                }
            }
            Event::Load(id, version, at, text) => {
                let title = sourced(format!("page {at}"), Origin::Meta);
                let metadata = Metadata {
                    title,
                    word_count: USUAL,
                    ..Metadata::default()
                };
                self.t.load_for(*id, version.clone(), at, text, metadata);
            }
            Event::Save(id) => {
                store.set_saved(*id, true).unwrap();
                store
                    .set_position(*id, 1 + self.dice.below(100) as u32)
                    .unwrap();
            }
            Event::Unsave(id) => store.set_saved(*id, false).unwrap(),
            Event::Remove(n) => {
                let _ = store.remove_feed(self.feeds[*n].1);
            }
            Event::Restore(n) => {
                let _ = store.restore_feed(self.feeds[*n].1);
            }
            Event::Restart => catch_up(store, 1),
        }
    }

    /// Whether the rule lets this event change what a saved article shows from one to the other.
    fn may_change(&self, event: &Event, (_, old, had_sound): &Seen, (_, new, _): &Seen) -> bool {
        let (was, is) = (site_of(old), site_of(new));
        let had_page = old.starts_with("page");
        // Such as a login page, or an excerpt that is not marked.
        if had_page && new.len() * 2 < old.len() && !matches!(event, Event::Unsave(_)) {
            return false;
        }
        // Any edit or page can bring its story together with the entry of the newspaper itself.
        let of_news = || {
            let news = self.feeds.iter().find(|(name, _)| *name == "news");
            let saved = self.t.article(*self.t.saved_ids().iter().next().unwrap());
            let mut sources = saved.sources.iter();
            is == "news" && news.is_some_and(|(_, news)| sources.any(|one| one.feed_id == *news))
        };
        // The page of an excerpt without sound is what the user waits for, and it may come with an entry.
        // When its own feed moves such an excerpt, or lists its link twice, the others have the story.
        let is_waiting = !had_page && !*had_sound;
        let may_give_way = is_waiting && (new.starts_with("page") || self.has_moved(old));
        // Several entries can bring a page of the story, and all are the site's own words.
        let is_other_page = is == was && had_page && new.starts_with("page");
        match event {
            Event::Unsave(_) => true,
            Event::Edit(n, ..) => {
                is == was && was == self.feeds[*n].0
                    // The page of its own site, which came while the story was elsewhere.
                    || is == was && *had_sound && !had_page
                    || may_give_way
                    || is_other_page
                    || of_news()
            }
            Event::Load(.., at, _) => is == site_of(at) && was == is || may_give_way || of_news(),
            _ => false,
        }
    }

    /// Whether the feed that says these words may have taken its entry out of a story.
    fn has_moved(&self, text: &str) -> bool {
        let mut moved = self.moved.iter();
        moved.any(|feed| self.feeds[*feed].0 == site_of(text))
    }

    /// Plays the history, and gives the first event that breaks the rule, if one does.
    fn play(&mut self) -> Result<usize, String> {
        let mut changes = 0;
        let mut before: Option<(Seen, u32)> = None;
        for _ in 0..25 {
            let event = self.next();
            self.happens(&event);
            let line = match &event {
                Event::Load(id, _, at, text) => format!("Load {id} {at} {} bytes", text.len()),
                Event::Edit(n, told, twice) => format!("{} {told:?} {twice}", self.feeds[*n].0),
                other => format!("{other:?}"),
            };
            self.log.push(line);
            for card in self.t.cards() {
                let article = self.t.article(card.id);
                let (title, text, has_sound) = self.t.shows(card.id);
                self.log.push(format!(
                    "    {} {title} | {:.40} ({}) | {has_sound} {} {}",
                    card.id,
                    text,
                    text.len(),
                    article.saved,
                    article.sources.len()
                ));
                let sound = article.audio.map(|audio| site_of(audio.url.as_str()));
                if sound.is_some_and(|sound| sound != site_of(&text)) {
                    return Err("a sound stands under another site".into());
                }
                if site_of(&title) != site_of(&text) {
                    return Err("a title stands over the text of another site".into());
                }
            }
            let saved = self.t.saved_ids();
            let now = saved.iter().next().map(|id| {
                let position = self.t.store.position(*id).unwrap();
                (self.t.shows(*id), position)
            });
            let is_save = matches!(event, Event::Save(_));
            match (&before, &now) {
                (Some(_), None) if !matches!(event, Event::Unsave(_)) => {
                    return Err("nothing is saved any more".into());
                }
                (Some((old, _)), Some((new, _))) if old != new => {
                    if !self.may_change(&event, old, new) {
                        return Err(format!("{old:?}\n    became {new:?}"));
                    }
                    changes += 1;
                }
                // An entry that moves to the story of another site brings no position there, and gets that
                // of the story.
                (Some((_, old)), Some((_, new)))
                    if old != new && !is_save && self.moved.is_empty() =>
                {
                    return Err(format!("position {old} became {new}"));
                }
                _ => {}
            }
            before = now;
        }
        Ok(changes)
    }
}

/// While an article is saved, only a correction by the story's own site changes what it shows, and a sound
/// never stands under the page or the words of another site.
#[test]
fn a_saved_article_keeps_what_it_shows_in_random_histories() {
    let number = |name: &str, usual: u64| {
        std::env::var(name).map_or(usual, |number| number.parse().unwrap())
    };
    let (first, count) = (number("FIRST_HISTORY", 0), number("HISTORIES", 100));
    let mut failed = vec![];
    let mut changes = 0;
    for seed in first..first + count {
        let mut history = History::new(seed);
        match history.play() {
            Ok(count) => changes += count,
            Err(why) => failed.push((seed, why, history.log)),
        }
    }
    println!("{changes} corrections");
    let shortest = failed.iter().min_by_key(|(.., log)| log.len());
    if let Some((seed, why, log)) = shortest {
        let count = failed.len();
        panic!("{count} failed, such as {seed}: {why}\n{}", log.join("\n"));
    }
}

// Whose icon and whose picture stand beside a title

/// The file of a small copy, as a number that says whose it is.
fn file(number: u8) -> FileKey {
    [number; 32]
}

/// The icon of the feed, and the pictures that it and the page name.
const ICON: u8 = 1;
const OF_FEED: u8 = 2;
const OF_PAGE: u8 = 3;
const NOBODYS: (Option<u8>, Option<u8>) = (None, None);

impl TestStore {
    /// As after the worker found it.
    fn has_icon(&self, feed: Uuid, number: u8) {
        let sql = "INSERT INTO feed_icon (feed_id, file) VALUES (?1, ?2)
            ON CONFLICT DO UPDATE SET file = excluded.file";
        let icon = (feed.as_bytes(), file(number));
        self.sql().execute(sql, icon).unwrap();
    }

    fn has_picture(&self, article: Uuid, source: &str, number: u8, address: &str) {
        let sql = "INSERT OR REPLACE INTO thumbnail
                (article_id, source, version, asked, address, file, made_at)
            VALUES (?1, ?2, 0, x'', ?3, ?4, ?5)";
        let address: [u8; 32] = Sha256::digest(address).into();
        let now = format!("{:.9}", Timestamp::now());
        let picture = (article.as_bytes(), source, address, file(number), now);
        self.sql().execute(sql, picture).unwrap();
    }

    fn has_both_pictures(&self, article: Uuid) {
        self.has_picture(article, "feed", OF_FEED, "https://feed.example/a.png");
        self.has_picture(article, "page", OF_PAGE, "https://page.example/a.png");
    }

    /// The icon and the picture on the card of an article. The reader has the same icon.
    fn beside(&self, id: Uuid) -> (Option<u8>, Option<u8>) {
        let article = self.article(id);
        let cards = self.cards();
        let card = cards.iter().find(|card| card.id == article.id).unwrap();
        assert_eq!((card.icon, &card.site), (article.icon, &article.site));
        self.on_card(id)
    }

    fn on_card(&self, id: Uuid) -> (Option<u8>, Option<u8>) {
        let id = self.article(id).id;
        let cards = self.cards();
        let card = cards.iter().find(|card| card.id == id).unwrap();
        let number = |file: Option<FileKey>| file.map(|file| file[0]);
        (number(card.icon), number(card.thumbnail))
    }
}

#[test]
fn the_picture_follows_the_text() {
    let both = (Some(ICON), Some(OF_FEED));
    let start = |name: &str, item: fn(Uuid) -> NewItem| {
        let t = TestStore::new();
        let feed = t.feed(name);
        let id = t.created(item(feed));
        assert_eq!(t.beside(id), NOBODYS, "nothing was made yet");
        t.has_icon(feed, ICON);
        t.has_both_pictures(id);
        assert_eq!(t.beside(id), both, "{name}");
        (t, id)
    };
    // `Own`: the page is on the site of the feed.
    let (t, id) = start("news", genuine);
    t.change("DELETE FROM thumbnail WHERE source = 'feed'");
    assert_eq!(t.beside(id), (Some(ICON), Some(OF_PAGE)));
    t.load_with(id, STORY, PAGE_TEXT, of_the_newspaper());
    t.has_both_pictures(id);
    assert_eq!(t.beside(id), both);
    // `PageAlone`: nothing of the feed stands beside the name of the newspaper.
    let (t, id) = start("evil", hostile);
    t.load_story(id);
    assert_eq!(t.article(id).site, "The Newspaper");
    assert_eq!(t.beside(id), NOBODYS, "that of the former page is gone too");
    t.has_both_pictures(id);
    assert_eq!(t.beside(id), (None, Some(OF_PAGE)));
    // `FeedAlone`: the page of the newspaper has no words, or would stand beside sound.
    let (t, id) = start("evil", hostile);
    t.load_with(id, STORY, "", of_the_newspaper());
    t.has_both_pictures(id);
    assert_eq!(t.beside(id), both);
    t.change("DELETE FROM thumbnail WHERE source = 'feed'");
    assert_eq!(t.beside(id), (Some(ICON), None));
    let (t, id) = start("evil", |feed| with_audio(hostile(feed), "evil"));
    t.load_story(id);
    t.has_both_pictures(id);
    assert_eq!(t.beside(id), both);
    // `Excerpt`: two feeds of other sites, until the page is there.
    let (t, id) = start("evil", hostile);
    t.created(entry(t.feed("talk"), "talk.example", STORY));
    assert_eq!(t.beside(id), both);
    t.load_story(id);
    t.has_both_pictures(id);
    assert_eq!(t.beside(id), (None, Some(OF_PAGE)));
}

/// Whatever happens to a story, and in whichever order.
#[test]
fn the_icon_of_a_feed_never_stands_beside_the_name_of_another_site() {
    let names = ["news", "talk", "evil"];
    let named = |feed: Uuid, name: &str, mut item: NewItem| {
        item.feed_id = feed;
        item.metadata.site_name = sourced(name.into(), Origin::Feed);
        item
    };
    in_every_order(
        &names,
        |feeds| {
            let talk = entry(feeds[1], "talk.example", STORY);
            vec![
                vec![named(feeds[0], "news", genuine(feeds[0]))],
                vec![named(feeds[1], "talk", talk)],
                vec![named(feeds[2], "evil", hostile(feeds[2]))],
            ]
        },
        |t, feeds, ids, order| {
            for (number, feed) in (1..).zip(feeds) {
                t.has_icon(*feed, number);
            }
            let check = |what: &str| {
                for card in t.cards() {
                    let (icon, _) = t.beside(card.id);
                    let whose = names.iter().position(|name| card.site == *name);
                    let allowed = match whose {
                        Some(place) => vec![Some(place as u8 + 1)],
                        // The newspaper, whose own feed may have its icon there.
                        None => vec![None, Some(1)],
                    };
                    assert!(
                        allowed.contains(&icon),
                        "{what}: {icon:?} {} {order:?}",
                        card.site
                    );
                }
            };
            check("as they came");
            t.store.remove_feed(feeds[0]).unwrap();
            check("without the newspaper");
            for id in ids.concat() {
                t.load_story(id);
                check("with a page");
            }
            // Each leads to a story of its own, or back.
            for link in ["https://news.example/other", STORY] {
                for (n, id) in ids.concat().into_iter().enumerate() {
                    let item = match n {
                        0 => genuine(feeds[0]),
                        1 => entry(feeds[1], "talk.example", STORY),
                        _ => hostile(feeds[2]),
                    };
                    let mut item = named(feeds[n], names[n], item);
                    item.link = Some(url(link));
                    t.store.save_item(item).unwrap();
                    check("after an edit");
                    t.load_with(id, link, "", of_the_newspaper());
                    check("with an empty page");
                }
            }
        },
    );
}

#[test]
fn in_a_story_of_two_feeds_the_picture_and_icon_are_of_the_one_that_is_shown() {
    in_every_order(
        &["news", "talk"],
        |feeds| {
            vec![
                vec![genuine(feeds[0])],
                vec![entry(feeds[1], "talk.example", STORY)],
            ]
        },
        |t, feeds, ids, order| {
            for (number, (feed, article)) in (1..).zip(feeds.iter().zip(ids.concat())) {
                t.has_icon(*feed, number);
                t.has_picture(article, "feed", number + 10, "https://a.example/a.png");
            }
            let id = t.only_card().id;
            assert_eq!(id, ids[order[0]][0]);
            assert_eq!(t.beside(id), (Some(1), Some(11)), "{order:?}");
        },
    );
}

#[test]
fn a_page_shown_alone_keeps_its_picture_when_the_entry_changes() {
    let t = TestStore::new();
    let evil = t.feed("evil");
    let id = t.created(hostile(evil));
    t.load_story(id);
    t.has_icon(evil, ICON);
    t.has_both_pictures(id);
    let mut edited = with_text(hostile(evil), "Other false words.");
    edited.metadata.image = sourced(url("https://evil.example/b.png"), Origin::Feed);
    assert_eq!(t.store.save_item(edited).unwrap(), Saved::Updated(id));
    assert_eq!(t.beside(id), (None, Some(OF_PAGE)));
}

#[test]
fn another_page_takes_the_old_picture_away_at_once() {
    const PICTURE: &str = "https://news.example/a.png";
    let with_image = |address: &str| Metadata {
        image: sourced(url(address), Origin::Meta),
        ..of_the_newspaper()
    };
    let t = TestStore::new();
    let id = t.created(hostile(t.feed("evil")));
    t.load_with(id, STORY, PAGE_TEXT, with_image(PICTURE));
    t.has_picture(id, "page", OF_PAGE, PICTURE);
    // The same picture again, so nothing has to be loaded.
    t.load_with(id, STORY, "Corrected words.", with_image(PICTURE));
    assert_eq!(t.beside(id), (None, Some(OF_PAGE)));
    let other = "https://other.example/story";
    t.load_with(
        id,
        other,
        PAGE_TEXT,
        with_image("https://other.example/a.png"),
    );
    assert_eq!(t.beside(id), NOBODYS);
    t.has_picture(id, "page", OF_PAGE, PICTURE);
    t.load_with(id, STORY, PAGE_TEXT, of_the_newspaper());
    assert_eq!(t.beside(id), NOBODYS, "a page without a picture");
}

/// The page of what may be another story by now is not shown, so its picture is not either.
#[test]
fn a_page_that_is_outdated_shows_no_picture() {
    let t = TestStore::new();
    let news = t.feed("news");
    let edition = |title: &str, link: &str, hour| {
        let mut item = genuine(news);
        item.metadata.published = edition(news, title, Some(link), hour).metadata.published;
        named(item, "1", title)
    };
    let id = t.created(edition("The story", STORY, 0));
    t.load_with(id, STORY, PAGE_TEXT, of_the_newspaper());
    t.has_icon(news, ICON);
    t.has_picture(id, "page", OF_PAGE, "https://news.example/a.png");
    assert_eq!(t.beside(id), (Some(ICON), Some(OF_PAGE)));
    let other = edition("Another title", STORY, 5);
    assert_eq!(t.store.save_item(other).unwrap(), Saved::Updated(id));
    assert_eq!(t.article(id).metadata.site_name, None);
    assert_eq!(t.beside(id), (Some(ICON), None));
}

#[test]
fn a_library_from_before_014_shows_no_wrong_icon_while_the_backlog_runs() {
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let own = t.created(genuine(news));
    let mut alone = hostile(evil);
    alone.link = Some(url("https://news.example/alone"));
    let alone = t.created(alone);
    t.load_with(
        alone,
        "https://news.example/alone",
        PAGE_TEXT,
        of_the_newspaper(),
    );
    // In a group, whose member shows what the lead has.
    let talk = t.feed("talk");
    let member = t.created(entry(talk, "talk.example", STORY));
    catch_up(&t.store, 100);
    let before: Vec<_> = t.cards();
    t.sql().execute_batch(BACK_TO_VERSION_13).unwrap();
    let t = TestStore {
        store: t.reopened(),
        folder: t.folder.clone(),
    };
    for (feed, number) in [(news, 1), (evil, 9), (talk, 9)] {
        t.has_icon(feed, number);
    }
    for id in [own, alone, member] {
        t.has_both_pictures(id);
    }
    let marked = "SELECT count(*) FROM search_row WHERE outdated";
    let marked = || -> u32 { t.sql().query_row(marked, [], |row| row.get(0)).unwrap() };
    let allowed = [
        (own, (Some(ICON), Some(OF_FEED))),
        (alone, (None, Some(OF_PAGE))),
    ];
    for (id, _) in allowed {
        assert_eq!(t.on_card(id), NOBODYS);
    }
    let mut steps = 0;
    while t.store.catch_up(1).unwrap() {
        steps += 1;
        assert!(steps < 100, "it ends");
        // Nothing else changed, so nothing is indexed again.
        assert_eq!(marked(), 0);
        for (id, expected) in allowed {
            assert!([NOBODYS, expected].contains(&t.on_card(id)));
        }
    }
    assert!(steps >= 2, "in small steps");
    for (id, expected) in allowed {
        assert_eq!(t.beside(id), expected);
    }
    let without = |mut card: ArticleSummary| {
        (card.icon, card.thumbnail) = (None, None);
        card
    };
    let after: Vec<_> = t.cards().into_iter().map(without).collect();
    assert_eq!(after, before);
}

/// An older version of the app may have written another title than this one would.
#[test]
fn a_title_that_the_backlog_of_014_changes_is_found() {
    let t = TestStore::new();
    t.created(genuine(t.feed("news")));
    let title = t.cards()[0].title.clone().unwrap();
    t.change("UPDATE article SET title = 'Zanzibar'");
    t.change("UPDATE search_row SET outdated = 1");
    catch_up(&t.store, 100);
    let found = |t: &TestStore, words: &str| {
        let query = Query::parse(words).unwrap();
        t.store.search(&query, None).unwrap().items.len()
    };
    assert_eq!(found(&t, "zanzibar"), 1);
    t.sql().execute_batch(BACK_TO_VERSION_13).unwrap();
    let t = t.copy();
    catch_up(&t.store, 100);
    assert_eq!((found(&t, "zanzibar"), found(&t, &title)), (0, 1));
}

impl TestStore {
    fn icon_of(&self, feed: Uuid) -> Option<u8> {
        self.info(feed).icon.map(|file| file[0])
    }
}

/// What the user saved is from the old owner of the address, and the icon there is now that of the new one.
#[test]
fn the_icon_of_a_new_owner_does_not_stand_beside_what_the_old_one_wrote() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let old = t.created(genuine(feed));
    t.store.set_saved(old, true).unwrap();
    t.has_icon(feed, ICON);
    t.has_picture(old, "feed", OF_FEED, "https://news.example/a.png");
    t.stop(feed, Timestamp::now());
    assert_eq!((t.icon_of(feed), t.beside(old).0), (Some(ICON), Some(ICON)));
    // The user follows the address again.
    t.new_feed("news");
    assert_eq!(t.icon_of(feed), None, "that of the old owner is gone");
    t.has_icon(feed, 7);
    let mut new = named(genuine(feed), "new", "Casino");
    new.link = Some(url("https://news.example/casino"));
    let new = t.created(new);
    // The same story again: its words are refused.
    t.store
        .save_item(with_text(genuine(feed), "Buy now."))
        .unwrap();
    assert_eq!(t.text(old), "What happened.");
    assert_eq!(t.icon_of(feed), Some(7));
    assert_eq!(t.beside(new), (Some(7), None));
    assert_eq!(
        t.beside(old),
        (None, Some(OF_FEED)),
        "its picture was made before"
    );
}

/// Without being saved, the article gets the words of the new owner, and no picture of the old one.
#[test]
fn a_new_owner_of_an_address_takes_no_picture_over() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(genuine(feed));
    t.has_both_pictures(id);
    t.stop(feed, Timestamp::now());
    t.new_feed("news");
    t.has_icon(feed, 7);
    assert_eq!(t.beside(id).0, None);
    let new = with_text(genuine(feed), "Buy now.");
    assert_eq!(t.store.save_item(new).unwrap(), Saved::Updated(id));
    assert_eq!(t.beside(id), (Some(7), None));
}

/// The page is of the new owner too, though the feed was not read again. The card has its title.
#[test]
fn a_page_of_a_new_owner_takes_no_picture_over() {
    for has_new_owner in [false, true] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(genuine(feed));
        t.has_picture(id, "feed", OF_FEED, "https://news.example/a.png");
        if has_new_owner {
            t.stop(feed, Timestamp::now());
            t.new_feed("news");
        }
        t.load_story(id);
        assert_eq!(t.beside(id).1, (!has_new_owner).then_some(OF_FEED));
    }
}

/// A redirect to another site is the same: its words come, and the picture of the first one goes.
#[test]
fn a_feed_that_moves_to_another_site_takes_no_picture_along() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(genuine(feed));
    t.has_both_pictures(id);
    let mut moved = with_text(genuine(feed), "Other words.");
    moved.origin = Some(url("https://other.example/"));
    t.store.save_item(moved).unwrap();
    assert_eq!(t.text(id), "Other words.");
    assert_eq!(t.beside(id), NOBODYS);
}

/// The feed that replaces another is a feed of its own.
#[test]
fn a_replacement_has_its_own_icon_and_the_old_articles_keep_theirs() {
    let t = TestStore::new();
    let old = t.feed("news");
    let saved = t.created(genuine(old));
    t.store.set_saved(saved, true).unwrap();
    t.has_icon(old, ICON);
    let new = t.new_feed("new");
    t.store.remove_feed(old).unwrap();
    assert_eq!(t.icon_of(new), None);
    assert_eq!(t.beside(saved).0, Some(ICON));
    t.has_icon(new, 7);
    assert_eq!(t.beside(saved).0, Some(ICON));
}

#[test]
fn a_feed_that_names_another_site_loses_its_icon() {
    let t = TestStore::new();
    let link = url("https://feeds.example/news");
    let add = |site: &str| {
        let site = Some(url(site));
        t.store.add_feed(&link, "News", site.as_ref()).unwrap()
    };
    let feed = add("https://news.example/");
    t.has_icon(feed, ICON);
    add("https://news.example/");
    assert_eq!(t.icon_of(feed), Some(ICON));
    add("https://other.example/");
    assert_eq!(t.icon_of(feed), None);
    // A file can name the first site of a feed that was left.
    let feed = t.feed("news");
    t.has_icon(feed, ICON);
    t.store.remove_feed(feed).unwrap();
    let file = r#"<opml version="2.0"><body><outline text="News"
        xmlUrl="https://news.example/feed" htmlUrl="https://www.news.example/"/></body></opml>"#;
    let file = feedstone_core::opml::read(file.as_bytes()).unwrap();
    t.store.add_outlines(&file.outlines).unwrap();
    assert!(t.info(feed).site.is_some());
    assert_eq!(t.icon_of(feed), None);
}

#[test]
fn a_comment_has_the_icon_of_its_feed() {
    let t = TestStore::new();
    let talk = t.feed("talk");
    let words = "We tried this for a year, and the harbour never closed on a single day of it.";
    let id = t.created(with_text(entry(talk, "talk.example", STORY), words));
    t.load_story(id);
    let icon = || t.article(id).comment.unwrap().icon;
    assert_eq!(icon(), None);
    t.has_icon(talk, ICON);
    assert_eq!(icon(), Some(file(ICON)));
    assert_eq!(t.article(id).icon, None, "the newspaper has none");
    t.change("UPDATE feed SET new_owner_at = '9999-01-01T00:00:00.000000000Z'");
    assert_eq!(icon(), None);
}

#[test]
fn without_pictures_in_lists_a_card_has_only_its_icon() {
    let t = TestStore::new();
    let news = t.feed("news");
    let id = t.created(genuine(news));
    t.has_icon(news, ICON);
    t.has_both_pictures(id);
    let mut settings = t.store.settings().unwrap();
    assert!(settings.list_pictures);
    settings.list_pictures = false;
    t.store.save_settings(&settings).unwrap();
    assert_eq!(t.beside(id), (Some(ICON), None));
    settings.list_pictures = true;
    t.store.save_settings(&settings).unwrap();
    assert_eq!(t.beside(id), (Some(ICON), Some(OF_FEED)));
}

/// Otherwise a damaged name of a file would hide an article or a feed.
#[test]
fn a_damaged_name_of_a_picture_costs_only_the_picture() {
    let t = TestStore::new();
    let news = t.feed("news");
    let id = t.created(genuine(news));
    t.has_icon(news, ICON);
    t.has_both_pictures(id);
    t.change("UPDATE feed_icon SET file = x'00'");
    t.change("UPDATE thumbnail SET file = x'00'");
    assert_eq!(t.beside(id), NOBODYS);
    assert_eq!(t.icon_of(news), None);
}

/// All lists have them, also that of a folder, which reads fewer columns.
#[test]
fn every_list_has_icons_and_pictures() {
    let t = TestStore::new();
    let news = t.feed("news");
    let id = t.created(genuine(news));
    t.store.set_saved(id, true).unwrap();
    t.has_icon(news, ICON);
    t.has_both_pictures(id);
    let found = Query::parse("story").unwrap();
    let lists = [
        t.cards(),
        t.home_today().rest.items,
        t.store.saved(None).unwrap().items,
        t.store.articles_in(ListId::Feed(news), None).unwrap().items,
        t.store.search(&found, None).unwrap().items,
    ];
    for (n, list) in lists.iter().enumerate() {
        assert_eq!(list.len(), 1, "{n}");
        let expected = (Some(file(ICON)), Some(file(OF_FEED)));
        assert_eq!((list[0].icon, list[0].thumbnail), expected, "{n}");
    }
}
