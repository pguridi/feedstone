//! What the library knows about the feeds of the catalogue.

use std::collections::HashSet;
use std::time::Duration;

use crate::common::{TestStore, catalogue_feed, url};
use feedstone_core::catalogue::{CatalogueFeed, checked, feeds, of_site};
use feedstone_core::store::{Mark, NewFeed, Outline};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

fn lwn() -> &'static CatalogueFeed {
    catalogue_feed("lwn")
}

/// After the last check of the catalogue, or before it.
fn from_check(seconds: i64) -> Timestamp {
    checked() + SignedDuration::from_secs(seconds)
}

impl TestStore {
    pub fn follow_link(&self, link: &str) -> Uuid {
        self.store.add_feed(&url(link), "A feed", None).unwrap()
    }

    pub fn mark(&self, feed: &CatalogueFeed) -> Option<Mark> {
        let marks = self.store.catalogue_marks().unwrap();
        marks.get(feed.id.as_str()).copied()
    }
}

#[test]
fn nothing_is_marked_in_an_empty_library() {
    assert!(TestStore::new().store.catalogue_marks().unwrap().is_empty());
}

#[test]
fn another_spelling_is_still_followed() {
    assert_eq!(lwn().url.as_str(), "https://lwn.net/headlines/rss");
    for link in [
        "https://lwn.net/headlines/rss",
        "http://lwn.net/headlines/rss",
        "https://www.lwn.net/headlines/rss",
        "https://lwn.net/headlines/rss/",
        "https://lwn.net/headlines/rss?utm_source=app#top",
    ] {
        let t = TestStore::new();
        let feed = t.follow_link(link);
        assert_eq!(t.mark(lwn()), Some(Mark::Followed(feed)), "{link}");
    }
    for link in [
        "https://lwn.net/headlines/newrss",
        "https://lwn.net/headlines/rss?page=2",
        "https://lwn.net.evil.example/headlines/rss",
        "https://evil.example/lwn.net/headlines/rss",
    ] {
        let t = TestStore::new();
        t.follow_link(link);
        assert!(!matches!(t.mark(lwn()), Some(Mark::Followed(_))), "{link}");
    }
}

#[test]
fn a_feed_that_answers_from_another_spelling_is_still_followed() {
    let t = TestStore::new();
    let feed = t.follow_link(lwn().url.as_str());
    let answered = url("https://lwn.net/headlines/rss/");
    assert_eq!(t.store.settle_address(feed, &answered).unwrap(), feed);
    assert_eq!(t.store.feed(feed).unwrap().unwrap().url, answered);
    assert_eq!(t.mark(lwn()), Some(Mark::Followed(feed)));
}

/// xataka.com names no feed, so whoever pastes it gets `/index.xml`, which leads to the feed of the
/// catalogue.
#[test]
fn a_feed_followed_through_another_address_of_its_site_is_followed() {
    let xataka = catalogue_feed("xataka");
    for link in [
        "https://www.xataka.com/index.xml",
        "http://xataka.com/index.xml/",
    ] {
        let t = TestStore::new();
        let feed = t.follow_link(link);
        assert_eq!(t.mark(xataka), Some(Mark::Followed(feed)), "{link}");
        t.store.remove_feed(feed).unwrap();
        assert_eq!(t.mark(xataka), None, "{link}");
    }
}

/// What a feed says about itself, its title and its site, makes it none of the catalogue. Nor does the
/// site: it can have sections, languages, podcasts and comments.
#[test]
fn a_feed_that_calls_itself_one_of_the_catalogue_is_not_followed_as_that() {
    let xataka = catalogue_feed("xataka");
    for link in [
        "https://evil.example/index.xml",
        "https://www.xataka.com.evil.example/index.xml",
        "https://evil.example/www.xataka.com/index.xml",
        "https://evil.example/?https://www.xataka.com/index.xml",
        "https://www.xataka.com@evil.example/index.xml",
        "https://www.xataka.com:8443/index.xml",
        "https://www.xataka.com/index.xml?tag=moviles",
        "https://www.xataka.com/INDEX.xml",
        "https://www.xataka.com/tag/moviles/index.xml",
        "https://www.xataka.com/comments/index.xml",
    ] {
        let t = TestStore::new();
        let site = Some(&xataka.site);
        t.store.add_feed(&url(link), &xataka.title, site).unwrap();
        assert_eq!(t.mark(xataka), None, "{link}");
    }
}

/// The other address can die while that of the catalogue works.
#[test]
fn another_address_that_stopped_says_nothing_about_the_feed() {
    let xataka = catalogue_feed("xataka");
    let t = TestStore::new();
    let feed = t.follow_link("https://www.xataka.com/index.xml");
    t.stop(feed, from_check(1));
    assert_eq!(t.mark(xataka), None);
    assert_eq!(t.store.replacement(feed).unwrap(), Some(xataka));
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.mark(xataka), None);
}

#[test]
fn an_unfollowed_feed_is_offered_again() {
    let t = TestStore::new();
    let feed = t.follow_link(lwn().url.as_str());
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.mark(lwn()), None);
    t.store.restore_feed(feed).unwrap();
    assert_eq!(t.mark(lwn()), Some(Mark::Followed(feed)));
}

#[test]
fn a_feed_that_stopped_here_is_hidden_until_a_newer_check() {
    let t = TestStore::new();
    let feed = t.follow_link("http://lwn.net/headlines/rss/");
    t.store.remove_feed(feed).unwrap();
    t.stop(feed, from_check(1));
    assert_eq!(t.mark(lwn()), Some(Mark::Hidden));
    // The check of the project was later, and there it worked.
    t.stop(feed, from_check(-1));
    assert_eq!(t.mark(lwn()), None);
}

/// The screen of the feeds says that it stopped. Here it would only be missing.
#[test]
fn a_followed_feed_that_stopped_is_still_followed() {
    let t = TestStore::new();
    let feed = t.follow_link(lwn().url.as_str());
    t.stop(feed, from_check(1));
    assert_eq!(t.mark(lwn()), Some(Mark::Followed(feed)));
}

/// After a merge or a swap, a removed row can have another spelling of the same address.
#[test]
fn a_followed_feed_wins_over_a_removed_one_that_stopped() {
    let links = [
        "http://lwn.net/headlines/rss",
        "https://lwn.net/headlines/rss",
    ];
    // Whichever of the two is older.
    for (removed, kept) in [(0, 1), (1, 0)] {
        let t = TestStore::new();
        let ids = links.map(|link| t.follow_link(link));
        t.store.remove_feed(ids[removed]).unwrap();
        t.stop(ids[removed], from_check(1));
        assert_eq!(t.mark(lwn()), Some(Mark::Followed(ids[kept])));
    }
}

#[test]
fn another_feed_of_a_site_stands_for_it() {
    let t = TestStore::new();
    let section = t.follow_link("https://lwn.net/security/feed?token=SECRET");
    assert_eq!(t.mark(lwn()), Some(Mark::SameSite(section)));
    // Then the site is there already.
    let feed = t.follow_link(lwn().url.as_str());
    assert_eq!(t.mark(lwn()), Some(Mark::Followed(feed)));
    t.store.remove_feed(feed).unwrap();
    t.stop(feed, from_check(1));
    assert_eq!(t.mark(lwn()), Some(Mark::Hidden));
    t.store.remove_feed(section).unwrap();
    t.stop(feed, from_check(-1));
    assert_eq!(t.mark(lwn()), None);
}

/// Many feeds are on another host than their site.
#[test]
fn a_feed_belongs_to_the_site_that_it_names() {
    let t = TestStore::new();
    let site = url("https://www.lwn.net/Security/");
    let link = url("https://feeds.example/lwn-security");
    let feed = t.store.add_feed(&link, "Security", Some(&site)).unwrap();
    assert_eq!(t.mark(lwn()), Some(Mark::SameSite(feed)));
}

/// Nobody knows which of its feeds a section is like. The first one is often the main news, which would
/// give somebody who reads about music suggestions on politics.
#[test]
fn a_feed_of_a_site_with_many_subjects_stands_for_none() {
    for (link, site) in [
        (
            "https://www.xataka.com/tag/moviles/rss2.xml",
            "https://www.xataka.com/",
        ),
        (
            "https://www.theguardian.com/music/rss",
            "https://www.theguardian.com/music",
        ),
        (
            "https://feeds.npr.org/510306/podcast.xml",
            "https://www.npr.org/podcasts/510306/",
        ),
    ] {
        assert!(of_site(&url(site)).len() > 1, "{site}");
        let t = TestStore::new();
        t.store
            .add_feed(&url(link), "Section", Some(&url(site)))
            .unwrap();
        assert!(t.store.catalogue_marks().unwrap().is_empty(), "{link}");
    }
}

/// The last one worked, so the old one says nothing about the feed.
#[test]
fn a_removed_feed_that_did_not_stop_hides_nothing() {
    let links = [
        "http://lwn.net/headlines/rss",
        "https://lwn.net/headlines/rss",
    ];
    for (stopped, worked) in [(0, 1), (1, 0)] {
        let t = TestStore::new();
        let ids = links.map(|link| t.follow_link(link));
        for id in ids {
            t.store.remove_feed(id).unwrap();
        }
        t.stop(ids[stopped], from_check(1));
        assert_eq!(t.mark(lwn()), None);
        t.stop(ids[worked], from_check(1));
        assert_eq!(t.mark(lwn()), Some(Mark::Hidden));
    }
}

/// Another version of the app or a broken disk can leave anything there.
#[test]
fn a_damaged_feed_does_not_hide_the_others() {
    let t = TestStore::new();
    let feed = t.follow_link(lwn().url.as_str());
    let xataka = catalogue_feed("xataka");
    let other = t.follow_link(xataka.url.as_str());
    t.stop(feed, from_check(1));
    t.change("UPDATE fetch_state SET stopped_at = 'soon'");
    t.change("UPDATE feed SET site = 'nonsense'");
    assert_eq!(t.mark(lwn()), Some(Mark::Followed(feed)));
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.mark(lwn()), None);
    t.change("UPDATE feed SET url = 'nonsense' WHERE url LIKE '%lwn.net%'");
    assert_eq!(t.mark(xataka), Some(Mark::Followed(other)));
}

/// Discover loads again after each change of articles.
#[test]
fn a_large_library_is_marked_quickly() {
    let t = TestStore::new();
    let others = (0..5_000).map(|n| url(&format!("https://site{n}.example/feed?token={n}")));
    let links = others.chain(feeds().iter().map(|feed| feed.url.clone()));
    let outlines: Vec<_> = links
        .map(|url| {
            Outline::Feed(NewFeed {
                url,
                name: None,
                site: None,
            })
        })
        .collect();
    t.store.add_outlines(&outlines).unwrap();
    let start = cpu_time::ThreadTime::now();
    let marks = t.store.catalogue_marks().unwrap();
    let took = start.elapsed();
    println!("{took:?}");
    assert_eq!(marks.len(), feeds().len());
    // With each feed compared with each of the catalogue it was far more.
    assert!(took < Duration::from_secs(2), "{took:?}");
}

#[test]
fn a_followed_feed_with_a_new_owner_is_known() {
    let t = TestStore::new();
    let feed = t.follow_link(lwn().url.as_str());
    let other = t.follow_link("https://other.example/feed");
    assert_eq!(t.store.with_new_owner().unwrap(), HashSet::new());
    t.get_new_owner(feed);
    assert_eq!(t.mark(lwn()), Some(Mark::Followed(feed)));
    assert_eq!(t.store.with_new_owner().unwrap(), HashSet::from([feed]));
    t.get_new_owner(other);
    t.store.remove_feed(other).unwrap();
    assert_eq!(t.store.with_new_owner().unwrap(), HashSet::from([feed]));
}
