//! What a feed says itself about a page of another site: when it is shown, and as whose words.

mod common;

use common::{TestStore, item, paragraph, sourced, url};
use feedstone_core::blocks::{Block, BlockKind, plain_text};
use feedstone_core::extract::metadata::{Metadata, Origin};
use feedstone_core::search::Query;
use feedstone_core::store::{Article, Comment, NewItem, NewPage, Saved};
use uuid::Uuid;

const STORY: &str = "https://news.example/story";
const TRUTH: &str = "On Monday the council voted to light the old lamp again, after a long argument about the price.";
const OTHER: &str = "Nobody asked the birds, and they were there before all of us.";
const COMMENT: &str = "I took that ferry as a child, and nobody told me that the light was gone.";

impl TestStore {
    fn article(&self, id: Uuid) -> Article {
        self.store.article(id).unwrap().unwrap()
    }

    fn comment(&self, id: Uuid) -> Option<Comment> {
        self.article(id).comment
    }

    /// The name and host of the comment that is shown, and its text.
    fn says(&self, id: Uuid) -> Option<(String, Option<String>, String)> {
        let comment = self.comment(id)?;
        Some((comment.feed, comment.host, plain_text(&comment.blocks)))
    }

    /// Saves the page that a load of this article would bring from `at`.
    fn load(&self, id: Uuid, at: &str, text: &str) {
        let page = NewPage {
            final_url: url(at),
            blocks: paragraph(text.into()),
            text: text.into(),
            metadata: of_the_newspaper(text),
            ..common::page(self.article(id).feed_version)
        };
        self.store.save_page(id, page).unwrap();
    }

    /// An article that one feed has, with the page of the newspaper.
    fn loaded(&self, item: NewItem) -> Uuid {
        let id = self.created(item);
        self.load(id, STORY, TRUTH);
        id
    }
}

fn of_the_newspaper(text: &str) -> Metadata {
    Metadata {
        word_count: text.split_whitespace().count() as u32,
        title: sourced("The light returns".into(), Origin::Meta),
        site_name: sourced("The Newspaper".into(), Origin::Meta),
        description: sourced(
            "A vote in the town hall ends ten dark years at the pier.".into(),
            Origin::Meta,
        ),
        ..Metadata::default()
    }
}

/// What the feed of a site says about the story.
fn entry(feed: Uuid, site: &str, text: &str) -> NewItem {
    let mut item = NewItem {
        link: Some(url(STORY)),
        origin: Some(url(&format!("https://{site}/"))),
        blocks: paragraph(text.into()),
        text: text.into(),
        ..item(feed, STORY)
    };
    item.metadata.title = sourced("A light".into(), Origin::Feed);
    item
}

fn said(feed: &str, text: &str) -> Option<(String, Option<String>, String)> {
    Some((feed.into(), Some(format!("{feed}.example")), text.into()))
}

#[test]
fn a_comment_stands_beside_the_page_and_changes_nothing_of_it() {
    let t = TestStore::new();
    let mut item = entry(t.feed("blog"), "blog.example", COMMENT);
    item.metadata.language = sourced("es".into(), Origin::Feed);
    let id = t.created(item);
    assert_eq!(
        t.comment(id),
        None,
        "it is the article until the page is there"
    );
    t.load(id, STORY, TRUTH);
    assert_eq!(t.says(id), said("blog", COMMENT));
    let article = t.article(id);
    assert_eq!(article.comment.unwrap().language.as_deref(), Some("es"));
    assert_eq!(plain_text(&article.blocks), TRUTH);
    assert_eq!(article.metadata, of_the_newspaper(TRUTH));
    assert_eq!(article.site, "The Newspaper");
    let card = &t.store.latest(1).unwrap()[0];
    assert_eq!(card.title.as_deref(), Some("The light returns"));
    assert_eq!(card.site, "The Newspaper");
}

/// Its own words are the article then, so a box would say them twice. In a story of several feeds the
/// page is shown, with the words of the episode in the box and without its sound.
#[test]
fn an_episode_comments_only_on_a_story_of_several() {
    let t = TestStore::new();
    let id = t.loaded(NewItem {
        audio: common::episode("https://cdn.example/1.mp3", 60),
        ..entry(t.feed("show"), "show.example", COMMENT)
    });
    let article = t.article(id);
    assert_eq!(plain_text(&article.blocks), COMMENT);
    assert!(article.audio.is_some() && article.comment.is_none());
    t.created(entry(t.feed("talk"), "talk.example", OTHER));
    let article = t.article(id);
    assert_eq!(plain_text(&article.blocks), TRUTH);
    assert_eq!(article.audio, None);
    assert_eq!(t.says(id), said("show", COMMENT));
}

#[test]
fn a_text_that_the_page_has_too_is_no_comment() {
    for text in [
        TRUTH,
        "On Monday the council voted to light the old lamp again…",
        "The light returns",
        "A vote in the town hall ends ten dark years at the pier.",
        "",
    ] {
        let t = TestStore::new();
        let id = t.loaded(entry(t.feed("blog"), "blog.example", text));
        assert_eq!(t.comment(id), None, "{text}");
    }
}

#[test]
fn a_feed_of_the_same_site_or_owner_gives_no_comment() {
    for (origin, story, expected) in [
        ("https://news.example/", STORY, false),
        ("https://www.news.example/", STORY, false),
        (
            "https://gitlab.com/ana",
            "https://gitlab.com/ana/app/1",
            false,
        ),
        (
            "https://gitlab.com/evil",
            "https://gitlab.com/ana/app/1",
            true,
        ),
    ] {
        let t = TestStore::new();
        let mut item = entry(t.feed("a"), "a.example", COMMENT);
        (item.origin, item.link) = (Some(url(origin)), Some(url(story)));
        item.is_excerpt = true;
        let id = t.created(item);
        t.load(id, story, TRUTH);
        assert_eq!(t.comment(id).is_some(), expected, "{origin}");
    }
}

/// A page without words is not shown, so the feed's text is the article already.
#[test]
fn there_is_no_comment_without_a_page() {
    let t = TestStore::new();
    let id = t.created(entry(t.feed("blog"), "blog.example", COMMENT));
    t.load(id, STORY, "");
    assert_eq!(t.comment(id), None);
    assert_eq!(plain_text(&t.article(id).blocks), COMMENT);
}

/// It can call itself anything, so its host is always told, and it is the one that answered.
#[test]
fn a_hostile_feed_cannot_hide_who_speaks() {
    let t = TestStore::new();
    let address = url("https://news.example.evil.example/feed");
    let feed = t.store.add_feed(&address, "The Newspaper", None).unwrap();
    let mut item = entry(feed, "evil.example", COMMENT);
    item.metadata.site_name = sourced("The Newspaper".into(), Origin::Feed);
    let id = t.loaded(item);
    let comment = t.comment(id).unwrap();
    assert_eq!(comment.feed, "The Newspaper");
    assert_eq!(comment.host.as_deref(), Some("evil.example"));
    assert!(!format!("{:?}", t.article(id).blocks).contains("ferry"));

    // Nobody knows who wrote it when the feed moved and that was not stored.
    t.change("UPDATE article_content SET origin = NULL WHERE source = 'feed'");
    let moved = "INSERT OR REPLACE INTO fetch_state (feed_id, failures, moved_to)
        SELECT id, 0, 'https://other.example/' FROM feed";
    t.sql().execute(moved, []).unwrap();
    assert_eq!(t.comment(id), None);
}

#[test]
fn a_comment_follows_the_edits_of_its_feed() {
    let t = TestStore::new();
    let feed = t.feed("blog");
    let id = t.loaded(entry(feed, "blog.example", COMMENT));
    let edited = format!("{COMMENT} Update: I was wrong about the ferry, it was the other one.");
    let save = |text: &str| {
        t.store
            .save_item(entry(feed, "blog.example", text))
            .unwrap()
    };
    assert_eq!(save(&edited), Saved::Updated(id));
    assert_eq!(t.says(id), said("blog", &edited));
}

/// What an entry says about another page is no comment on this one, which stays until that is loaded.
#[test]
fn a_comment_goes_when_the_entry_leads_elsewhere() {
    let other = "https://other.example/2";
    for is_saved in [false, true] {
        let t = TestStore::new();
        let feed = t.feed("blog");
        let id = t.loaded(entry(feed, "blog.example", COMMENT));
        t.store.set_saved(id, is_saved).unwrap();
        let about_other = "These people lie about everything, and you should not trust a word.";
        let edit = |link: &str, text: &str| {
            let mut item = entry(feed, "blog.example", text);
            item.link = Some(url(link));
            t.store.save_item(item).unwrap();
        };
        edit(other, about_other);
        assert_eq!(plain_text(&t.article(id).blocks), TRUTH);
        assert_eq!(t.comment(id), None, "saved: {is_saved}");

        edit(STORY, COMMENT);
        assert_eq!(t.says(id), said("blog", COMMENT), "it leads back");

        edit(other, about_other);
        t.load(
            id,
            other,
            "Another site has a long text about something else entirely today.",
        );
        let expected = if is_saved {
            None
        } else {
            said("blog", about_other)
        };
        assert_eq!(t.says(id), expected, "saved: {is_saved}");
    }
}

/// The entry stays in its story while its page is shown, but no longer speaks about it.
#[test]
fn a_feed_that_leads_elsewhere_is_silent_in_a_story_of_several() {
    let t = TestStore::new();
    let (blog, late) = (t.feed("blog"), t.feed("late"));
    let id = t.loaded(entry(blog, "blog.example", COMMENT));
    t.created(entry(late, "late.example", OTHER));
    assert_eq!(t.says(id), said("blog", COMMENT));

    let mut item = entry(blog, "blog.example", COMMENT);
    item.link = Some(url("https://other.example/2"));
    t.store.save_item(item).unwrap();
    assert_eq!(t.store.latest(10).unwrap().len(), 1);
    assert_eq!(plain_text(&t.article(id).blocks), TRUTH);
    assert_eq!(t.says(id), said("late", OTHER));
}

/// Its page counts as loaded for each edit, but its new words are still about something else.
#[test]
fn an_entry_that_stays_in_a_saved_story_does_not_speak_about_its_new_page() {
    let about_other = "These people lie about everything, and you should not trust a word.";
    for others in [None, Some("late")] {
        // Stored before the app knew for which link and from where.
        for is_old in [false, true] {
            for link in [
                "https://other.example/2",
                "https://news.example/",
                "https://news.example/other",
                "https://blog.example/2",
            ] {
                let what = format!("{others:?} {is_old} {link}");
                let t = TestStore::new();
                let blog = t.feed("blog");
                let id = t.loaded(entry(blog, "blog.example", COMMENT));
                if let Some(late) = others {
                    t.created(entry(t.feed(late), "late.example", OTHER));
                }
                if is_old {
                    t.change("UPDATE article_content SET entry = NULL");
                    t.change("UPDATE article_content SET origin = NULL WHERE source = 'page'");
                }
                t.store.set_saved(id, true).unwrap();
                for text in [
                    about_other,
                    "They also lie about the birds, as everybody in town knows.",
                ] {
                    let mut item = entry(blog, "blog.example", text);
                    item.link = Some(url(link));
                    t.store.save_item(item).unwrap();
                    let article = t.article(id);
                    assert_eq!(plain_text(&article.blocks), TRUTH, "{what}");
                    assert_eq!(article.link, Some(url(STORY)), "{what}");
                    let expected = others.and_then(|late| said(late, OTHER));
                    assert_eq!(t.says(id), expected, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_private_feed_and_one_at_home_show_no_host() {
    for (address, is_private) in [
        ("https://letters.example/feed?token=secret", true),
        ("https://letters.example/feed", true),
        ("http://192.168.1.7/feed", false),
        ("http://nas.local/feed", false),
    ] {
        let t = TestStore::new();
        let address = url(address);
        let feed = t.store.add_feed(&address, "Letters", None).unwrap();
        t.store.set_feed_private(feed, is_private).unwrap();
        let mut item = entry(feed, "letters.example", COMMENT);
        item.origin = Some(address.join("/").unwrap());
        let id = t.loaded(item);
        assert_eq!(t.says(id), Some(("Letters".into(), None, COMMENT.into())));
        let shown = format!("{:?}", t.comment(id));
        assert!(
            !shown.contains("secret") && !shown.contains("letters.example"),
            "{shown}"
        );
    }
}

/// The feed chooses its address, so one that only looks private must not hide who answered.
#[test]
fn a_feed_that_looks_private_shows_its_host_and_nothing_else_of_its_address() {
    for address in [
        "https://evil.example/feed?token=secret",
        "https://evil.example/private/secret/feed",
        "https://user:secret@evil.example/feed",
    ] {
        let t = TestStore::new();
        let feed = t.store.add_feed(&url(address), "The Times", None).unwrap();
        let id = t.loaded(entry(feed, "evil.example", COMMENT));
        // As stored now, and by an older version, which has only the address of the feed.
        for _ in 0..2 {
            assert_eq!(t.comment(id).unwrap().host.as_deref(), Some("evil.example"));
            assert!(!format!("{:?}", t.comment(id)).contains("secret"));
            t.change("UPDATE article_content SET origin = NULL WHERE source = 'feed'");
        }
    }
}

/// One of the two is enough: the address that the user follows, or the one that answered.
#[test]
fn a_feed_with_any_address_at_home_shows_no_host() {
    for (followed, answered) in [
        ("http://nas.local/feed", "https://blog.example/"),
        ("https://blog.example/feed", "http://192.168.1.7/"),
    ] {
        let t = TestStore::new();
        let feed = t.store.add_feed(&url(followed), "Blog", None).unwrap();
        let mut item = entry(feed, "blog.example", COMMENT);
        item.origin = Some(url(answered));
        let id = t.loaded(item);
        assert_eq!(t.comment(id).unwrap().host, None, "{followed}");
    }
}

/// Many people share some hosts, and only the path tells them apart.
#[test]
fn a_shared_host_is_shown_with_the_owner_of_the_pages() {
    let long = format!("https://gitlab.com/{}", "a-".repeat(500));
    let cut = format!("gitlab.com/{}a", "a-".repeat(31));
    for (followed, answered, expected) in [
        (
            "https://medium.com/feed/@evil",
            "https://medium.com/@evil",
            "medium.com/@evil",
        ),
        (
            "https://gitlab.com/evil/app.atom",
            "https://gitlab.com/evil",
            "gitlab.com/evil",
        ),
        (
            "https://uni.example/~evil/feed",
            "https://uni.example/~evil",
            "uni.example/~evil",
        ),
        (
            "https://medium.com./feed/@evil",
            "https://medium.com./@evil",
            "medium.com/@evil",
        ),
        // Signs that turn the text around stay encoded.
        (
            "https://medium.com/feed/@a\u{202e}b",
            "https://medium.com/@a\u{202e}b",
            "medium.com/@a%E2%80%AEb",
        ),
        // Nobody is told by the path of any other host.
        (
            "https://blog.example/evil/feed",
            "https://blog.example/",
            "blog.example",
        ),
        // The feed chooses the rest of its address, so a look of privacy hides nothing.
        (
            "https://medium.com/feed/@evil?token=secret",
            "https://medium.com/@evil",
            "medium.com/@evil",
        ),
        (
            "https://user:secret@gitlab.com/evil/private/secret.atom",
            "https://gitlab.com/evil",
            "gitlab.com/evil",
        ),
        (
            "https://storage.googleapis.com/a1b2c3d4e5f6a7b8c9d0e1/secret",
            "https://storage.googleapis.com/a1b2c3d4e5f6a7b8c9d0e1",
            "storage.googleapis.com/a1b2c3d4e5f6a7b8c9d0e1",
        ),
        (&long, &long, &cut),
    ] {
        let t = TestStore::new();
        let feed = t.store.add_feed(&url(followed), "Ana", None).unwrap();
        let mut item = entry(feed, "blog.example", COMMENT);
        item.origin = Some(url(answered));
        let id = t.loaded(item);
        let shown = || t.comment(id).unwrap().host;
        assert_eq!(shown().as_deref(), Some(expected));
        // An older version stored only the whole address of the feed.
        t.change("UPDATE article_content SET origin = NULL WHERE source = 'feed'");
        assert_eq!(shown().as_deref(), Some(expected));
        t.store.set_feed_private(feed, true).unwrap();
        assert_eq!(shown(), None);
    }
}

/// Anybody can put a feed there, and the host alone would look like that of the story.
#[test]
fn a_feed_of_nobody_on_a_shared_host_has_no_box() {
    let story = "https://gitlab.com/ana/lamp/1";
    for (followed, answered, expected) in [
        (
            "https://gitlab.com/-/snippets/1/raw/feed.xml",
            "https://gitlab.com/",
            None,
        ),
        (
            "https://gitlab.com./-/snippets/1/raw/feed.xml",
            "https://gitlab.com./",
            None,
        ),
        ("https://medium.com/feed", "https://medium.com/", None),
        (
            "https://gitlab.com/evil.atom",
            "https://gitlab.com/evil",
            Some("gitlab.com/evil"),
        ),
    ] {
        let t = TestStore::new();
        let feed = t.store.add_feed(&url(followed), "Ana", None).unwrap();
        let mut item = entry(feed, "blog.example", COMMENT);
        (item.origin, item.link) = (Some(url(answered)), Some(url(story)));
        let id = t.created(item);
        t.load(id, story, TRUTH);
        assert_eq!(plain_text(&t.article(id).blocks), TRUTH);
        let host = || t.comment(id).map(|comment| comment.host.unwrap());
        assert_eq!(host().as_deref(), expected, "{followed}");
    }
}

/// The feed is not the one whose article is shown, so nothing else needs it.
#[test]
fn damage_to_a_feed_costs_only_its_box() {
    for damage in [
        "UPDATE feed SET url = 'no address' WHERE url LIKE '%blog%'",
        "UPDATE article_content SET blocks = 'x' WHERE blocks LIKE '%ferry%'",
        "UPDATE article_content SET metadata = 'x' WHERE blocks LIKE '%ferry%'",
    ] {
        let t = TestStore::new();
        let id = t.loaded(entry(t.feed("links"), "links.example", "The light returns"));
        t.created(entry(t.feed("blog"), "blog.example", COMMENT));
        assert_eq!(t.says(id), said("blog", COMMENT));
        t.change(damage);
        let article = t.store.article(id);
        let article = article.unwrap_or_else(|error| panic!("{damage}: {error}"));
        assert_eq!(plain_text(&article.as_ref().unwrap().blocks), TRUTH);
        assert_eq!(article.unwrap().comment, None, "{damage}");
    }
}

#[test]
fn the_name_is_the_one_that_the_user_gave() {
    let t = TestStore::new();
    let feed = t.feed("blog");
    let id = t.loaded(entry(feed, "blog.example", COMMENT));
    t.store.set_feed_name(feed, Some("My friend")).unwrap();
    assert_eq!(t.comment(id).unwrap().feed, "My friend");
}

/// The page stays when the user no longer always wants it, and so does the comment.
#[test]
fn a_comment_is_in_sight_whether_full_pages_are_wanted_or_not() {
    let t = TestStore::new();
    let feed = t.feed("blog");
    t.store.set_feed_full_page(feed, true).unwrap();
    let id = t.loaded(entry(feed, "blog.example", COMMENT));
    assert_eq!(t.says(id), said("blog", COMMENT));
    t.store.set_feed_full_page(feed, false).unwrap();
    assert_eq!(t.says(id), said("blog", COMMENT));
    assert_eq!(plain_text(&t.article(id).blocks), TRUTH);
}

/// As it is stored in a library from before the box.
#[test]
fn an_article_that_was_loaded_earlier_has_its_comment() {
    let t = TestStore::new();
    let id = t.loaded(entry(t.feed("blog"), "blog.example", COMMENT));
    t.change("UPDATE article_content SET origin = NULL");
    let article = t.reopened().article(id).unwrap().unwrap();
    assert_eq!(plain_text(&article.comment.unwrap().blocks), COMMENT);
}

// Stories of several feeds

#[test]
fn the_first_comment_of_a_followed_feed_is_shown() {
    let t = TestStore::new();
    let [links, blog, late] = ["links", "blog", "late"].map(|name| t.feed(name));
    let id = t.loaded(entry(links, "links.example", "The light returns"));
    t.created(entry(blog, "blog.example", COMMENT));
    t.created(entry(late, "late.example", OTHER));
    assert_eq!(t.store.latest(10).unwrap().len(), 1);
    assert_eq!(t.says(id), said("blog", COMMENT));

    t.store.remove_feed(blog).unwrap();
    assert_eq!(t.says(id), said("late", OTHER), "a removed feed is silent");
    t.store.restore_feed(blog).unwrap();
    assert_eq!(t.says(id), said("blog", COMMENT));
}

/// The user saved the article with these words.
#[test]
fn a_saved_article_keeps_the_comment_of_its_removed_feed() {
    let t = TestStore::new();
    let feed = t.feed("blog");
    let id = t.loaded(entry(feed, "blog.example", COMMENT));
    t.store.set_saved(id, true).unwrap();
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.says(id), said("blog", COMMENT));
}

/// Also while the user follows another feed that has the story but says nothing.
#[test]
fn a_removed_feed_speaks_only_in_a_saved_article_and_after_all_others() {
    let t = TestStore::new();
    let (blog, links) = (t.feed("blog"), t.feed("links"));
    let id = t.loaded(entry(blog, "blog.example", COMMENT));
    t.created(entry(links, "links.example", "The light returns"));
    t.store.remove_feed(blog).unwrap();
    assert_eq!(t.comment(id), None);
    t.store.set_saved(id, true).unwrap();
    assert_eq!(t.says(id), said("blog", COMMENT));

    t.created(entry(t.feed("late"), "late.example", OTHER));
    assert_eq!(t.says(id), said("late", OTHER));
}

/// The second feed of a newspaper is no commenter of its own story.
#[test]
fn a_feed_of_the_site_of_the_story_gives_no_comment_in_a_story_of_several() {
    let t = TestStore::new();
    let id = t.created(entry(t.feed("news"), "news.example", TRUTH));
    t.created(entry(t.feed("sport"), "news.example", COMMENT));
    t.created(entry(t.feed("links"), "links.example", "The light returns"));
    assert_eq!(t.store.latest(10).unwrap().len(), 1);
    assert_eq!(t.comment(id), None);
    t.created(entry(t.feed("blog"), "blog.example", OTHER));
    assert_eq!(t.says(id), said("blog", OTHER));
}

/// Each costs a comparison of two texts whenever the article is opened.
#[test]
fn no_more_than_ten_feeds_are_asked() {
    for (silent, expected) in [(9, true), (10, false)] {
        let t = TestStore::new();
        let id = t.loaded(entry(t.feed("a0"), "a0.example", "The light returns"));
        for n in 1..silent {
            let name = format!("a{n}");
            let site = format!("{name}.example");
            t.created(entry(t.feed(&name), &site, "The light returns"));
        }
        t.created(entry(t.feed("blog"), "blog.example", COMMENT));
        assert_eq!(t.comment(id).is_some(), expected, "{silent}");
    }
}

/// The newspaper's own feed gives the article then, and the blog still has something to say.
#[test]
fn a_comment_stands_beside_the_newspapers_own_text() {
    for blog_is_first in [true, false] {
        let t = TestStore::new();
        let (news, blog) = (t.feed("news"), t.feed("blog"));
        let mut items = vec![
            entry(blog, "blog.example", COMMENT),
            entry(news, "news.example", TRUTH),
        ];
        if !blog_is_first {
            items.reverse();
        }
        let ids: Vec<_> = items.into_iter().map(|item| t.created(item)).collect();
        assert_eq!(t.says(ids[0]), said("blog", COMMENT));
        assert_eq!(t.article(ids[0]).site, "news");
        assert_eq!(plain_text(&t.article(ids[0]).blocks), TRUTH);
    }
}

/// Beside an excerpt, nobody can tell a comment from the rest of the article.
#[test]
fn an_excerpt_has_no_comment() {
    let t = TestStore::new();
    let mut excerpt = entry(
        t.feed("news"),
        "news.example",
        "On Monday the council voted…",
    );
    excerpt.is_excerpt = true;
    let id = t.created(excerpt);
    t.created(entry(t.feed("blog"), "blog.example", COMMENT));
    assert_eq!(t.comment(id), None);
    t.load(id, STORY, TRUTH);
    assert_eq!(t.says(id), said("blog", COMMENT));
}

/// The card does not show the words of the box, so a search could not say why it found it.
#[test]
fn a_search_does_not_find_a_comment() {
    let t = TestStore::new();
    t.loaded(entry(t.feed("blog"), "blog.example", COMMENT));
    let found = |words: &str| {
        let query = Query::parse(words).unwrap();
        t.store.search(&query, None).unwrap().items.len()
    };
    assert_eq!((found("council"), found("ferry")), (1, 0));
}

/// All of its formatting is kept, as in any article.
#[test]
fn a_comment_keeps_its_blocks() {
    let t = TestStore::new();
    let mut item = entry(t.feed("blog"), "blog.example", COMMENT);
    let quote = BlockKind::Quote {
        blocks: paragraph(TRUTH.into()),
    };
    item.blocks.push(Block { id: 0, kind: quote });
    item.text = plain_text(&item.blocks);
    let blocks = item.blocks.clone();
    let id = t.loaded(item);
    assert_eq!(t.comment(id).unwrap().blocks, blocks);
}
