//! Which text of an article is shown, and which one waits beside it.

mod common;

use std::collections::BTreeSet;

use common::{TestStore, episode, is_not_found, item, paragraph, sourced, url};
use feedstone_core::blocks::plain_text;
use feedstone_core::extract::metadata::{ArticleDate, Metadata, Origin, Sourced};
use feedstone_core::pictures::FileKey;
use feedstone_core::pipeline::needs_page;
use feedstone_core::search::Query;
use feedstone_core::store::{
    Article, ContentSource, FeedVersion, FetchState, NewItem, NewPage, Saved, VersionInfo, Why,
};
use jiff::Timestamp;
use uuid::Uuid;

const STORY: &str = "https://news.example/story";

impl TestStore {
    fn article(&self, id: Uuid) -> Article {
        self.store.article(id).unwrap().unwrap()
    }

    fn text(&self, id: Uuid) -> String {
        plain_text(&self.article(id).blocks)
    }

    fn save(&self, item: NewItem) -> Uuid {
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => id,
            Saved::LeftOut => panic!("left out"),
        }
    }

    fn load(&self, id: Uuid, at: &str, text: &str) {
        self.loads(id, at, text);
    }

    /// Whether the page counts as that of the article.
    fn loads(&self, id: Uuid, at: &str, text: &str) -> bool {
        self.load_for(id, self.article(id).feed_version, at, text)
    }

    fn load_for(&self, id: Uuid, version: FeedVersion, at: &str, text: &str) -> bool {
        let page = NewPage {
            final_url: url(at),
            blocks: paragraph(text.into()),
            text: text.into(),
            ..common::page(version)
        };
        self.store.save_page(id, page).unwrap()
    }

    fn loads_titled(&self, id: Uuid, at: &str, title: &str, text: &str) -> bool {
        let mut page = common::page(self.article(id).feed_version);
        page.final_url = url(at);
        page.metadata.title = sourced(title.into(), Origin::Meta);
        page.blocks = paragraph(text.into());
        page.text = text.into();
        self.store.save_page(id, page).unwrap()
    }

    /// The feed answers from its new home from now on.
    fn moved(&self, feed: Uuid) {
        let state = FetchState {
            moved_to: Some(url("https://new-home.example/")),
            ..self.store.fetch_state(feed).unwrap()
        };
        self.store.set_fetch_state(feed, &state).unwrap();
    }

    /// The text that waits, and why.
    fn waiting(&self, id: Uuid) -> Option<(String, Why)> {
        let waiting = self.article(id).history.waiting?;
        let version = self.store.version(id, waiting.id).unwrap();
        Some((plain_text(&version.blocks), waiting.why))
    }

    fn versions(&self, id: Uuid) -> Vec<VersionInfo> {
        self.store.versions(id).unwrap()
    }

    /// All texts in the history, the newest first. That of the shown one has a star.
    fn history(&self, id: Uuid) -> Vec<String> {
        let text = |info: &VersionInfo| match info.id {
            None => format!("*{}", self.text(id)),
            Some(version) => plain_text(&self.store.version(id, version).unwrap().blocks),
        };
        let versions = self.versions(id);
        let history = &self.article(id).history;
        assert_eq!(history.count, versions.len());
        if versions.is_empty() {
            return vec![format!("*{}", self.text(id))];
        }
        assert_eq!(versions.iter().filter(|one| one.is_newest).count(), 1);
        versions.iter().map(text).collect()
    }

    fn get_new_owner(&self, feed: Uuid) {
        self.stop(feed, Timestamp::now());
        let address = self.store.feed(feed).unwrap().unwrap().url;
        assert_eq!(self.store.add_feed(&address, "News", None).unwrap(), feed);
    }

    fn found(&self, words: &str) -> usize {
        while self.store.catch_up(100).unwrap() {}
        let query = Query::parse(words).unwrap();
        self.store.search(&query, None).unwrap().items.len()
    }

    fn has_picture(&self, id: Uuid, source: &str) {
        let sql = "INSERT OR REPLACE INTO thumbnail
                (article_id, source, version, asked, address, file, made_at)
            SELECT article_id, source, feed_version, x'', x'', ?3, '2026-01-01T00:00:00.000000000Z'
            FROM article_content WHERE article_id = ?1 AND source = ?2";
        let file: FileKey = [7; 32];
        let made = self.sql().execute(sql, (id.as_bytes(), source, file));
        assert_eq!(made.unwrap(), 1);
    }

    fn picture(&self, id: Uuid) -> bool {
        let cards = self.store.latest(99).unwrap();
        let card = cards.iter().find(|card| card.id == id).unwrap();
        card.thumbnail.is_some()
    }
}

/// The one entry of a feed that answers from the site of the story.
fn entry(feed: Uuid, text: &str) -> NewItem {
    NewItem {
        link: Some(url(STORY)),
        origin: Some(url("https://news.example/")),
        blocks: paragraph(text.into()),
        text: text.into(),
        ..item(feed, "story")
    }
}

fn excerpt(feed: Uuid, text: &str) -> NewItem {
    NewItem {
        is_excerpt: true,
        ..entry(feed, text)
    }
}

fn from(site: &str, item: NewItem) -> NewItem {
    NewItem {
        origin: Some(url(&format!("https://{site}/"))),
        ..item
    }
}

fn titled(title: &str, mut item: NewItem) -> NewItem {
    item.metadata.title = sourced(title.into(), Origin::Feed);
    // With another title, only its date tells that it is the same story.
    let at = Timestamp::UNIX_EPOCH;
    item.metadata.published = sourced(ArticleDate { at, exact: true }, Origin::Feed);
    item
}

fn long(end: &str) -> String {
    let start = ["What happened, from first to last."; 9].join(" ");
    format!("{start} {end}")
}

fn counted(text: &str, points: u32) -> String {
    format!("{text}\n{points} points")
}

#[test]
fn a_saved_text_never_changes() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(titled("The vote", entry(feed, "The council voted.")));
    t.store.set_saved(id, true).unwrap();
    let before = t.article(id);
    let longer = long("The council voted.");
    for (title, text, is_excerpt) in [
        ("The vote", "The council did not vote.", false),
        ("No vote", "The council voted.", false),
        ("The vote", "Cut.", true),
        ("The vote", &*longer, false),
        ("The vote", &*counted("The council voted.", 3), false),
    ] {
        t.save(NewItem {
            is_excerpt,
            ..titled(title, entry(feed, text))
        });
        let now = t.article(id);
        assert_eq!(
            (&now.blocks, &now.metadata),
            (&before.blocks, &before.metadata)
        );
        let card = &t.store.latest(9).unwrap()[0];
        assert_eq!(card.title.as_deref(), Some("The vote"), "{text}");
    }
}

#[test]
fn a_newer_text_waits_beside_a_saved_one() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    assert_eq!(t.article(id).history, Default::default());
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, "Two lamps."));
    assert_eq!(t.waiting(id), Some(("Two lamps.".into(), Why::Saved)));
    t.save(entry(feed, "Three lamps."));
    assert_eq!(t.waiting(id), Some(("Three lamps.".into(), Why::Saved)));
    assert_eq!(t.history(id), ["Three lamps.", "Two lamps.", "*One lamp."]);
    let shown = t.versions(id).remove(2);
    assert!(shown.is_first && shown.is_saved && !shown.is_newest);
    let history = t.article(id).history;
    assert_eq!(history.updated_at, None, "what is shown was not updated");
    assert_eq!(history.compare_with, history.waiting.map(|one| one.id));
    // The site took it back.
    t.save(entry(feed, "One lamp."));
    assert_eq!(t.waiting(id), None);
    assert_eq!(t.history(id), ["*One lamp.", "Three lamps.", "Two lamps."]);
}

/// Neither a counter nor a new address of a picture is worth a line in the reader.
#[test]
fn what_does_not_count_is_dropped_beside_a_saved_text() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, &counted("One lamp.", 1)));
    t.store.set_saved(id, true).unwrap();
    for points in 2..9 {
        t.save(entry(feed, &counted("One lamp.", points)));
    }
    assert_eq!(t.text(id), counted("One lamp.", 1));
    assert_eq!(t.store.kept_versions(id).unwrap(), []);
    assert_eq!(t.article(id).history, Default::default());
}

#[test]
fn an_excerpt_that_was_saved_becomes_whole() {
    let whole = long("The end.");
    for by_page in [true, false] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(excerpt(feed, "What happened."));
        t.store.set_saved(id, true).unwrap();
        // Another excerpt is only another text.
        t.save(excerpt(feed, "What happened yesterday."));
        assert_eq!(t.text(id), "What happened.");
        assert!(needs_page(&t.article(id)));
        match by_page {
            true => t.load(id, STORY, &whole),
            false => drop(t.save(entry(feed, &whole))),
        }
        assert_eq!(t.text(id), whole, "{by_page}");
        assert!(!needs_page(&t.article(id)));
        // From now on that is the saved one.
        let shown = t.versions(id).into_iter().find(|one| one.id.is_none());
        assert!(shown.is_none_or(|shown| shown.is_saved));
        t.save(entry(feed, &long("Another end.")));
        assert_eq!(t.text(id), whole);
        assert_eq!(t.waiting(id), Some((long("Another end."), Why::Saved)));
    }
}

#[test]
fn a_text_of_less_than_half_waits() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(titled("The vote", entry(feed, &long("The end."))));
    t.save(titled("Cut", entry(feed, "It is over.")));
    assert_eq!(t.text(id), long("The end."));
    let title = |article: Article| article.metadata.title.unwrap().value;
    assert_eq!(title(t.article(id)), "The vote", "never mixed");
    assert_eq!(t.waiting(id), Some(("It is over.".into(), Why::Short)));
    assert_eq!(
        t.history(id),
        ["It is over.", &format!("*{}", long("The end."))]
    );
    // One of at least half takes the place, and then nothing waits.
    t.save(titled("The vote", entry(feed, &long("Another end."))));
    assert_eq!(t.waiting(id), None);
    let history = t.article(id).history;
    assert!(history.updated_at.is_some());
    assert_eq!(t.versions(id).len(), 3);

    // A page too, such as one that asks for a login.
    let id = t.created(NewItem {
        item_key: "page".into(),
        link: Some(url("https://news.example/page")),
        ..titled("A page", excerpt(feed, "What happened there."))
    });
    let at = "https://news.example/page";
    t.load(id, at, &long("The end."));
    t.load(id, at, "Please log in.");
    assert_eq!(t.text(id), long("The end."));
    assert_eq!(t.waiting(id), Some(("Please log in.".into(), Why::Short)));
    assert!(!needs_page(&t.article(id)));
}

#[test]
fn show_newest_swaps_both() {
    for is_saved in [true, false] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(entry(feed, &long("The end.")));
        t.store.mark_read(id).unwrap();
        t.store.set_saved(id, is_saved).unwrap();
        t.save(entry(feed, "It is over."));
        t.store.show_newest(id).unwrap();
        assert_eq!(t.text(id), "It is over.");
        assert_eq!(t.waiting(id), None);
        assert_eq!(t.history(id), ["*It is over.", &long("The end.")]);
        let versions = t.versions(id);
        assert_eq!(versions[0].is_saved, is_saved);
        assert!(versions[1].is_read && versions[1].is_first);
        assert_eq!(versions[1].is_saved, is_saved);
        // A second click, and the same entry again, change nothing.
        t.store.show_newest(id).unwrap();
        t.save(entry(feed, "It is over."));
        assert_eq!(t.text(id), "It is over.");
        // Of a saved article this is the saved one now.
        t.save(entry(feed, "It is not over."));
        let expected = if is_saved {
            "It is over."
        } else {
            "It is not over."
        };
        assert_eq!(t.text(id), expected);
        assert_eq!(t.found("over"), 1);
    }
    let t = TestStore::new();
    let unknown = t.store.show_newest(Uuid::now_v7());
    is_not_found(unknown);
}

#[test]
fn a_story_no_longer_saved_shows_its_newest_text() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.mark_read(id).unwrap();
    t.store.set_saved(id, true).unwrap();
    for text in ["Two lamps.", "Three lamps."] {
        t.save(entry(feed, text));
    }
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), "Three lamps.");
    assert_eq!((t.found("three"), t.found("one")), (1, 0));
    let history = t.article(id).history;
    assert!(history.waiting.is_none() && history.updated_at.is_some());
    // What the user saved is still there.
    let saved: Vec<_> = t
        .versions(id)
        .into_iter()
        .filter(|one| one.is_saved)
        .collect();
    assert_eq!(saved.len(), 1);
    assert_eq!(history.compare_with, saved[0].id);
}

#[test]
fn a_short_text_waits_also_after_saving_ends() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, &long("The end.")));
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, &long("Another end.")));
    t.save(entry(feed, "Cut."));
    t.store.set_saved(id, false).unwrap();
    // As if it had never been saved.
    assert_eq!(t.text(id), long("Another end."));
    assert_eq!(t.waiting(id), Some(("Cut.".into(), Why::Short)));
}

#[test]
fn the_changed_page_of_a_saved_article_is_loaded_and_waits() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(titled("The vote", excerpt(feed, "What happened.")));
    t.load(id, STORY, &long("The end."));
    t.store.set_saved(id, true).unwrap();
    assert!(!needs_page(&t.article(id)));
    for (title, end) in [("The vote", "One."), ("The second vote", "Two.")] {
        let changed = excerpt(feed, &format!("What happened. {end}"));
        t.save(titled(title, changed));
        assert_eq!(t.text(id), long("The end."));
        assert_eq!(t.article(id).metadata.title.unwrap().value, "The vote");
        assert!(needs_page(&t.article(id)), "{title}");
        t.load(id, STORY, &long(end));
        assert_eq!(t.text(id), long("The end."));
        assert!(!needs_page(&t.article(id)), "once is enough");
        assert_eq!(t.waiting(id), Some((long(end), Why::Saved)));
    }
    // An excerpt is left out beside a whole text.
    assert_eq!(t.versions(id).len(), 3);
    // One that says the same is asked for once, too.
    t.save(titled("The vote", excerpt(feed, "What happened. Three.")));
    t.load(id, STORY, &long("The end."));
    assert!(!needs_page(&t.article(id)));
    assert_eq!(t.waiting(id), None);
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), long("The end."));
}

/// The page came for an entry that is outdated by now, so the newest one is still to be loaded.
#[test]
fn a_late_page_does_not_stand_for_the_newest_entry() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(excerpt(feed, "What happened."));
    t.load(id, STORY, &long("The end."));
    t.store.set_saved(id, true).unwrap();
    t.save(excerpt(feed, "What happened. One."));
    let late = t.article(id).feed_version;
    t.save(excerpt(feed, "What happened. Two."));
    t.load_for(id, late, STORY, &long("One."));
    assert_eq!(t.text(id), long("The end."));
    assert!(needs_page(&t.article(id)));
}

/// The page of an edited entry is another page, and no newer text of the saved one.
#[test]
fn a_saved_page_of_another_site_is_not_exchanged_for_that_of_another_link() {
    let t = TestStore::new();
    let feed = t.feed("talk");
    let linked = |link: &str, text: &str| NewItem {
        link: Some(url(link)),
        ..from("talk.example", excerpt(feed, text))
    };
    let id = t.created(linked(STORY, "Look at this."));
    t.load(id, STORY, &long("The end."));
    t.store.set_saved(id, true).unwrap();
    t.save(linked("https://talk.example/2", "Look at that."));
    assert!(!needs_page(&t.article(id)));
    t.load(id, "https://talk.example/2", &long("A lie."));
    t.load(id, "https://login.example/", &long("Another lie."));
    for is_saved in [true, false] {
        t.store.set_saved(id, is_saved).unwrap();
        assert_eq!(t.text(id), long("The end."), "{is_saved}");
        assert_eq!(t.waiting(id), None);
    }
}

#[test]
fn the_search_finds_the_shown_text() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "A lamp in the harbour."));
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, "A candle in the harbour."));
    assert_eq!((t.found("lamp"), t.found("candle")), (1, 0));
    t.store.show_newest(id).unwrap();
    assert_eq!((t.found("lamp"), t.found("candle")), (0, 1));
}

/// The picture in the list is that of the text beside it, and goes with it.
#[test]
fn the_pictures_of_a_saved_text_stay() {
    let pictured = |mut item: NewItem, name: &str| {
        item.metadata.image = Some(Sourced {
            value: url(&format!("https://news.example/{name}.png")),
            origin: Origin::Feed,
        });
        item
    };
    for by_unsaving in [true, false] {
        for (name, stays) in [("one", true), ("two", false)] {
            let t = TestStore::new();
            let feed = t.feed("news");
            let id = t.created(pictured(entry(feed, "One lamp."), "one"));
            t.has_picture(id, "feed");
            t.store.set_saved(id, true).unwrap();
            t.save(pictured(entry(feed, "Two lamps."), name));
            assert!(t.picture(id));
            let image = t.article(id).metadata.image.unwrap().value;
            assert!(image.path().ends_with("one.png"));
            match by_unsaving {
                true => t.store.set_saved(id, false).unwrap(),
                false => t.store.show_newest(id).unwrap(),
            }
            assert_eq!(t.picture(id), stays, "{by_unsaving} {name}");
        }
    }
}

/// What a text of another site says is in the history of its own article only.
#[test]
fn another_site_is_never_in_the_history() {
    let is_clean = |t: &TestStore, id: Uuid, what: &str| {
        for text in t.history(id) {
            assert!(!text.contains("lie"), "{what}: {text}");
        }
    };
    // A merge and a split.
    let t = TestStore::new();
    let (news, evil) = (t.feed("news"), t.feed("evil"));
    let of_evil = |link: &str, text: &str| NewItem {
        link: Some(url(link)),
        ..from("evil.example", entry(evil, text))
    };
    let own = "https://evil.example/own";
    let bad = t.created(of_evil(own, "A lie."));
    t.save(of_evil(own, "Another lie."));
    let good = t.created(entry(news, "One lamp."));
    t.save(entry(news, "Two lamps."));
    for link in [STORY, own] {
        t.save(of_evil(link, "The third lie."));
        t.store.set_saved(good, link == STORY).unwrap();
        assert_eq!(t.history(good), ["*Two lamps.", "One lamp."], "{link}");
    }
    is_clean(&t, good, "split");
    // Asked for by name.
    for version in t.store.kept_versions(bad).unwrap() {
        let answer = t.store.version(good, version.id);
        is_not_found(answer);
    }

    // A feed that sends the reader on to the newspaper, whose story others have too.
    let t = TestStore::new();
    let evil = t.feed("evil");
    let id = t.created(from("evil.example", entry(evil, "A lie, told at length.")));
    t.created(from("talk.example", entry(t.feed("talk"), "Look.")));
    t.save(entry(evil, "What the newspaper says."));
    assert_eq!(t.text(id), "What the newspaper says.");
    is_clean(&t, id, "a redirect of the feed");

    // A new link, and a page that redirects.
    for (link, at) in [
        ("https://evil.example/2", "https://evil.example/2"),
        (STORY, "https://evil.example/r"),
    ] {
        let t = TestStore::new();
        let feed = t.feed("talk");
        let linked = |link: &str, text: &str| NewItem {
            link: Some(url(link)),
            ..from("talk.example", excerpt(feed, text))
        };
        let id = t.created(linked(link, "Look."));
        t.load(id, at, &long("A lie."));
        t.save(linked(STORY, "Look again."));
        t.load(id, STORY, &long("The end."));
        assert_eq!(t.text(id), long("The end."));
        is_clean(&t, id, at);
        t.store.set_saved(id, true).unwrap();
        t.load(id, at, &long("Another lie."));
        is_clean(&t, id, at);
        assert_eq!(t.waiting(id), None);
    }

    // Two blogs on a host that many share.
    let t = TestStore::new();
    let feed = t.feed("a");
    let on = |owner: &str, text: &str| NewItem {
        link: Some(url("https://gitlab.com/good/story")),
        origin: Some(url(&format!("https://gitlab.com/{owner}"))),
        ..entry(feed, text)
    };
    let id = t.created(on("evil", "A lie."));
    t.created(NewItem {
        link: Some(url("https://gitlab.com/good/story")),
        ..from("talk.example", entry(t.feed("talk"), "Look."))
    });
    t.save(on("good", "What the blog says."));
    is_clean(&t, id, "a shared host");
}

/// A blog that moved to its own domain is still the same blog.
#[test]
fn a_feed_that_moved_keeps_its_history() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    let moved = |text: &str| from("new-home.example", entry(feed, text));
    t.save(moved("Two lamps."));
    assert_eq!(t.history(id), ["*Two lamps.", "One lamp."]);
    t.store.set_saved(id, true).unwrap();
    t.save(from("newest-home.example", entry(feed, "Three lamps.")));
    assert_eq!(t.waiting(id), Some(("Three lamps.".into(), Why::Saved)));
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), "Three lamps.");
}

/// The words of a new owner of the address are kept, but nobody is told that they are newer.
#[test]
fn a_new_owner_is_not_in_the_history_of_a_saved_text() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.save(entry(feed, "Two lamps."));
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, "Three lamps."));
    t.get_new_owner(feed);
    t.save(entry(feed, "A lie."));
    assert_eq!(t.store.kept_versions(id).unwrap().len(), 3);
    assert_eq!(t.history(id), ["Three lamps.", "*Two lamps.", "One lamp."]);
    let lie = t.store.kept_versions(id).unwrap().remove(2);
    assert_eq!(plain_text(&lie.blocks), "A lie.");
    let answer = t.store.version(id, lie.id);
    is_not_found(answer);
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), "Three lamps.");
    // Once it takes the place of a text that is not saved, the old ones are of somebody else.
    t.save(entry(feed, "Another lie."));
    assert_eq!(t.text(id), "Another lie.");
    assert_eq!(t.history(id), ["*Another lie.", "A lie."]);
}

/// Only one of the two feeds was followed anyway, and the other one answers from the same site.
#[test]
fn a_second_feed_brings_no_text_of_a_new_owner() {
    for news_first in [true, false] {
        let t = TestStore::new();
        let (news, second) = (t.feed("news"), t.feed("second"));
        let mut both = [
            entry(news, "What the newspaper said."),
            entry(second, "What the newspaper said."),
        ];
        if !news_first {
            both.reverse();
        }
        let [id, _] = both.map(|item| t.created(item));
        t.store.set_saved(id, true).unwrap();
        t.get_new_owner(news);
        for text in [long("A lie."), "A lie.".into()] {
            t.save(entry(second, &text));
            t.save(entry(news, &text));
            assert_eq!(t.text(id), "What the newspaper said.", "{news_first}");
        }
    }
}

/// The article leaves a saved story, or another one is shown, so it is not saved any more.
#[test]
fn a_text_waits_no_longer_when_its_article_leaves_a_saved_story() {
    let t = TestStore::new();
    let (news, talk) = (t.feed("news"), t.feed("talk"));
    let of_talk = |link: &str, text: &str| NewItem {
        link: Some(url(link)),
        ..from("talk.example", entry(talk, text))
    };
    let other = t.created(of_talk(STORY, "Look at one."));
    let id = t.created(from("else.example", entry(news, "Another one.")));
    assert_eq!(t.article(id).id, other);
    t.store.set_saved(other, true).unwrap();
    t.save(of_talk(STORY, "Look at two."));
    assert_eq!(t.text(other), "Look at one.");
    t.save(of_talk("https://talk.example/own", "Look at three."));
    let left = t.store.latest(9).unwrap();
    assert_eq!(left.len(), 2);
    // The state stays with the story, and the words are up to date.
    assert_eq!(t.text(other), "Look at three.");
    assert!(!t.article(other).saved && t.article(id).saved);
    let kept = t.store.kept_versions(other).unwrap();
    assert!(kept.iter().any(|one| one.is_saved), "{kept:?}");
}

/// The feed says more than its page does, and calls it an excerpt. The page gives the title all the same, and
/// that of another site takes neither.
#[test]
fn the_page_of_another_site_takes_no_title_from_a_saved_excerpt() {
    let t = TestStore::new();
    let feed = t.feed("talk");
    let linked = |link: &str| NewItem {
        link: Some(url(link)),
        ..titled(
            "The vote",
            from("talk.example", excerpt(feed, &long("The end."))),
        )
    };
    let load = |id, at, title| t.loads_titled(id, at, title, "What happened.");
    let own = "https://talk.example/1";
    let id = t.created(linked(own));
    load(id, own, "The vote in full");
    t.store.set_saved(id, true).unwrap();
    let before = t.article(id);
    assert_eq!(
        before.metadata.title.as_ref().unwrap().value,
        "The vote in full"
    );
    t.save(linked(STORY));
    load(id, STORY, "A lie");
    let now = t.article(id);
    assert_eq!((now.metadata, now.blocks), (before.metadata, before.blocks));
}

/// A page that waits counts as loaded, and then the shown one may give its own title again.
#[test]
fn a_card_says_the_same_as_the_article_when_a_page_waits() {
    for is_saved in [false, true] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(titled("The vote", excerpt(feed, "What happened.")));
        let load = |text: &str| t.loads_titled(id, STORY, "The vote in full", text);
        load(&long("The end."));
        t.store.set_saved(id, is_saved).unwrap();
        t.save(titled("Another vote", excerpt(feed, "What happened.")));
        load("Please log in.");
        assert_eq!(t.waiting(id).unwrap().0, "Please log in.");
        let card = t.store.latest(9).unwrap().remove(0);
        let title = t.article(id).metadata.title.map(|title| title.value);
        assert_eq!(card.title, title, "{is_saved}");
    }
}

/// All of it is one transaction.
#[test]
fn an_error_while_texts_are_swapped_keeps_both() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, "Two lamps."));
    let before = (t.article(id), t.store.kept_versions(id).unwrap());
    for stop in [
        "BEFORE INSERT ON article_content",
        "BEFORE INSERT ON article_version",
        "BEFORE UPDATE OF title ON article",
    ] {
        let stop = format!("CREATE TRIGGER stop {stop} BEGIN SELECT RAISE(ABORT, 'full'); END");
        t.sql().execute_batch(&stop).unwrap();
        assert!(t.store.show_newest(id).is_err());
        assert!(t.store.set_saved(id, false).is_err());
        t.sql().execute_batch("DROP TRIGGER stop").unwrap();
        let now = (t.article(id), t.store.kept_versions(id).unwrap());
        assert_eq!(now, before, "{stop}");
    }
    t.store.show_newest(id).unwrap();
    assert_eq!(t.text(id), "Two lamps.");
}

#[test]
fn an_old_version_opens_whole() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let mut old = titled("The vote", entry(feed, "One lamp."));
    old.metadata.authors = sourced(vec!["Ana".into()], Origin::Feed);
    old.audio = episode("https://cdn.example/1.mp3", 60);
    let id = t.created(old);
    t.store.mark_read(id).unwrap();
    t.save(titled("Another vote", entry(feed, "Two lamps.")));
    let info = t.versions(id).remove(1);
    assert!(info.is_first && info.is_read && info.source == ContentSource::Feed);
    let version = t.store.version(id, info.id.unwrap()).unwrap();
    assert_eq!(plain_text(&version.blocks), "One lamp.");
    assert_eq!(version.metadata.title.unwrap().value, "The vote");
    assert_eq!(version.metadata.authors.unwrap().value, ["Ana"]);
    assert_eq!(version.link, Some(url(STORY)));
    assert_eq!((version.id, version.audio), (id, None));
    // A damaged one costs only itself.
    t.change("UPDATE article_version SET content = x'00'");
    assert_eq!(t.text(id), "Two lamps.");
    let answer = t.store.version(id, info.id.unwrap());
    is_not_found(answer);
}

/// A saved article keeps its page also when an update of the app counts words in another way.
#[test]
fn an_update_of_the_app_asks_for_no_saved_page_again() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(excerpt(feed, "What happened."));
    t.load(id, STORY, &long("The end."));
    t.store.set_saved(id, true).unwrap();
    let mut recounted = excerpt(feed, "What happened.");
    recounted.metadata.word_count += 1;
    t.save(recounted);
    assert!(!needs_page(&t.article(id)));
}

// Random histories

struct Random(u64);

impl Random {
    fn below(&mut self, most: u64) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % most) as usize
    }
}

/// One text of a feed in the model. Its length tells whether it is much shorter than another.
#[derive(Clone, Debug, PartialEq)]
struct Text {
    words: String,
    is_excerpt: bool,
}

/// The rules of the plan, written down a second time, for one article of one feed without a page.
struct Model {
    shown: Text,
    /// Newer ones, the oldest first.
    waiting: Vec<Text>,
    is_saved: bool,
    marked: BTreeSet<(String, &'static str)>,
}

impl Model {
    fn is_short(new: &Text, old: &Text) -> bool {
        let letters = |text: &Text| text.words.chars().filter(|c| c.is_alphanumeric()).count();
        letters(new) * 2 < letters(old)
    }

    fn comes(&mut self, new: Text) {
        if new.words == self.shown.words {
            self.waiting.clear();
            if !self.is_saved || !new.is_excerpt {
                self.shown.is_excerpt = new.is_excerpt;
            }
            return;
        }
        let is_short = Self::is_short(&new, &self.shown);
        let takes = match self.is_saved {
            true => self.shown.is_excerpt && !new.is_excerpt && !is_short,
            false => !is_short,
        };
        match takes {
            true => {
                self.shown = new;
                self.waiting.clear();
                self.mark_saved();
            }
            false => {
                self.waiting.retain(|one| one.words != new.words);
                self.waiting.push(new);
            }
        }
    }

    fn mark_saved(&mut self) {
        if self.is_saved {
            self.marked.insert((self.shown.words.clone(), "saved"));
        }
    }

    fn unsave(&mut self) {
        self.is_saved = false;
        for new in std::mem::take(&mut self.waiting) {
            self.comes(new);
        }
    }

    fn show_newest(&mut self) {
        if let Some(newest) = self.waiting.pop() {
            self.shown = newest;
            self.waiting.clear();
            self.mark_saved();
        }
    }
}

fn number(name: &str, usual: u64) -> u64 {
    std::env::var(name).map_or(usual, |number| number.parse().unwrap())
}

/// All that was read or saved is there, with its mark, in some article.
fn assert_nothing_lost(t: &TestStore, marked: &BTreeSet<(String, &'static str)>, log: &[String]) {
    let mut there = BTreeSet::new();
    let sql = t.sql();
    let mut rows = sql
        .prepare(
            "SELECT text, read_at IS NOT NULL, saved_at IS NOT NULL
             FROM article_content JOIN article_content_state USING (article_id, source)",
        )
        .unwrap();
    let rows = rows.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?))
    });
    let mut texts: Vec<(String, bool, bool)> = rows.unwrap().map(Result::unwrap).collect();
    let mut articles = sql.prepare("SELECT id FROM article").unwrap();
    let articles = articles.query_map([], |row| Ok(Uuid::from_bytes(row.get(0)?)));
    for id in articles.unwrap() {
        for one in t.store.kept_versions(id.unwrap()).unwrap() {
            texts.push((plain_text(&one.blocks), one.is_read, one.is_saved));
        }
    }
    for (text, is_read, is_saved) in texts {
        if is_read {
            there.insert((text.clone(), "read"));
        }
        if is_saved {
            there.insert((text, "saved"));
        }
    }
    let lost: Vec<_> = marked.difference(&there).collect();
    assert!(lost.is_empty(), "{lost:?}\n{}", log.join("\n"));
}

fn follow_the_rules(seeds: std::ops::Range<u64>) {
    for seed in seeds {
        let mut dice = Random(seed * 7_919 + 1);
        let t = TestStore::new();
        let feed = t.feed("news");
        let mut log = vec![format!("seed {seed}")];
        let tell = |text: &Text| NewItem {
            is_excerpt: text.is_excerpt,
            ..entry(feed, &text.words)
        };
        let new_text = |dice: &mut Random| Text {
            words: vec![
                format!("version {}", ["a", "b", "c", "d"][dice.below(4)]);
                [2, 3, 9][dice.below(3)]
            ]
            .join(" and "),
            is_excerpt: dice.below(3) == 0,
        };
        let first = new_text(&mut dice);
        let id = t.created(tell(&first));
        let mut model = Model {
            shown: first,
            waiting: vec![],
            is_saved: false,
            marked: BTreeSet::new(),
        };
        for _ in 0..14 {
            match dice.below(10) {
                0..5 => {
                    let text = new_text(&mut dice);
                    log.push(format!("{text:?}"));
                    let is_new =
                        !matches!(t.store.save_item(tell(&text)).unwrap(), Saved::Unchanged(_));
                    if is_new {
                        model.comes(text);
                    }
                }
                5 => {
                    log.push("read".into());
                    t.store.mark_read(id).unwrap();
                    model.marked.insert((model.shown.words.clone(), "read"));
                }
                6 | 7 => {
                    log.push("save".into());
                    t.store.set_saved(id, true).unwrap();
                    model.is_saved = true;
                    model.mark_saved();
                }
                8 => {
                    log.push("unsave".into());
                    t.store.set_saved(id, false).unwrap();
                    if model.is_saved {
                        model.unsave();
                    }
                }
                _ => {
                    log.push("show newest".into());
                    t.store.show_newest(id).unwrap();
                    model.show_newest();
                }
            }
            let what = log.join("\n");
            assert_eq!(t.text(id), model.shown.words, "{what}");
            let why = if model.is_saved {
                Why::Saved
            } else {
                Why::Short
            };
            let waiting = model.waiting.last().map(|one| (one.words.clone(), why));
            assert_eq!(t.waiting(id), waiting, "{what}");
            assert_nothing_lost(&t, &model.marked, &log);
        }
    }
}

/// In four parts, so that they run beside each other.
#[test]
fn random_histories_follow_the_rules_1() {
    follow_the_rules(0..number("HISTORIES", 30));
}

#[test]
fn random_histories_follow_the_rules_2() {
    follow_the_rules(10_000..10_000 + number("HISTORIES", 30));
}

#[test]
fn random_histories_follow_the_rules_3() {
    follow_the_rules(20_000..20_000 + number("HISTORIES", 30));
}

#[test]
fn random_histories_follow_the_rules_4() {
    follow_the_rules(30_000..30_000 + number("HISTORIES", 30));
}

/// Two feeds, which are one story at times, with pages, new owners and errors in the middle.
fn lose_nothing(seeds: std::ops::Range<u64>) {
    for seed in seeds {
        let mut dice = Random(seed * 104_729 + 1);
        let t = TestStore::new();
        let feeds = [("news", t.feed("news")), ("talk", t.feed("talk"))];
        let mut log = vec![format!("seed {seed}")];
        let mut marked = BTreeSet::new();
        // How many buyers the address of each feed had. Its texts tell whose they are.
        let mut buyers = [0, 0];
        for step in 0..22 {
            let cards = t.store.latest(9).unwrap();
            let card = cards
                .get(dice.below(2))
                .or(cards.first())
                .map(|card| card.id);
            let saved = cards.iter().filter(|card| card.saved);
            let before: Vec<_> = saved.map(|card| t.article(card.id)).collect();
            let event = dice.below(14);
            let is_full = dice.below(6) == 0;
            if is_full {
                let stop = "CREATE TRIGGER stop BEFORE UPDATE OF title ON article
                    BEGIN SELECT RAISE(ABORT, 'full'); END";
                t.sql().execute_batch(stop).unwrap();
            }
            log.push(format!("{step}: {event} {card:?} full {is_full}"));
            let mut result = Ok(());
            match (event, card) {
                (0..6, _) | (_, None) => {
                    let which = dice.below(2);
                    let (name, feed) = feeds[which];
                    let own = format!("https://{name}.example/own");
                    let link = [STORY, STORY, &own][dice.below(3)];
                    let text = format!("{name} {} says {step}. ", buyers[which]);
                    let text = text.repeat([1, 2, 9][dice.below(3)]);
                    log.push(format!("    {link} {text}"));
                    let item = NewItem {
                        link: Some(url(link)),
                        is_excerpt: dice.below(3) == 0,
                        ..from(&format!("{name}.example"), entry(feed, text.trim()))
                    };
                    result = t.store.save_item(item).map(drop);
                }
                (6 | 7, Some(id)) => {
                    let article = t.article(id);
                    if let Some(link) = &article.entry_link {
                        let at =
                            [link.as_str(), link.as_str(), "https://login.example/"][dice.below(3)];
                        let text =
                            format!("page of {at} at {step}. ").repeat([1, 5, 12][dice.below(3)]);
                        log.push(format!("    {text}"));
                        let page = NewPage {
                            final_url: url(at),
                            blocks: paragraph(text.trim().into()),
                            text: text.trim().into(),
                            metadata: Metadata {
                                word_count: 500,
                                ..Metadata::default()
                            },
                            ..common::page(article.feed_version)
                        };
                        result = t.store.save_page(id, page).map(drop);
                    }
                }
                (8, Some(id)) => result = t.store.mark_read(id),
                (9 | 10, Some(id)) => result = t.store.set_saved(id, true),
                (11, Some(id)) => result = t.store.set_saved(id, false),
                (12, Some(id)) => result = t.store.show_newest(id),
                (_, Some(_)) if !is_full => {
                    let which = dice.below(2);
                    buyers[which] += 1;
                    t.get_new_owner(feeds[which].1);
                }
                _ => {}
            }
            if is_full {
                t.sql().execute_batch("DROP TRIGGER stop").unwrap();
            }
            while t.store.catch_up(9).unwrap() {}
            if let (Ok(()), Some(id), 8..=10) = (&result, card, event) {
                let mark = if event == 8 { "read" } else { "saved" };
                marked.insert((t.text(id), mark));
            }
            let what = log.join("\n");
            for card in t.store.latest(9).unwrap() {
                let article = t.article(card.id);
                // Opening each version finds it, and all are of the site of what is shown.
                let shown = plain_text(&article.blocks);
                let site = |text: &str| {
                    let sites = ["news", "talk", "login"];
                    let is_of = |site: &&str| {
                        text.starts_with(*site)
                            || text.starts_with(&format!("page of https://{site}"))
                    };
                    sites.into_iter().find(is_of).unwrap()
                };
                let owner = |text: &str| {
                    let (who, _) = text.split_once(" says ")?;
                    Some(who.to_owned())
                };
                for info in t.versions(card.id) {
                    if let Some(version) = info.id {
                        let version = t.store.version(card.id, version).unwrap();
                        let text = plain_text(&version.blocks);
                        assert_eq!(site(&text), site(&shown), "{what}\n{text}\n{shown}");
                        if let (Some(one), Some(other)) = (owner(&text), owner(&shown)) {
                            assert_eq!(one, other, "{what}");
                        }
                    }
                }
                let (count, listed) = (article.history.count, t.versions(card.id).len());
                assert_eq!(count, listed, "{what}");
                let before = before.iter().find(|before| before.id == card.id);
                let Some(before) = before.filter(|_| article.saved && event != 12) else {
                    continue;
                };
                // A whole text of a saved article stays, unless its story goes to the site itself.
                let old = plain_text(&before.blocks);
                let is_given_to_site = before.sources.len() != article.sources.len();
                let is_login = |text: &str| text.starts_with("page of https://login");
                assert!(!is_login(&shown) || is_login(&old), "{what}\n{old}");
                if !before.is_excerpt && old != shown && !is_given_to_site && event < 8 {
                    let is_first_page = shown.starts_with("page") && !old.starts_with("page");
                    assert!(is_first_page, "{what}\n{old}\nbecame\n{shown}");
                }
            }
            assert_nothing_lost(&t, &marked, &log);
        }
    }
}

#[test]
fn random_stories_lose_nothing_1() {
    lose_nothing(0..number("HISTORIES", 30));
}

#[test]
fn random_stories_lose_nothing_2() {
    lose_nothing(10_000..10_000 + number("HISTORIES", 30));
}

#[test]
fn random_stories_lose_nothing_3() {
    lose_nothing(20_000..20_000 + number("HISTORIES", 30));
}

#[test]
fn random_stories_lose_nothing_4() {
    lose_nothing(30_000..30_000 + number("HISTORIES", 30));
}

/// Both read all versions of one article at most, whatever the others have.
#[test]
fn a_list_reads_no_versions() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.save(entry(feed, "Two lamps."));
    let card = t.store.latest(9).unwrap();
    // It could not be read.
    t.change("UPDATE article_version SET seen_at = 'damaged', last_seen_at = 'damaged'");
    assert_eq!(t.store.latest(9).unwrap(), card);
    assert_eq!(t.text(id), "Two lamps.");
}

/// Each buyer of the address is somebody else, however many there were.
#[test]
fn the_text_of_a_buyer_stays_out_of_sight_when_the_address_is_sold_again() {
    for is_saved in [false, true] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(entry(feed, "One lamp."));
        t.save(entry(feed, "Two lamps."));
        t.store.set_saved(id, true).unwrap();
        for buyer in ["A lie.", "A second lie.", "A third lie."] {
            t.get_new_owner(feed);
            assert_eq!(t.history(id), ["*Two lamps.", "One lamp."]);
            t.save(entry(feed, buyer));
            assert_eq!(t.history(id), ["*Two lamps.", "One lamp."]);
            assert_eq!(t.waiting(id), None);
        }
        t.store.show_newest(id).unwrap();
        t.store.set_saved(id, is_saved).unwrap();
        assert_eq!(t.history(id), ["*Two lamps.", "One lamp."]);
    }
}

/// Of an article that nobody saved, the texts of the one who wrote what is shown.
#[test]
fn a_history_has_the_texts_of_one_buyer() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.get_new_owner(feed);
    t.save(entry(feed, "A lie."));
    t.save(entry(feed, "Another lie."));
    t.get_new_owner(feed);
    assert_eq!(t.history(id), ["*Another lie.", "A lie."]);
    t.save(entry(feed, "The words of a third."));
    assert_eq!(t.history(id), ["*The words of a third."]);
}

/// The replacement notes one more buyer, also after its Undo. The one from before still counts.
#[test]
fn a_replacement_that_is_undone_forgets_no_earlier_buyer() {
    for undoes in [false, true] {
        let t = TestStore::new();
        let (feed, dead) = (t.feed("news"), t.feed("dead"));
        let id = t.created(entry(feed, "One lamp."));
        t.store.set_saved(id, true).unwrap();
        t.get_new_owner(feed);
        t.save(entry(feed, "A lie."));
        t.stop(feed, Timestamp::now());
        t.stop(dead, Timestamp::now());
        let address = t.store.feed(feed).unwrap().unwrap().url;
        let replaced = t.store.replace_feed(dead, &address, "News", None).unwrap();
        assert_eq!(t.history(id), ["*One lamp."]);
        if undoes {
            t.store.undo_replacement(&replaced).unwrap();
            assert_eq!(t.history(id), ["*One lamp."]);
        }
        t.store.set_saved(id, false).unwrap();
        assert_eq!(t.text(id), "One lamp.");
    }
}

/// Nobody was asked whether the feed is still the same, so what came while the replacement stood stays out of the
/// history.
#[test]
fn a_buyer_stays_when_the_replacement_is_undone() {
    let t = TestStore::new();
    let (feed, dead) = (t.feed("news"), t.feed("dead"));
    let id = t.created(entry(feed, "One lamp."));
    t.store.set_saved(id, true).unwrap();
    t.stop(feed, Timestamp::now());
    t.stop(dead, Timestamp::now());
    let address = t.store.feed(feed).unwrap().unwrap().url;
    let replaced = t.store.replace_feed(dead, &address, "News", None).unwrap();
    t.save(entry(feed, "Two lamps."));
    for undoes in [false, true] {
        if undoes {
            t.store.undo_replacement(&replaced).unwrap();
        }
        assert_eq!(t.waiting(id), None, "{undoes}");
        assert_eq!(t.history(id), ["*One lamp."], "{undoes}");
    }
}

/// Such a library knows only the last buyer. There may have been others before, so nothing from then is said to
/// be of one owner.
#[test]
fn a_library_from_before_015_shows_no_text_of_a_buyer() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    let unsold = t.feed("unsold");
    let honest = |text: &str| {
        from(
            "unsold.example",
            NewItem {
                link: Some(url("https://unsold.example/1")),
                ..entry(unsold, text)
            },
        )
    };
    let quiet = t.created(honest("One tree."));
    t.save(honest("Two trees."));
    t.store.set_saved(id, true).unwrap();
    t.get_new_owner(feed);
    t.save(entry(feed, "A lie."));
    t.get_new_owner(feed);
    t.sql().execute_batch(common::BACK_TO_VERSION_14).unwrap();
    let t = t.copy();
    assert_eq!(t.history(id), ["*One lamp."]);
    assert_eq!(t.waiting(id), None);
    assert_eq!(t.history(quiet), ["*Two trees.", "One tree."]);
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), "One lamp.");
    // From here on it is known.
    t.save(entry(feed, "The words of a third."));
    t.save(entry(feed, "More words of a third."));
    let words = ["*More words of a third.", "The words of a third."];
    assert_eq!(t.history(id), words);
}

const LOGIN: &str = "Please log in or subscribe to go on reading this story and all others.";

/// The site sends the app to a login on another host.
#[test]
fn a_first_page_from_another_host_never_takes_the_place_of_a_saved_text() {
    let short = "What happened, in a few words of the story.";
    for (text, is_excerpt) in [(long("The end."), false), (short.into(), true)] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let item = |text: &str| NewItem {
            is_excerpt,
            ..entry(feed, text)
        };
        let id = t.created(item(&text));
        t.store.set_saved(id, true).unwrap();
        t.store.set_feed_full_page(feed, true).unwrap();
        for at in ["https://login.example/in", "https://login.news.example/in"] {
            assert!(!t.loads(id, at, LOGIN));
            assert!(!t.loads(id, at, &long("Another story.")));
            assert_eq!(t.text(id), text);
            assert_eq!(t.waiting(id), None);
            // The page of the story is still to come.
            assert!(needs_page(&t.article(id)));
        }
        // The real one is what the user waits for, and has all that a whole text has.
        let page = format!("{text} The page says more.");
        assert!(t.loads(id, STORY, &page));
        assert_eq!(t.text(id), page);
    }
}

/// The same for a page that is stored and not shown.
#[test]
fn a_page_that_nobody_sees_opens_no_way_for_another_host() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(excerpt(feed, "What happened, in a few words of the story."));
    let mut page = common::page(t.article(id).feed_version);
    page.final_url = url("https://login.example/in");
    page.metadata.word_count = 2;
    page.blocks = paragraph("Log in.".into());
    page.text = "Log in.".into();
    t.store.save_page(id, page).unwrap();
    let text = t.text(id);
    assert_eq!(text, "What happened, in a few words of the story.");
    t.store.set_saved(id, true).unwrap();
    assert!(!t.loads(id, "https://login.example/in", LOGIN));
    assert_eq!(t.text(id), text);
}

/// A page on another host is right when the entry links to that host, or the feed answers from there by now.
#[test]
fn the_page_that_a_saved_excerpt_waits_for_may_be_on_another_host() {
    let cases = [
        (
            "link blog",
            "talk.example",
            "https://news.example/story",
            false,
        ),
        (
            "with www",
            "news.example",
            "https://www.news.example/story",
            false,
        ),
        (
            "moved blog",
            "news.example",
            "https://new-home.example/story",
            true,
        ),
    ];
    for (name, site, at, has_moved) in cases {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(from(site, excerpt(feed, "What happened, in a few words.")));
        t.store.set_saved(id, true).unwrap();
        if has_moved {
            assert!(!t.loads(id, at, &long("The end.")), "{name}");
            t.moved(feed);
        }
        assert!(t.loads(id, at, &long("The end.")), "{name}");
        assert_eq!(t.text(id), long("The end."), "{name}");
    }
}

/// A whole text completes a saved excerpt only when the same people on the same host wrote both.
#[test]
fn a_whole_text_of_somebody_else_completes_no_saved_excerpt() {
    for (host, is_sold) in [("news.example", true), ("other.example", false)] {
        let t = TestStore::new();
        let feed = t.feed("news");
        let id = t.created(excerpt(feed, "What happened."));
        t.store.set_saved(id, true).unwrap();
        if is_sold {
            t.get_new_owner(feed);
        }
        t.save(from(host, entry(feed, &long("A whole lie."))));
        assert_eq!(t.text(id), "What happened.", "{is_sold}");
        assert!(t.article(id).is_excerpt, "{is_sold}");
    }
}

/// A buyer cannot make the saved text his own by repeating it.
#[test]
fn a_buyer_who_repeats_the_saved_text_changes_nothing() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.set_saved(id, true).unwrap();
    t.get_new_owner(feed);
    for text in ["A lie.", "One lamp.", "Another lie."] {
        t.save(entry(feed, text));
        assert_eq!(t.waiting(id), None);
        assert_eq!(t.history(id), ["*One lamp."]);
    }
    t.store.set_saved(id, false).unwrap();
    assert_eq!(t.text(id), "One lamp.");
}

/// The saved excerpt and its page belong together, also when the entry was edited before the page came.
#[test]
fn a_page_that_completes_a_saved_excerpt_belongs_to_it() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(titled("The vote", excerpt(feed, "What happened.")));
    t.store.set_saved(id, true).unwrap();
    t.save(titled(
        "The vote, corrected",
        excerpt(feed, "What happened, corrected."),
    ));
    t.load(id, STORY, &long("The end."));
    let rows = "SELECT count(DISTINCT feed_version) FROM article_content WHERE article_id = ?1";
    let versions: u32 = t
        .sql()
        .query_row(rows, [id.as_bytes()], |row| row.get(0))
        .unwrap();
    assert_eq!(versions, 1);
    assert_eq!(t.text(id), long("The end."));
}

/// The entry links to the story, so its page comes. What the blog said about it stands below, as it was saved.
#[test]
fn the_saved_words_of_a_link_blog_stay_below_the_page_that_they_link_to() {
    let t = TestStore::new();
    let feed = t.feed("talk");
    let words =
        "The council voted for the wrong harbour, and everybody at the pier knows why it did that.";
    let of_blog = |text: &str| from("talk.example", entry(feed, text));
    let id = t.created(of_blog(words));
    t.store.set_saved(id, true).unwrap();
    assert!(!t.loads(id, "https://login.example/in", LOGIN));
    assert_eq!(t.text(id), words);
    assert!(t.loads(id, STORY, &long("The end.")));
    t.save(of_blog(
        "The council was right after all, and nobody at the pier has said a word since then.",
    ));
    assert_eq!(t.text(id), long("The end."));
    let comment = t.article(id).comment.unwrap();
    assert_eq!(plain_text(&comment.blocks), words);
}

/// A blog that moved can complete an excerpt, but its page takes the place of no whole text.
#[test]
fn a_whole_saved_text_stays_when_its_blog_moved() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, &long("The end.")));
    t.store.set_saved(id, true).unwrap();
    t.moved(feed);
    let page = format!("{} And more.", long("The end."));
    assert!(!t.loads(id, "https://new-home.example/story", &page));
    assert_eq!(t.text(id), long("The end."));
}

/// Saved from the list, so nobody read it.
#[test]
fn what_changed_is_told_from_the_text_that_was_saved() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.set_saved(id, true).unwrap();
    for text in ["Two lamps.", "Three lamps."] {
        t.save(entry(feed, text));
    }
    t.store.set_saved(id, false).unwrap();
    let compared = || {
        let version = t.article(id).history.compare_with.unwrap();
        t.store
            .version(id, version)
            .map(|one| plain_text(&one.blocks))
    };
    assert_eq!(t.text(id), "Three lamps.");
    assert_eq!(compared().unwrap(), "One lamp.");
    // What was read later is known better.
    t.store.mark_read(id).unwrap();
    t.save(entry(feed, "Four lamps."));
    assert_eq!(compared().unwrap(), "Three lamps.");
}

/// A short link says nothing about where it leads, but the page has the title of the entry.
#[test]
fn a_saved_excerpt_gets_the_page_behind_a_short_link() {
    let page = long("The end.");
    let t = TestStore::new();
    let feed = t.feed("talk");
    let id = t.created(NewItem {
        link: Some(url("https://short.example/1")),
        ..titled(
            "The vote",
            from("talk.example", excerpt(feed, "What happened.")),
        )
    });
    t.store.set_saved(id, true).unwrap();
    assert!(!t.loads_titled(id, STORY, "Log in", &page));
    assert_eq!(t.text(id), "What happened.");
    assert!(t.loads_titled(id, STORY, "The  Vote", &page));
    assert_eq!(t.text(id), long("The end."));
    // The page of the story's own site does not come from another one, whatever its title is.
    let id = t.created(NewItem {
        item_key: "own".into(),
        link: Some(url("https://talk.example/own")),
        ..titled(
            "The boat",
            from("talk.example", entry(feed, &long("A boat."))),
        )
    });
    t.store.set_saved(id, true).unwrap();
    assert!(!t.loads_titled(id, STORY, "The boat", &page));
    assert_eq!(t.text(id), long("A boat."));
}

/// Sites write the title of an entry in their own way. A login has more in it than the name of the site.
#[test]
fn a_short_link_leads_to_a_page_with_nearly_the_title_of_the_entry() {
    let cases = [
        (
            "It\u{2019}s 5 o\u{2019}clock: the \u{201c}vote\u{201d}",
            true,
            true,
        ),
        ("It's 5 o'clock: the \"vote\" | The Newspaper", true, true),
        ("The Newspaper - It's 5 o'clock: the \"vote\"", true, true),
        (
            "It's 5 o'clock: the \"vote\" | Another Newspaper",
            true,
            false,
        ),
        ("Log in | It's 5 o'clock: the \"vote\"", true, false),
        ("Log in to read the vote | The Newspaper", true, false),
        ("The Newspaper", true, false),
        // More than words of its own is at stake.
        ("It's 5 o'clock: the \"vote\" | The Newspaper", false, false),
    ];
    for (title, is_excerpt, comes) in cases {
        let t = TestStore::new();
        let item = NewItem {
            link: Some(url("https://short.example/1")),
            is_excerpt,
            ..entry(t.feed("talk"), &long("The words of the blog."))
        };
        let id = t.created(titled(
            "It's 5 o'clock: the \"vote\"",
            from("talk.example", item),
        ));
        t.store.set_saved(id, true).unwrap();
        let mut page = common::page(t.article(id).feed_version);
        page.final_url = url(STORY);
        page.metadata.title = sourced(title.into(), Origin::Meta);
        page.metadata.site_name = sourced("The Newspaper".into(), Origin::Meta);
        page.blocks = paragraph(long("The end."));
        page.text = long("The end.");
        let came = t.store.save_page(id, page).unwrap();
        assert_eq!(came, comes, "{title} {is_excerpt}");
    }
}

/// An entry without letters in its title is like no page.
#[test]
fn a_title_of_signs_is_that_of_no_page() {
    let t = TestStore::new();
    let item = NewItem {
        link: Some(url("https://short.example/1")),
        ..titled(
            "???",
            from("talk.example", excerpt(t.feed("talk"), "What happened.")),
        )
    };
    let id = t.created(item);
    t.store.set_saved(id, true).unwrap();
    assert!(!t.loads_titled(id, STORY, "!!!", LOGIN));
}

/// While two feeds have the story, a page from elsewhere is hidden. It stays so when one of them leaves.
#[test]
fn a_hidden_page_does_not_come_to_the_front_of_a_saved_story() {
    let t = TestStore::new();
    let (news, talk) = (t.feed("news"), t.feed("talk"));
    let of_talk = |link: &str| NewItem {
        link: Some(url(link)),
        ..from("talk.example", entry(talk, "Look at this."))
    };
    let id = t.created(entry(news, &long("The end.")));
    t.load(id, "https://login.example/in", LOGIN);
    t.save(of_talk(STORY));
    assert_eq!(t.text(id), long("The end."));
    t.store.set_saved(id, true).unwrap();
    t.save(of_talk("https://talk.example/own"));
    assert_eq!(t.text(id), long("The end."));
    assert!(t.article(id).saved);
    // Whoever read it finds it again.
    let kept = t.store.kept_versions(id).unwrap();
    assert!(kept.iter().any(|one| plain_text(&one.blocks) == LOGIN));
}

/// It is a fact about that text. The article itself was opened for another one, or never.
#[test]
fn a_version_that_was_opened_is_read() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    for text in ["Two lamps.", "Three lamps.", "Four lamps."] {
        t.save(entry(feed, text));
    }
    let version = |text: &str| {
        let kept = t.store.kept_versions(id).unwrap();
        let found = kept.iter().find(|one| plain_text(&one.blocks) == text);
        found.unwrap().id
    };
    let read = || {
        let read = t.versions(id).into_iter().filter(|one| one.is_read);
        read.map(|one| one.id).collect::<Vec<_>>()
    };
    let (two, three) = (version("Two lamps."), version("Three lamps."));
    assert_eq!(t.article(id).history.compare_with, Some(three));
    t.store.mark_version_read(id, two).unwrap();
    assert_eq!(read(), [Some(two)]);
    assert_eq!(t.article(id).history.compare_with, Some(two));
    assert!(!t.store.latest(9).unwrap()[0].read);
    // The last one that was read, and twice is no error.
    t.store.mark_version_read(id, three).unwrap();
    t.store.mark_version_read(id, two).unwrap();
    assert_eq!(read(), [Some(three), Some(two)]);
    assert_eq!(t.article(id).history.compare_with, Some(two));

    // Only what `version` gives.
    let other = t.created(NewItem {
        link: None,
        ..item(feed, "other")
    });
    is_not_found(t.store.mark_version_read(other, two));
    is_not_found(t.store.mark_version_read(id, Uuid::now_v7()));
    is_not_found(t.store.mark_version_read(Uuid::now_v7(), two));
}

#[test]
fn a_version_that_was_read_keeps_what_was_saved() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.store.set_saved(id, true).unwrap();
    t.save(entry(feed, "Two lamps."));
    t.store.show_newest(id).unwrap();
    let version = t.versions(id).into_iter().find_map(|one| one.id).unwrap();
    t.store.mark_version_read(id, version).unwrap();
    let old = t.versions(id).pop().unwrap();
    assert!(old.id == Some(version) && old.is_read && old.is_saved);
}

/// The reader shows a page under the title of its feed when that is the better one. Between two texts of the
/// page, that is no change.
#[test]
fn texts_are_compared_with_the_titles_of_their_own_source() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(titled("The vote", excerpt(feed, "The council voted.")));
    let load = |text: &str| {
        let version = t.article(id).feed_version;
        let mut page = NewPage {
            final_url: url(STORY),
            blocks: paragraph(text.into()),
            text: text.into(),
            ..common::page(version)
        };
        page.metadata.title = sourced("The vote | News".into(), Origin::Markup);
        t.store.save_page(id, page).unwrap();
    };
    load(&long("Nine to four."));
    t.save(titled(
        "The vote",
        excerpt(feed, "The council voted again."),
    ));
    load(&long("Nine to five."));
    assert_eq!(t.article(id).metadata.title.unwrap().value, "The vote");
    let old = t.article(id).history.compare_with;
    let [old, new] = t.store.texts_to_compare(id, [old, None]).unwrap();
    assert_eq!(old.title.as_deref(), Some("The vote | News"));
    assert_eq!(old.title, new.title);
    assert_eq!(plain_text(&old.blocks), long("Nine to four."));
    assert_eq!(plain_text(&new.blocks), long("Nine to five."));
}

#[test]
fn only_texts_of_the_history_are_compared() {
    let t = TestStore::new();
    let feed = t.feed("news");
    let id = t.created(entry(feed, "One lamp."));
    t.save(entry(feed, "Two lamps."));
    let other = t.created(NewItem {
        link: None,
        ..item(feed, "other")
    });
    let version = t.article(id).history.compare_with;
    assert!(t.store.texts_to_compare(id, [version, None]).is_ok());
    is_not_found(t.store.texts_to_compare(other, [version, None]));
    is_not_found(t.store.texts_to_compare(id, [None, Some(Uuid::now_v7())]));
    is_not_found(t.store.texts_to_compare(Uuid::now_v7(), [None, None]));
}
