//! One story from several feeds: grouping, whose text is trusted, states, and old articles.

mod common;

use std::collections::HashSet;
use std::time::Instant;

use common::{BACK_TO_VERSION_8, TestStore, item, paragraph, sourced, url};
use feedstone_core::blocks::{Block, BlockKind, plain_text};
use feedstone_core::extract::metadata::{ArticleDate, Metadata, Origin};
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::fetch::Fetcher;
use feedstone_core::home::Home;
use feedstone_core::images::Images;
use feedstone_core::pipeline::{Pace, load_full, refresh, subscribe};
use feedstone_core::store::{
    Article, ArticleSummary, ContentSource, NewItem, NewPage, Saved, StoreError,
};
use jiff::civil::{Date, date};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;
use wiremock::matchers::path;
use wiremock::{Mock, MockServer, ResponseTemplate};

const STORY: &str = "https://news.example/story";
const TODAY: Date = date(2026, 12, 27);

impl TestStore {
    fn article(&self, id: Uuid) -> Article {
        self.store.article(id).unwrap().unwrap()
    }

    fn text(&self, id: Uuid) -> String {
        plain_text(&self.article(id).blocks)
    }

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

    fn load_with(&self, id: Uuid, at: &str, text: &str, metadata: Metadata) {
        let page = NewPage {
            final_url: url(at),
            blocks: paragraph(text.into()),
            text: text.into(),
            metadata,
            ..common::page(self.article(id).feed_version)
        };
        self.store.save_page(id, page).unwrap();
    }

    fn home(&self) -> Home {
        self.store.home(Timestamp::now(), TODAY, None).unwrap()
    }

    fn on_home(&self) -> HashSet<Uuid> {
        let home = self.home();
        let both = home.priority.into_iter().chain(home.rest.items);
        both.map(|card| card.id).collect()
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
                    "http://blog.example/post?utm_source=talk#top",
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
        t.store.set_saved(lead, true).unwrap();
        let second = t.created(episode(2));

        let cards = t.cards();
        let ids: HashSet<_> = cards.iter().map(|card| card.id).collect();
        assert_eq!(ids, [first, talked, second].into());
        for card in cards {
            assert_eq!(
                (card.read, card.saved),
                (card.id != second, card.id != second)
            );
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
            let evil = |key: &str| NewItem {
                item_key: key.into(),
                metadata: Metadata {
                    title: sourced(key.into(), Origin::Feed),
                    ..Metadata::default()
                },
                ..entry(feeds[2], "evil.example", STORY)
            };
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
    assert!(!t.store.catch_up(10).unwrap());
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
                t.load_with(ids[1][0], link, "A page", canonical(claims));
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
        while store.catch_up(200).unwrap() {}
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
fn an_entry_that_moves_to_another_story_does_not_close_it() {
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
    t.store.mark_read(id).unwrap();
    t.store.set_done(id, true).unwrap();
    t.store.set_saved(id, true).unwrap();
    for n in [0, 1, 2] {
        t.store.save_item(version(&link(n))).unwrap();
        assert_eq!(t.article(id).id, t.article(stories[n]).id);
        assert_eq!(t.home().rest.items.len(), 3, "{n}");
        assert_eq!(t.unread(news), 3, "{n}");
        assert!(t.article(id).saved, "what the user saved is kept");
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
    t.sql()
        .execute_batch(
            "CREATE TRIGGER stop BEFORE UPDATE OF page_key ON article WHEN NEW.page_key IS NOT NULL
             BEGIN SELECT RAISE(ABORT, 'stop'); END;",
        )
        .unwrap();
    item.link = Some(url("https://evil.example/own"));
    assert!(t.store.save_item(item).is_err());
    assert_nothing_false(&t, first);
    t.sql().execute_batch("DROP TRIGGER stop").unwrap();
    assert!(!t.store.catch_up(10).unwrap());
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
fn one_feed_without_pages_or_with_full_pages_decides_for_the_group() {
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
                assert!(article.no_pages && article.full_page);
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

    let words = "The keepers climbed the stairs every evening and cleaned the glass of the lamp. ";
    let html = format!(
        "<html><body><article><h1>Paper</h1><p>{}</p></article>",
        words.repeat(8)
    );
    let page = ResponseTemplate::new(200).set_body_raw(html, "text/html");
    serve(&web.news, "/story", page).await;
    load_full(id, &web.fetcher, &Pace::new(), &web.t.store)
        .await
        .unwrap();
    assert_eq!(
        origins(),
        [Some(site.clone()), Some(format!("{site}story"))]
    );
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
            .map(|n| t.created(entry(feeds[n], "a.example", &short(n))))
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
            t.load(ids[n], STORY, "The page");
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
            assert_eq!(t.home().priority.len(), 1);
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
    assert_eq!(t.home().priority.len(), 2);
    assert_eq!(t.picks().len(), 2);
    t.load(first, STORY, "The page");
    assert_eq!(t.picks(), [(first, TODAY.to_string())]);
    let home = t.home();
    assert_eq!((home.priority.len(), home.priority[0].id), (1, first));

    // The lead leaves, because its feed has another article for the page.
    let mut twin = entry(talk, "talk.example", STORY);
    twin.item_key = "twin".into();
    twin.metadata.title = sourced("Twin".into(), Origin::Feed);
    t.created(twin);
    assert_eq!(t.cards().len(), 3);
    let picked: HashSet<_> = t.picks().into_iter().map(|(id, _)| id).collect();
    assert!(picked.is_superset(&[first, second].into()));

    // A pick of a member that had none before.
    let t = TestStore::new();
    let (show, talk) = (t.feed("show"), t.feed("talk"));
    t.store.set_feed_important(show, true).unwrap();
    let first = t.created(entry(talk, "talk.example", short));
    episode = entry(show, "show.example", STORY);
    t.created(episode);
    assert_eq!(t.home().priority.len(), 1);
    t.load(first, STORY, "The page");
    assert_eq!(t.picks(), [(first, TODAY.to_string())]);
    assert_eq!(t.home().priority[0].id, first);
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

#[tokio::test]
async fn the_images_of_a_saved_story_stay() {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    let server = MockServer::start().await;
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([0, 0, 0, 20, 0, 0, 0, 20, 8, 6, 0, 0, 0]);
    serve(
        &server,
        "/a.png",
        ResponseTemplate::new(200).set_body_bytes(png),
    )
    .await;
    let host = ("127.0.0.1".to_owned(), server.address().port());
    let store = std::sync::Arc::new(t.reopened());
    let images = Images::new(
        t.folder.join("images"),
        store,
        std::sync::Arc::new(Fetcher::new([host].into())),
    );
    let src = url(&format!("{}/a.png", server.uri()));
    let first = t.created(entry(a, "a.example", "https://short.example/1"));
    let second = t.created(entry(b, "b.example", STORY));
    images.get(second, &src).await.unwrap();
    t.load(first, STORY, "The page");
    t.store.set_saved(second, true).unwrap();
    let left = || std::fs::read_dir(t.folder.join("images")).unwrap().count();
    let later = Timestamp::now() + days(40);
    images.clean(later).unwrap();
    assert_eq!(left(), 1);
    t.store.set_saved(first, false).unwrap();
    images.clean(later).unwrap();
    assert_eq!(left(), 0);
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
    let dated = |name: &str, age: i64| {
        let item = entry(feed, "a.example", &format!("https://a.example/{name}"));
        t.created(published(item, Timestamp::now() - days(age)))
    };
    let news = [dated("a", 1), dated("b", 20), dated("c", 27)];
    dated("d", 29);
    assert_eq!(t.on_home(), news.into());
}

#[test]
fn a_feed_that_is_added_again_starts_with_old_articles() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    t.added(feed, 100);
    let dated = |name: &str, age: i64| {
        let item = entry(feed, "a.example", &format!("https://a.example/{name}"));
        t.created(published(item, Timestamp::now() - days(age)))
    };
    let before = dated("a", 50);
    t.store.remove_feed(feed).unwrap();
    t.new_feed("a");
    dated("b", 40);
    let after = dated("c", 2);
    assert_eq!(t.on_home(), [before, after].into());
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
            let old = |n: usize, site| {
                published(entry(feeds[n], site, STORY), Timestamp::now() - days(90))
            };
            vec![vec![old(0, "news.example")], vec![old(1, "talk.example")]]
        },
        |t, _, _, _| assert!(t.on_home().is_empty() && t.only_card().read),
    );
}

#[test]
fn a_state_that_was_deleted_comes_back_as_news() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    let item = entry(feed, "a.example", STORY);
    let old = t.created(published(item, Timestamp::now() - days(90)));
    t.change("UPDATE item_state SET deleted_at = ''");
    assert_eq!(t.on_home().len(), 1);
    t.store.set_saved(old, true).unwrap();
    assert_eq!(t.on_home().len(), 1);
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

// Data from before

/// A database of version 8 with 1,000 articles, 100 of them in two feeds.
fn version_8() -> TestStore {
    let t = TestStore::new();
    let (a, b) = (t.feed("a"), t.feed("b"));
    for (feed, site, numbers) in [(a, "a.example", 0..900), (b, "b.example", 800..900)] {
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
        assert_eq!(store.latest(10_000).unwrap().len(), 1_000);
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
        let pair = of(850);
        assert_eq!(pair.len(), 2);
        store.mark_read(pair[0]).unwrap();
        store.set_saved(pair[1], true).unwrap();

        let mut calls = 0;
        while store.catch_up(200).unwrap() {
            calls += 1;
            if calls % stop_after == 0 {
                store = t.reopened();
            }
            assert!(calls < 10, "it ends");
        }
        assert_eq!(calls, 4);
        let cards = store.latest(10_000).unwrap();
        assert_eq!(cards.len(), 900);
        assert_eq!(
            cards.iter().filter(|card| card.feeds.len() == 2).count(),
            100
        );
        let card = cards.iter().find(|card| pair.contains(&card.id)).unwrap();
        assert!(card.read && card.saved);
        assert!(!store.catch_up(200).unwrap());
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
    let stop = "CREATE TRIGGER stop BEFORE UPDATE OF page_key ON article
        WHEN NEW.page_key IS NOT NULL BEGIN SELECT RAISE(ABORT, 'stop'); END;";
    t.sql().execute_batch(stop).unwrap();
    assert!(t.store.save_item(with_link(STORY)).is_err());
    t.sql().execute_batch("DROP TRIGGER stop").unwrap();
    let store = t.reopened();
    assert_eq!(store.latest(10).unwrap().len(), 2);
    assert!(!store.catch_up(200).unwrap());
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
    assert!(!t.home().rest.items[0].done);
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
    let others = (0..1_100).map(|n| entry(b, "b.example", &format!("https://b.example/{n}")));
    t.store.save_items(others.collect(), None).unwrap();
    t.store.set_feed_important(a, true).unwrap();
    let home = t.home();
    let picked: Vec<_> = home.priority.iter().map(|card| card.id).collect();
    assert_eq!(picked, [lead]);
}

// Speed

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
    let start = Instant::now();
    let mut longest = std::time::Duration::ZERO;
    loop {
        let call = Instant::now();
        let is_left = store.catch_up(200).unwrap();
        longest = longest.max(call.elapsed());
        if !is_left {
            break;
        }
    }
    println!("merge: {:?}, longest call {longest:?}", start.elapsed());
    assert!(longest.as_millis() < 500, "{longest:?}");
}
