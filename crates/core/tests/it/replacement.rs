//! Which feed of the catalogue can take the place of one that stopped.

use crate::common::{TestStore, catalogue_feed, item, sourced, url};
use feedstone_core::catalogue::checked;
use feedstone_core::extract::metadata::Origin;
use jiff::SignedDuration;
use uuid::Uuid;

impl TestStore {
    /// Follows a feed of the catalogue.
    fn follow(&self, id: &str) -> Uuid {
        let feed = catalogue_feed(id);
        self.store
            .add_feed(&feed.url, id, Some(&feed.site))
            .unwrap()
    }

    fn replacement(&self, dead: Uuid) -> Option<&'static str> {
        let found = self.store.replacement(dead).unwrap();
        found.map(|feed| feed.id.as_str())
    }
}

#[test]
fn the_same_language_comes_before_the_order_of_the_catalogue() {
    let t = TestStore::new();
    // The first feed of the site is that in English.
    let dead = t.store.add_feed(
        &url("https://theconversation.com/es/economia/articles.atom"),
        "Economía",
        Some(&url("https://theconversation.com/es")),
    );
    let dead = dead.unwrap();
    assert_eq!(t.replacement(dead), Some("the_conversation_global"));
    // It is not in the catalogue, so its articles tell the language.
    let mut article = item(dead, "one");
    article.metadata.language = sourced("es-ES".to_owned(), Origin::Feed);
    t.created(article);
    assert_eq!(t.replacement(dead), Some("the_conversation_es"));
    // Also when that one is followed, which the user can then keep alone.
    t.follow("the_conversation_es");
    assert_eq!(t.replacement(dead), Some("the_conversation_es"));
}

#[test]
fn of_one_language_the_first_that_is_not_followed_is_best() {
    let t = TestStore::new();
    let dead = t.follow("el_pais_ia");
    assert_eq!(t.replacement(dead), Some("el_pais"));
    let main = t.follow("el_pais");
    assert_eq!(t.replacement(dead), Some("el_pais_ciencia"));
    t.store.remove_feed(main).unwrap();
    assert_eq!(t.replacement(dead), Some("el_pais"));
}

#[test]
fn without_its_language_one_in_another_is_better_than_none() {
    let t = TestStore::new();
    let dead = t.follow("bbc_brasil");
    assert_eq!(t.replacement(dead), Some("bbc_mundo"));
    t.follow("bbc_mundo");
    assert_eq!(t.replacement(dead), Some("bbc_travel"));
    t.follow("bbc_travel");
    assert_eq!(t.replacement(dead), Some("bbc_mundo"));
}

#[test]
fn a_feed_never_takes_its_own_place() {
    let spellings = [
        "https://lwn.net/headlines/rss",
        "http://www.lwn.net/headlines/rss/",
        "https://lwn.net/headlines/rss?utm_source=app#top",
    ];
    let t = TestStore::new();
    // All of them are there at once.
    let ids = spellings.map(|link| t.store.add_feed(&url(link), "LWN", None).unwrap());
    for id in ids {
        assert_eq!(t.replacement(id), None);
    }
    let section = url("https://lwn.net/security/feed?token=SECRET");
    let section = t.store.add_feed(&section, "Security", None).unwrap();
    assert_eq!(t.replacement(section), Some("lwn"));
}

#[test]
fn another_one_that_stopped_here_is_no_help() {
    let after = checked() + SignedDuration::from_secs(1);
    let t = TestStore::new();
    let dead = t.follow("xataka_ia");
    let other = t.follow("xataka");
    assert_eq!(t.replacement(dead), Some("xataka"));
    t.stop(other, after);
    assert_eq!(t.replacement(dead), None);
    t.store.remove_feed(other).unwrap();
    assert_eq!(t.replacement(dead), None);
}

/// The check of the catalogue saw it work, but here it is still stopped.
#[test]
fn a_followed_one_that_stopped_before_the_last_check_is_no_help() {
    let t = TestStore::new();
    let dead = t.follow("xataka_ia");
    let other = t.follow("xataka");
    t.stop(other, checked() - SignedDuration::from_secs(1));
    assert_eq!(t.replacement(dead), None);
    // Once it is removed, nothing here says that it still fails.
    t.store.remove_feed(other).unwrap();
    assert_eq!(t.replacement(dead), Some("xataka"));
}

/// The user follows it through another address, which works, but a replacement brings the one of the
/// catalogue.
#[test]
fn one_that_stopped_here_is_no_help_when_another_address_of_it_works() {
    let variety = catalogue_feed("variety");
    let links = [variety.url.as_str(), "https://variety.com/feed/rss/"];
    for is_removed in [true, false] {
        // Whichever of the two is older.
        for order in [[0, 1], [1, 0]] {
            let t = TestStore::new();
            let mut ids = [Uuid::nil(); 2];
            for at in order {
                ids[at] = t.follow_link(links[at]);
            }
            let dead = t.follow_link("https://variety.com/v/film/feed/");
            assert_eq!(t.replacement(dead), Some("variety"));
            t.stop(ids[0], checked() + SignedDuration::from_secs(1));
            if is_removed {
                t.store.remove_feed(ids[0]).unwrap();
            }
            assert_eq!(t.replacement(dead), None, "{order:?}, {is_removed}");
        }
    }
}

/// Writers on a shared host have nothing to do with each other.
#[test]
fn a_feed_of_an_unknown_site_has_no_replacement() {
    let t = TestStore::new();
    for link in [
        "https://unknown.example/feed",
        "https://medium.com/feed/@nobody-we-know",
        "https://lwn.net.evil.example/headlines/rss",
        "http://127.0.0.1/feed",
    ] {
        let dead = t.store.add_feed(&url(link), "Unknown", None).unwrap();
        assert_eq!(t.replacement(dead), None, "{link}");
    }
    assert!(t.store.replacement(Uuid::now_v7()).is_err());
}

/// A broken disk can leave anything in the texts.
#[test]
fn damaged_facts_only_make_the_choice_worse() {
    let t = TestStore::new();
    let dead = t.follow("the_conversation_es");
    t.created(item(dead, "one"));
    t.change("UPDATE article_content SET metadata = 'nonsense'");
    t.change("UPDATE feed SET site = 'nonsense'");
    assert_eq!(t.replacement(dead), Some("the_conversation_global"));
}
