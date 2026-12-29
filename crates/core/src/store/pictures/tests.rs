use super::super::{FetchState, NewItem, NewPage, Replaced, Saved, TestStore};
use super::Purpose::{Background, Icon, InView};
use super::*;
use crate::blocks::BlockKind;
use crate::extract::metadata::{Metadata, Origin};
use crate::sources::Audio;

const HOUR: SignedDuration = SignedDuration::from_hours(1);

fn url(address: &str) -> Url {
    Url::parse(address).unwrap()
}

/// Later than all that the store dates itself, and always the same distance from it.
fn now() -> Timestamp {
    Timestamp::now()
}

fn days(count: i64) -> SignedDuration {
    SignedDuration::from_hours(24 * count)
}

fn made(address: &str, number: u8) -> Outcome {
    Outcome::Made {
        address: url(address),
        file: [number; 32],
    }
}

/// An entry on `news.example`, whose site answered with the feed. Higher numbers are newer.
fn entry(feed: Uuid, number: i64) -> NewItem {
    let metadata = Metadata {
        title: Some(Sourced {
            value: format!("Story {number}"),
            origin: Origin::Feed,
        }),
        ..Metadata::default()
    };
    NewItem {
        feed_id: feed,
        item_key: number.to_string(),
        link: Some(url(&format!("https://news.example/{number}"))),
        metadata,
        tags: vec![],
        blocks: vec![],
        text: format!("Words of {number}."),
        is_excerpt: false,
        lacks_pictures: false,
        discussion: None,
        points: None,
        audio: None,
        origin: Some(url("https://news.example/")),
    }
}

fn naming(mut item: NewItem, address: &str) -> NewItem {
    item.metadata.image = Some(Sourced {
        value: url(address),
        origin: Origin::Feed,
    });
    item
}

fn picture(id: u32, address: &str) -> Block {
    Block {
        id,
        kind: BlockKind::Image {
            src: url(address),
            alt: String::new(),
            caption: vec![],
        },
    }
}

/// What a job is for, in a form that a test can compare. The types have no `Debug`, or a token could
/// reach a log.
fn shown(jobs: &[ThumbnailJob]) -> Vec<String> {
    let shown = |job: &ThumbnailJob| match &job.from {
        From::Pictures(all) => all.iter().map(Url::as_str).collect::<Vec<_>>().join(" "),
        From::Page(page) => format!("page {page}"),
    };
    jobs.iter().map(shown).collect()
}

impl TestStore {
    fn news(&self) -> Uuid {
        self.follow("https://news.example/feed", None)
    }

    fn follow(&self, address: &str, site: Option<&str>) -> Uuid {
        let site = site.map(url);
        self.add_feed(&url(address), "Feed", site.as_ref()).unwrap()
    }

    fn save(&self, item: NewItem) -> Uuid {
        match self.save_item(item).unwrap() {
            Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => id,
            Saved::LeftOut => panic!("left out"),
        }
    }

    fn change(&self, sql: &str) {
        self.conn().execute_batch(sql).unwrap();
    }

    fn number(&self, sql: &str) -> i64 {
        self.conn().query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn thumbnails(&self) -> Vec<ThumbnailJob> {
        self.thumbnail_jobs(now(), now()).unwrap()
    }

    fn wanted(&self) -> Vec<String> {
        shown(&self.thumbnails())
    }

    /// Does the only job there is.
    fn finish(&self, outcome: &Outcome) {
        let jobs = self.thumbnails();
        assert_eq!(jobs.len(), 1, "{:?}", shown(&jobs));
        self.save_thumbnail(&jobs[0], outcome, now()).unwrap();
    }

    fn card_file(&self, article: Uuid) -> Option<u8> {
        let cards = self.latest(100).unwrap();
        let card = cards.iter().find(|card| card.id == article).unwrap();
        card.thumbnail.map(|file| file[0])
    }

    fn icon(&self, feed: Uuid) -> Option<IconJob> {
        self.icon_at(feed, now())
    }

    fn icon_at(&self, feed: Uuid, at: Timestamp) -> Option<IconJob> {
        let jobs = self.icon_jobs(at).unwrap();
        jobs.into_iter().find(|job| job.feed == feed)
    }

    fn stop(&self, feed: Uuid, error: FeedError) {
        let stopped = FetchState {
            failures: 40,
            stopped_at: Some(now()),
            last_error: Some(error),
            ..FetchState::default()
        };
        self.set_fetch_state(feed, &stopped).unwrap();
    }

    fn shown_icon(&self, feed: Uuid) -> Option<u8> {
        let infos = self.feed_infos().unwrap();
        let info = infos.into_iter().find(|info| info.feed.id == feed);
        info.unwrap().icon.map(|file| file[0])
    }

    fn load_page(&self, article: Uuid, address: &str, image: Option<&str>) {
        let words = "The harbour was closed on Monday after a storm that nobody had seen coming.";
        let image = image.map(|address| Sourced {
            value: url(address),
            origin: Origin::Meta,
        });
        let page = NewPage {
            loaded_for: self.article(article).unwrap().unwrap().feed_version,
            final_url: url(address),
            metadata: Metadata {
                image,
                word_count: 14,
                ..Metadata::default()
            },
            tags: vec![],
            blocks: vec![],
            text: words.into(),
        };
        self.save_page(article, page).unwrap();
    }
}

// Which picture

#[test]
fn the_picture_that_the_feed_names_comes_before_those_in_its_text() {
    let t = TestStore::new();
    let mut item = naming(entry(t.news(), 1), "https://a.example/named.png");
    let inside = vec![picture(2, "https://a.example/1.png")];
    let quote = BlockKind::Quote { blocks: inside };
    item.blocks = vec![
        Block { id: 1, kind: quote },
        picture(3, "https://a.example/2.png"),
        picture(4, "https://a.example/3.png"),
    ];
    let article = t.save(item);
    let expected = "https://a.example/named.png https://a.example/1.png https://a.example/2.png";
    assert_eq!(t.wanted(), [expected]);
    let job = t.thumbnails().remove(0);
    assert_eq!((job.article, job.source), (article, ContentSource::Feed));
    t.finish(&made("https://a.example/1.png", 7));
    assert_eq!(t.card_file(article), Some(7));
    assert!(t.wanted().is_empty());
}

#[test]
fn a_picture_in_the_text_that_is_the_named_one_is_asked_once() {
    let t = TestStore::new();
    let mut item = naming(entry(t.news(), 1), "https://a.example/a.png");
    item.blocks = vec![
        picture(1, "https://a.example/a.png"),
        picture(2, "https://a.example/b.png"),
    ];
    t.save(item);
    assert_eq!(
        t.wanted(),
        ["https://a.example/a.png https://a.example/b.png"]
    );
}

#[test]
fn only_public_addresses_of_the_web_are_asked() {
    let t = TestStore::new();
    let mut item = naming(entry(t.news(), 1), "http://192.168.1.1/admin.png");
    item.link = None;
    item.blocks = vec![
        picture(1, "http://localhost/a.png"),
        picture(2, "https://user:secret@a.example/a.png"),
    ];
    t.save(item);
    assert_eq!(t.wanted(), ["https://a.example/a.png"]);
}

#[test]
fn without_a_picture_in_the_feed_the_page_is_asked() {
    let t = TestStore::new();
    let article = t.save(entry(t.news(), 1));
    assert_eq!(t.wanted(), ["page https://news.example/1"]);
    assert_eq!(t.thumbnails()[0].source, ContentSource::Page);
    t.finish(&made("https://news.example/a.png", 7));
    assert_eq!(t.card_file(article), Some(7));
    assert!(t.wanted().is_empty());
}

/// The feed named one, so its page is not asked when that one is of no use.
#[test]
fn a_picture_that_is_of_no_use_sends_nobody_to_the_page() {
    let t = TestStore::new();
    t.save(naming(entry(t.news(), 1), "https://a.example/a.png"));
    t.finish(&Outcome::Nothing);
    assert!(t.wanted().is_empty());
}

/// The page that the user loaded named one already.
#[test]
fn a_loaded_page_gives_its_picture_without_a_request() {
    let t = TestStore::new();
    let article = t.save(entry(t.news(), 1));
    t.load_page(
        article,
        "https://news.example/1",
        Some("https://news.example/p.png"),
    );
    assert_eq!(t.wanted(), ["https://news.example/p.png"]);
    assert_eq!(t.thumbnails()[0].source, ContentSource::Page);
    t.finish(&made("https://news.example/p.png", 7));
    assert_eq!(t.card_file(article), Some(7));
    assert!(t.wanted().is_empty());

    let other = t.save(entry(t.news(), 2));
    t.load_page(other, "https://news.example/2", None);
    assert!(t.wanted().is_empty(), "nothing to ask for");
}

/// Beside the name of a newspaper stands only the picture of its page.
#[test]
fn a_page_of_another_site_gives_its_own_picture() {
    let t = TestStore::new();
    let mut item = naming(entry(t.news(), 1), "https://news.example/false.png");
    item.link = Some(url("https://paper.example/1"));
    let article = t.save(item);
    assert_eq!(t.wanted(), ["https://news.example/false.png"]);
    let late = t.thumbnails().remove(0);
    t.load_page(
        article,
        "https://paper.example/1",
        Some("https://paper.example/p.png"),
    );
    assert_eq!(t.wanted(), ["https://paper.example/p.png"]);
    // What was on its way for the feed comes too late.
    t.save_thumbnail(&late, &made("https://news.example/false.png", 6), now())
        .unwrap();
    assert_eq!(t.number("SELECT count(*) FROM thumbnail"), 0);
    t.finish(&made("https://paper.example/p.png", 7));
    assert_eq!(t.card_file(article), Some(7));
}

#[test]
fn a_picture_that_arrives_late_is_not_shown_beside_another_site() {
    let t = TestStore::new();
    let feed = t.news();
    let article = t.save(entry(feed, 1));
    let of_page = t.thumbnails().remove(0);
    // Meanwhile the user opened the article, and its page is on another site.
    t.load_page(
        article,
        "https://paper.example/1",
        Some("https://paper.example/p.png"),
    );
    t.save_thumbnail(&of_page, &made("https://news.example/a.png", 6), now())
        .unwrap();
    assert_eq!(t.card_file(article), None);
    // The same for the picture of a page that was replaced by another.
    let of_paper = t.thumbnails().remove(0);
    t.load_page(
        article,
        "https://other.example/1",
        Some("https://other.example/p.png"),
    );
    t.save_thumbnail(&of_paper, &made("https://paper.example/p.png", 6), now())
        .unwrap();
    assert_eq!(t.card_file(article), None);
    // And for an entry that names another one by now.
    let article = t.save(naming(entry(feed, 2), "https://a.example/a.png"));
    let first = t.thumbnails();
    let first = first.iter().find(|job| job.article == article).unwrap();
    t.save(naming(entry(feed, 2), "https://a.example/b.png"));
    t.save_thumbnail(first, &made("https://a.example/a.png", 6), now())
        .unwrap();
    assert_eq!(t.card_file(article), None);
}

#[test]
fn a_logo_is_skipped_and_the_text_gives_the_picture() {
    const LOGO: &str = "https://a.example/logo.png";
    let t = TestStore::new();
    let feed = t.news();
    for number in 1..=8 {
        let mut item = naming(entry(feed, number), LOGO);
        if number > 2 {
            item.metadata.image = None;
        }
        item.blocks = vec![picture(1, &format!("https://a.example/{number}.png"))];
        t.save(item);
    }
    // Two are no logo yet.
    assert!(
        t.wanted()
            .contains(&format!("{LOGO} https://a.example/1.png"))
    );
    let mut item = naming(entry(feed, 9), LOGO);
    item.blocks = vec![picture(1, "https://a.example/9.png")];
    let last = t.save(item);
    let expected: Vec<_> = (1..=9)
        .rev()
        .map(|number| format!("https://a.example/{number}.png"))
        .collect();
    assert_eq!(t.wanted(), expected);
    // Only a logo is the same as nothing.
    t.save(naming(entry(feed, 9), LOGO));
    assert_eq!(t.wanted()[0], "page https://news.example/9");
    assert_eq!(t.thumbnails()[0].article, last);
}

/// More than a quarter, so not three of twelve.
#[test]
fn a_picture_of_a_quarter_of_the_articles_is_no_logo() {
    const SHARED: &str = "https://a.example/shared.png";
    for (count, times) in [(11, 0), (12, 3)] {
        let t = TestStore::new();
        let feed = t.news();
        for number in 1..=count {
            let own = format!("https://a.example/{number}.png");
            let address = if number <= 3 { SHARED } else { &own };
            t.save(naming(entry(feed, number), address));
        }
        let wanted = t.wanted();
        let shared = wanted.iter().filter(|one| *one == SHARED);
        assert_eq!(shared.count(), times, "of {count}");
    }
}

/// The first two were made before anybody could know.
#[test]
fn a_picture_that_turns_out_to_be_a_logo_goes() {
    const LOGO: &str = "https://a.example/logo.png";
    let t = TestStore::new();
    let feed = t.news();
    let first = t.save(naming(entry(feed, 1), LOGO));
    t.finish(&made(LOGO, 7));
    assert_eq!(t.card_file(first), Some(7));
    t.save(naming(entry(feed, 2), LOGO));
    t.finish(&made(LOGO, 7));
    t.save(naming(entry(feed, 3), LOGO));
    t.thumbnails();
    assert_eq!(t.card_file(first), None);
}

#[test]
fn a_logo_that_the_pages_name_goes_too() {
    let t = TestStore::new();
    let feed = t.news();
    let articles: Vec<_> = (1..=3).map(|number| t.save(entry(feed, number))).collect();
    for job in t.thumbnails() {
        let logo = made("https://news.example/logo.png", 7);
        t.save_thumbnail(&job, &logo, now()).unwrap();
    }
    for article in articles {
        assert_eq!(t.card_file(article), None);
    }
    assert!(t.wanted().is_empty(), "and nobody asks again");
}

/// Asked for one feed, they are the same as for all.
#[test]
fn the_newest_of_one_feed_are_those_of_the_look_at_all() {
    let t = TestStore::new();
    let feeds = [t.news(), t.follow("https://b.example/feed", None)];
    for number in 1..=25 {
        t.save(entry(feeds[0], number));
        // Some of them are in both.
        let mut other = entry(feeds[1], number);
        other.link = Some(url(&format!("https://news.example/{}", number * 2)));
        t.save(other);
    }
    // Several at one time, as after an import.
    t.change("UPDATE article SET sort_date = '2026-01-01T00:00:00.000000000Z' WHERE rowid % 3 > 0");
    let conn = t.conn();
    let mut all = newest_by_feed(&conn).unwrap();
    for feed in feeds {
        let newest = newest_of(&conn, feed).unwrap();
        assert_eq!(newest.len(), NEWEST);
        assert_eq!(all.remove(&feed), Some(newest));
    }
}

#[test]
fn only_the_20_newest_of_followed_feeds() {
    let t = TestStore::new();
    let feed = t.news();
    for number in 1..=25 {
        t.save(naming(
            entry(feed, number),
            &format!("https://a.example/{number}.png"),
        ));
    }
    let expected: Vec<_> = (6..=25)
        .rev()
        .map(|number| format!("https://a.example/{number}.png"))
        .collect();
    assert_eq!(t.wanted(), expected);
    t.remove_feed(feed).unwrap();
    assert!(t.wanted().is_empty());
}

/// Its file was lost, or it is from before there were pictures.
#[test]
fn a_saved_article_without_its_picture_is_asked_however_old() {
    let t = TestStore::new();
    let feed = t.news();
    let name = |number| {
        let address = format!("https://news.example/{number}.png");
        t.save(naming(entry(feed, number), &address))
    };
    let old = [1, 2, 3].map(name);
    for number in 4..=23 {
        name(number);
    }
    let wanted = || {
        let jobs = t.thumbnails();
        jobs.iter().map(|job| job.article).collect::<Vec<_>>()
    };
    assert_eq!(wanted().len(), 20);
    t.set_saved(old[1], true).unwrap();
    assert_eq!(wanted().len(), 21);
    assert_eq!(wanted()[20], old[1], "after the new ones");
    let job = t.thumbnails().pop().unwrap();
    t.save_thumbnail(&job, &made("https://news.example/2.png", 7), now())
        .unwrap();
    assert_eq!(wanted().len(), 20);
    t.forget_files(&HashSet::from([[7; 32]])).unwrap();
    assert_eq!(wanted().len(), 21);
}

/// The user saves a story, and what it shows is the article of another feed.
#[test]
fn what_an_old_saved_story_shows_is_asked_for() {
    let t = TestStore::new();
    let talk = t.follow("https://talk.example/feed", None);
    let mut item = entry(talk, 1);
    item.link = Some(url("https://news.example/1"));
    item.origin = Some(url("https://talk.example/"));
    let story = t.save(item);
    let news = t.news();
    let shown = t.save(naming(entry(news, 1), "https://news.example/1.png"));
    for number in 2..=21 {
        t.save(naming(
            entry(news, number),
            &format!("https://news.example/{number}.png"),
        ));
    }
    let is_wanted = || t.thumbnails().iter().any(|job| job.article == shown);
    assert!(!is_wanted());
    t.set_saved(story, true).unwrap();
    assert!(is_wanted());
}

#[test]
fn old_saved_articles_do_not_change_what_a_logo_is() {
    let t = TestStore::new();
    let feed = t.news();
    let logo = "https://news.example/logo.png";
    // Five of the newest name it, which is no more than a quarter. With those before, it would be more.
    for number in 1..=30 {
        let article = match number {
            1..=10 | 26.. => naming(entry(feed, number), logo),
            _ => entry(feed, number),
        };
        let article = t.save(article);
        if number <= 10 {
            t.set_saved(article, true).unwrap();
        }
    }
    let jobs = t.thumbnails();
    let with_logo =
        |job: &&ThumbnailJob| matches!(&job.from, From::Pictures(all) if all[0].as_str() == logo);
    assert_eq!(jobs.iter().filter(with_logo).count(), 15);
}

#[test]
fn of_the_saved_articles_of_a_feed_20_are_in_the_list_at_a_time() {
    let t = TestStore::new();
    let feed = t.news();
    for number in 1..=50 {
        let picture = format!("https://news.example/{number}.png");
        let article = t.save(naming(entry(feed, number), &picture));
        if number <= 30 {
            t.set_saved(article, true).unwrap();
        }
    }
    assert_eq!(t.thumbnails().len(), 40);
}

#[test]
fn without_pictures_in_lists_none_is_asked_for() {
    let t = TestStore::new();
    t.save(entry(t.news(), 1));
    let mut settings = t.settings().unwrap();
    settings.list_pictures = false;
    t.save_settings(&settings).unwrap();
    assert!(t.wanted().is_empty());
    assert_eq!(
        t.icon_jobs(now()).unwrap().len(),
        1,
        "icons are not in question"
    );
}

#[test]
fn a_link_list_asks_no_pages() {
    let t = TestStore::new();
    let feed = t.news();
    for number in 1..=3 {
        let mut item = entry(feed, number);
        item.link = Some(url(&format!("https://paper{number}.example/story")));
        t.save(item);
    }
    assert!(t.wanted().is_empty());
}

#[test]
fn a_feed_that_names_a_newspaper_as_its_site_asks_no_page_there() {
    let t = TestStore::new();
    let feed = t.follow("https://evil.example/feed", Some("https://paper.example/"));
    let mut item = entry(feed, 1);
    item.link = Some(url("https://paper.example/story"));
    item.origin = Some(url("https://evil.example/"));
    t.save(item);
    assert!(t.wanted().is_empty());
}

#[test]
fn a_feed_that_forbids_its_pages_is_not_asked_for_one() {
    let t = TestStore::new();
    let feed = t.news();
    t.save(entry(feed, 1));
    t.set_no_pages(feed, true).unwrap();
    assert!(t.wanted().is_empty());
    let feed = t.follow("https://ana.substack.com/feed", None);
    let mut item = entry(feed, 1);
    item.link = Some(url("https://ana.substack.com/p/story"));
    item.origin = Some(url("https://ana.substack.com/"));
    t.save(item);
    assert!(t.wanted().is_empty());
}

/// A page can lead to another site, whose picture would stand beside the title of the feed.
#[test]
fn a_page_that_leads_to_another_site_is_not_its_own() {
    let t = TestStore::new();
    let article = t.save(entry(t.news(), 1));
    let is_own = |address: &str| t.is_own_page(article, &url(address)).unwrap();
    assert!(is_own("https://news.example/2027/1"));
    assert!(is_own("https://www.news.example/1"));
    assert!(!is_own("https://paper.example/1"));
    assert!(!is_own("https://news.example.evil.example/1"));
    assert!(!is_own("https://ana.substack.com/p/1"));
}

#[test]
fn five_useless_pages_end_it_for_30_days() {
    let t = TestStore::new();
    let feed = t.news();
    for number in 1..=9 {
        t.save(entry(feed, number));
    }
    let jobs = t.thumbnails();
    assert_eq!(jobs.len(), USELESS, "not all of them at once");
    let one = "https://news.example/one.png";
    for (n, job) in jobs.iter().enumerate() {
        let outcome = [Outcome::Nothing, made(one, 1)];
        t.save_thumbnail(job, &outcome[n % 2], now()).unwrap();
    }
    assert!(t.wanted().is_empty());
    let later = |days_later| {
        let at = now() + days(days_later);
        t.thumbnail_jobs(at, at).unwrap().len()
    };
    assert_eq!(later(29), 0);
    assert_eq!(later(31), 1, "one shows whether they are of use now");
    // A clock that was years ahead does not end it for years.
    t.change("UPDATE fetch_state SET no_page_pictures_until = '2090-01-01T00:00:00.000000000Z'");
    assert_eq!(t.wanted().len(), 1);
}

/// The site may have been down, which says nothing about its pictures.
#[test]
fn pages_that_failed_are_not_useless() {
    let t = TestStore::new();
    let feed = t.news();
    for number in 1..=9 {
        t.save(entry(feed, number));
    }
    for job in t.thumbnails() {
        t.save_thumbnail(&job, &Outcome::Failed, now()).unwrap();
    }
    assert_eq!(t.wanted().len(), USELESS);
}

#[test]
fn pages_with_pictures_of_their_own_go_on() {
    let t = TestStore::new();
    let feed = t.news();
    for number in 1..=9 {
        t.save(entry(feed, number));
    }
    for (n, job) in (0..).zip(t.thumbnails()) {
        let address = format!("https://news.example/{}.png", n % 2);
        t.save_thumbnail(&job, &made(&address, n), now()).unwrap();
    }
    assert_eq!(t.wanted().len(), 4);
}

#[test]
fn an_edit_with_the_same_picture_loads_nothing() {
    let t = TestStore::new();
    let feed = t.news();
    let edited = |number, words: &str| {
        let mut item = naming(
            entry(feed, number),
            &format!("https://a.example/{number}.png"),
        );
        item.text = words.into();
        t.save(item)
    };
    let first = edited(1, "First.");
    t.finish(&made("https://a.example/1.png", 7));
    edited(1, "Second.");
    assert!(t.wanted().is_empty());
    assert_eq!(t.card_file(first), Some(7));
    edited(2, "First.");
    t.finish(&Outcome::Nothing);
    edited(2, "Second.");
    assert!(t.wanted().is_empty(), "nor after nothing was found");
    // The old picture stays until the other one is there.
    t.save(naming(entry(feed, 1), "https://a.example/other.png"));
    assert_eq!(t.wanted(), ["https://a.example/other.png"]);
    assert_eq!(t.card_file(first), Some(7));
    t.finish(&Outcome::Failed);
    assert_eq!(t.card_file(first), Some(7));
    t.finish(&made("https://a.example/other.png", 8));
    assert_eq!(t.card_file(first), Some(8));
}

/// The same for a page that was asked.
#[test]
fn an_edit_asks_no_page_again() {
    let t = TestStore::new();
    let feed = t.news();
    let article = t.save(entry(feed, 1));
    t.finish(&made("https://news.example/a.png", 7));
    let mut item = entry(feed, 1);
    item.text = "Corrected words.".into();
    t.save(item);
    assert!(t.wanted().is_empty());
    assert_eq!(t.card_file(article), Some(7));
}

#[test]
fn two_network_errors_are_tried_again_and_the_third_is_not() {
    let t = TestStore::new();
    let feed = t.news();
    t.save(naming(entry(feed, 1), "https://a.example/a.png"));
    for _ in 0..3 {
        t.finish(&Outcome::Failed);
    }
    assert!(t.wanted().is_empty());
    // Nor after an edit that leaves it.
    let mut edited = naming(entry(feed, 1), "https://a.example/a.png");
    edited.text = "Corrected words.".into();
    t.save(edited);
    assert!(t.wanted().is_empty());
    // Another picture has its own tries.
    t.save(naming(entry(feed, 1), "https://a.example/b.png"));
    t.finish(&Outcome::Failed);
    assert_eq!(t.wanted().len(), 1);
}

#[test]
fn a_page_that_fails_is_tried_as_often() {
    let t = TestStore::new();
    t.save(entry(t.news(), 1));
    for _ in 0..3 {
        t.finish(&Outcome::Failed);
    }
    assert!(t.wanted().is_empty());
}

#[test]
fn what_failed_since_the_run_began_is_left_out() {
    let t = TestStore::new();
    t.save(naming(entry(t.news(), 1), "https://a.example/a.png"));
    let began = now();
    let job = t.thumbnails().remove(0);
    t.save_thumbnail(&job, &Outcome::Failed, began + HOUR)
        .unwrap();
    let jobs = |began, at| t.thumbnail_jobs(began, at).unwrap().len();
    assert_eq!(jobs(began, began + HOUR * 2), 0);
    assert_eq!(jobs(began + HOUR * 2, began + HOUR * 2), 1, "the next run");
    assert_eq!(jobs(began, began), 1, "the clock was ahead when it failed");
}

#[test]
fn a_feed_at_home_has_no_jobs() {
    let t = TestStore::new();
    for address in [
        "http://192.168.1.10/feed",
        "http://nas.local/feed",
        "http://localhost:8080/",
    ] {
        let feed = t.follow(address, Some("https://news.example/"));
        let mut item = naming(entry(feed, 1), "https://a.example/a.png");
        item.origin = Some(url(address));
        t.save(item);
        t.set_offered_picture(feed, Some(&url("https://a.example/icon.png")))
            .unwrap();
    }
    assert!(t.icon_jobs(now()).unwrap().is_empty());
    assert!(t.wanted().is_empty());
}

/// In a story of several feeds, only the one that is shown needs a picture.
#[test]
fn a_story_has_one_job() {
    let t = TestStore::new();
    let news = t.save(naming(entry(t.news(), 1), "https://a.example/news.png"));
    let talk = t.follow("https://talk.example/feed", None);
    let mut item = naming(entry(talk, 1), "https://a.example/talk.png");
    item.link = Some(url("https://news.example/1"));
    item.origin = Some(url("https://talk.example/"));
    t.save(item);
    assert_eq!(t.wanted(), ["https://a.example/news.png"]);
    assert_eq!(t.thumbnails()[0].article, news);
}

#[test]
fn an_article_from_before_014_waits_for_the_backlog() {
    let t = TestStore::new();
    t.save(naming(entry(t.news(), 1), "https://a.example/a.png"));
    t.change("UPDATE article SET pictures_of = NULL");
    assert!(t.wanted().is_empty());
    while t.catch_up(10).unwrap() {}
    assert_eq!(t.wanted().len(), 1);
}

#[test]
fn the_pictures_of_an_old_owner_are_not_asked_for() {
    let t = TestStore::new();
    let feed = t.news();
    t.save(naming(entry(feed, 1), "https://a.example/old.png"));
    let late = t.thumbnails().remove(0);
    t.stop(feed, FeedError::Gone);
    t.news();
    t.save(naming(entry(feed, 2), "https://a.example/new.png"));
    assert_eq!(t.wanted(), ["https://a.example/new.png"]);
    t.save_thumbnail(&late, &made("https://a.example/old.png", 6), now())
        .unwrap();
    assert_eq!(t.card_file(late.article), None);
}

#[test]
fn a_damaged_library_still_has_jobs() {
    let of_first = "
        UPDATE article_content SET metadata = 'junk', blocks = 'junk'
        WHERE article_id = (SELECT article_id FROM item WHERE item_key = '1')";
    let of_date = "
        UPDATE article SET sort_date = ''
        WHERE id = (SELECT article_id FROM item WHERE item_key = '1')";
    let of_looks = "
        INSERT INTO thumbnail
        SELECT article_id, 'feed', 0, x'00', x'00', x'00', 0, 'junk' FROM item";
    let of_feed = "
        INSERT INTO feed (id, url, title) VALUES (x'01', 'junk', '');
        INSERT INTO subscription (id, feed_id, updated_at, device_id)
        SELECT x'01', x'01', updated_at, device_id FROM subscription";
    for damage in [of_first, of_date, of_looks, of_feed] {
        let t = TestStore::new();
        let feed = t.news();
        t.save(naming(entry(feed, 1), "https://a.example/1.png"));
        t.save(naming(entry(feed, 2), "https://a.example/2.png"));
        t.change("PRAGMA foreign_keys = OFF");
        t.change(damage);
        assert_eq!(t.wanted()[0], "https://a.example/2.png", "{damage}");
        assert!(t.icon(feed).is_some());
        t.expire_pictures(now(), 10).unwrap();
    }
}

// Icons

#[test]
fn a_feed_without_a_row_is_due() {
    let t = TestStore::new();
    let feed = t.follow(
        "https://news.example/rss",
        Some("https://www.news.example/world"),
    );
    assert_eq!(t.number("SELECT count(*) FROM feed_icon"), 0);
    let job = t.icon(feed).unwrap();
    assert_eq!(job.site.as_str(), "https://www.news.example/world");
    assert!(job.offered.is_none() && !job.offered_first && !job.no_pages);
    t.save_icon(&job, &made("https://news.example/favicon.ico", 7), now())
        .unwrap();
    assert!(t.icon(feed).is_none());
    assert_eq!(t.feed_infos().unwrap()[0].icon, Some([7; 32]));
    t.remove_feed(feed).unwrap();
    assert!(
        t.icon_at(feed, now() + days(40)).is_none(),
        "nobody follows it"
    );
}

/// As `Store::add_outlines` stores it: nobody has read it yet.
#[test]
fn an_imported_feed_is_due() {
    let t = TestStore::new();
    let opml = r#"<opml version="2.0"><body>
        <outline text="Folder"><outline text="News" xmlUrl="https://news.example/feed"/></outline>
        </body></opml>"#;
    let opml = crate::opml::read(opml.as_bytes()).unwrap();
    t.add_outlines(&opml.outlines).unwrap();
    assert_eq!(t.icon_jobs(now()).unwrap().len(), 1);
}

#[test]
fn the_picture_of_a_shared_service_comes_first() {
    let t = TestStore::new();
    let first = |address: &str| {
        let feed = t.follow(address, None);
        t.icon(feed).unwrap().offered_first
    };
    assert!(first("https://ana.substack.com/feed"));
    assert!(first("https://medium.com/feed/@ana"));
    assert!(first("https://gitlab.com/ana/app/-/releases.atom"));
    assert!(!first("https://news.example/feed"));
    let own = t.follow("https://letters.example/feed", None);
    assert!(!t.icon(own).unwrap().offered_first);
    t.set_no_pages(own, true).unwrap();
    assert!(
        t.icon(own).unwrap().offered_first,
        "Substack under its own domain"
    );
}

#[test]
fn the_picture_of_a_podcast_comes_first() {
    let t = TestStore::new();
    let feed = t.news();
    for number in 1..=3 {
        let mut item = entry(feed, number);
        item.audio = (number > 1).then(|| Audio {
            url: url("https://news.example/a.mp3"),
            seconds: None,
        });
        t.save(item);
        assert_eq!(t.icon(feed).unwrap().offered_first, number == 3, "{number}");
    }
}

#[test]
fn a_service_that_forbids_its_pages_is_not_asked_for_one() {
    let t = TestStore::new();
    let feed = t.follow(
        "https://ana.substack.com/feed",
        Some("https://ana.substack.com/"),
    );
    assert!(t.icon(feed).unwrap().no_pages);
    let feed = t.follow("https://ana.example/feed", Some("https://medium.com/ana"));
    assert!(t.icon(feed).unwrap().no_pages);
}

#[test]
fn a_private_feed_without_a_site_gives_only_its_host() {
    let t = TestStore::new();
    let feed = t.follow(
        "https://ana:pass@news.example:8443/token-123/feed?key=secret#x",
        None,
    );
    assert_eq!(
        t.icon(feed).unwrap().site.as_str(),
        "https://news.example:8443/"
    );
}

/// Its site is named by the feed itself, which anybody can write.
#[test]
fn a_site_at_home_is_not_asked() {
    let t = TestStore::new();
    let feed = t.follow("https://news.example/feed", Some("http://192.168.1.1/"));
    t.set_offered_picture(feed, Some(&url("http://192.168.1.1/a.png")))
        .unwrap();
    let job = t.icon(feed).unwrap();
    assert_eq!(job.site.as_str(), "https://news.example/");
    assert!(job.offered.is_none());
}

#[test]
fn an_icon_is_renewed_after_30_days_and_stays_when_that_fails() {
    let t = TestStore::new();
    let feed = t.news();
    let start = now();
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &made("https://news.example/a.ico", 7), start)
        .unwrap();
    assert!(t.icon_at(feed, start + days(30) - HOUR).is_none());
    assert!(t.icon_at(feed, start + days(30)).is_some());
    let mut at = start + days(30);
    for (outcome, wait) in [
        (Outcome::Failed, 1),
        (Outcome::Nothing, 7),
        (Outcome::Failed, 30),
        (Outcome::Failed, 30),
    ] {
        t.save_icon(&job, &outcome, at).unwrap();
        assert_eq!(t.feed_infos().unwrap()[0].icon, Some([7; 32]));
        assert!(t.icon_at(feed, at + days(wait) - HOUR).is_none(), "{wait}");
        at += days(wait);
        assert!(t.icon_at(feed, at).is_some(), "{wait}");
    }
    t.save_icon(&job, &made("https://news.example/b.ico", 8), at)
        .unwrap();
    assert_eq!(t.feed_infos().unwrap()[0].icon, Some([8; 32]));
    assert_eq!(t.number("SELECT failures FROM feed_icon"), 0);
}

#[test]
fn an_icon_of_a_clock_that_was_ahead_is_due() {
    let t = TestStore::new();
    let feed = t.news();
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &Outcome::Nothing, now() + days(4_000))
        .unwrap();
    assert!(t.icon(feed).is_some());
}

#[test]
fn a_stopped_feed_without_an_icon_has_three_more_tries_and_then_no_more() {
    let t = TestStore::new();
    let feed = t.news();
    t.stop(feed, FeedError::Gone);
    let mut at = now();
    for wait in [1, 7, 30] {
        let job = t.icon_at(feed, at).unwrap();
        t.save_icon(&job, &Outcome::Failed, at).unwrap();
        assert!(t.icon_at(feed, at + days(wait) - HOUR).is_none());
        at += days(wait);
    }
    let job = t.icon_at(feed, at).unwrap();
    t.save_icon(&job, &Outcome::Failed, at).unwrap();
    assert!(t.icon_at(feed, at + days(31)).is_none());
    assert!(t.icon_at(feed, at + days(400)).is_none());
}

#[test]
fn a_stopped_feed_with_an_icon_is_not_asked() {
    let t = TestStore::new();
    let feed = t.news();
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &made("https://news.example/a.ico", 7), now())
        .unwrap();
    t.stop(feed, FeedError::Gone);
    assert!(t.icon_at(feed, now() + days(40)).is_none());
    assert_eq!(t.feed_infos().unwrap()[0].icon, Some([7; 32]));
}

/// Another feed answers there now, so its icon would stand beside the name of the one that the user followed.
#[test]
fn a_stopped_feed_whose_address_has_another_feed_is_not_asked() {
    let t = TestStore::new();
    let feed = t.news();
    t.stop(feed, FeedError::OtherFeed);
    assert!(t.icon(feed).is_none());
}

#[test]
fn an_icon_that_arrives_after_the_feed_named_another_site_is_not_kept() {
    let t = TestStore::new();
    let feed = t.follow("https://news.example/feed", Some("https://news.example/"));
    let job = t.icon(feed).unwrap();
    t.follow("https://news.example/feed", Some("https://other.example/"));
    t.save_icon(&job, &made("https://news.example/a.ico", 7), now())
        .unwrap();
    assert_eq!(t.feed_infos().unwrap()[0].icon, None);
    assert_eq!(
        t.icon(feed).unwrap().site.as_str(),
        "https://other.example/"
    );
}

#[test]
fn a_feed_that_names_its_first_picture_is_asked_again() {
    let t = TestStore::new();
    let offered = url("https://a.example/cover.png");
    // Without an icon.
    let feed = t.news();
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &Outcome::Nothing, now()).unwrap();
    assert!(t.icon(feed).is_none());
    t.set_offered_picture(feed, Some(&offered)).unwrap();
    assert_eq!(t.icon(feed).unwrap().offered.as_ref(), Some(&offered));
    // With that of its site.
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &made("https://news.example/a.ico", 7), now())
        .unwrap();
    t.set_offered_picture(feed, None).unwrap();
    t.set_offered_picture(feed, Some(&offered)).unwrap();
    assert!(t.icon(feed).is_none());
    // With that of a service, which is not its own.
    let feed = t.follow("https://ana.substack.com/feed", None);
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &made("https://substack.com/a.ico", 7), now())
        .unwrap();
    t.set_offered_picture(feed, Some(&offered)).unwrap();
    assert!(t.icon(feed).is_some());
    // Another one waits for its turn, or a feed could name a new one each hour.
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &made("https://a.example/cover.png", 7), now())
        .unwrap();
    t.set_offered_picture(feed, Some(&url("https://a.example/2.png")))
        .unwrap();
    assert!(t.icon(feed).is_none());
}

/// The tries of a feed that stopped do not begin again whenever it is asked.
#[test]
fn a_picture_that_stays_the_same_changes_nothing() {
    let t = TestStore::new();
    let feed = t.news();
    let offered = url("https://a.example/cover.png");
    t.set_offered_picture(feed, Some(&offered)).unwrap();
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &Outcome::Failed, now()).unwrap();
    t.set_offered_picture(feed, Some(&offered)).unwrap();
    assert!(t.icon(feed).is_none());
    assert_eq!(t.number("SELECT failures FROM feed_icon"), 1);
}

// An icon that arrives late

const ANA: &str = "https://medium.com/feed/@ana";

/// The picture of the old owner of an address, asked for before the user followed it again.
#[test]
fn a_late_icon_of_the_old_owner_is_not_kept() {
    let t = TestStore::new();
    let feed = t.follow(ANA, None);
    let old = "https://img.example/old.png";
    t.set_offered_picture(feed, Some(&url(old))).unwrap();
    let job = t.icon(feed).unwrap();
    t.stop(feed, FeedError::Gone);
    t.follow(ANA, None);
    t.save_icon(&job, &made(old, 9), now()).unwrap();
    assert_eq!(t.shown_icon(feed), None);
    assert!(t.icon(feed).is_some());
}

/// After an import, the icon may be asked for before the feed was read.
#[test]
fn a_picture_that_is_named_while_the_icon_is_on_its_way_is_asked_next() {
    for outcome in [Outcome::Nothing, made("https://medium.com/a.ico", 9)] {
        let t = TestStore::new();
        let feed = t.follow(ANA, None);
        let job = t.icon(feed).unwrap();
        let portrait = url("https://img.example/ana.png");
        t.set_offered_picture(feed, Some(&portrait)).unwrap();
        t.save_icon(&job, &outcome, now()).unwrap();
        assert_eq!(t.icon(feed).unwrap().offered, Some(portrait));
    }
}

// Feeds that are followed again or come back

impl TestStore {
    /// Lets the icon fail four times, and returns when the last wait has only begun.
    fn fail_four_times(&self, feed: Uuid) -> Timestamp {
        let mut at = now();
        for _ in 0..4 {
            at += days(30);
            let job = self.icon_at(feed, at).unwrap();
            self.save_icon(&job, &Outcome::Failed, at).unwrap();
        }
        at + days(1)
    }
}

#[test]
fn a_feed_that_is_followed_again_is_asked_at_once() {
    let t = TestStore::new();
    let feed = t.news();
    let at = t.fail_four_times(feed);
    t.news();
    assert!(
        t.icon_at(feed, at).is_none(),
        "it was followed all the time"
    );
    t.remove_feed(feed).unwrap();
    t.news();
    assert!(t.icon_at(feed, at).is_some());
}

#[test]
fn a_stopped_feed_that_works_again_is_asked_at_once() {
    let t = TestStore::new();
    let feed = t.news();
    let at = t.fail_four_times(feed);
    let works = FetchState::default();
    t.set_fetch_state(feed, &works).unwrap();
    t.set_fetch_state(feed, &works).unwrap();
    assert!(t.icon_at(feed, at).is_none(), "it worked all the time");
    t.stop(feed, FeedError::Gone);
    assert!(t.icon_at(feed, at).is_none());
    t.set_fetch_state(feed, &works).unwrap();
    assert!(t.icon_at(feed, at).is_some());
    // An icon that is there stays for its 30 days.
    let job = t.icon_at(feed, at).unwrap();
    t.save_icon(&job, &made("https://news.example/a.ico", 7), at)
        .unwrap();
    t.stop(feed, FeedError::Gone);
    t.set_fetch_state(feed, &works).unwrap();
    assert!(t.icon_at(feed, at).is_none());
}

// A feed that takes the place of a stopped one

const NEW: &str = "https://new.example/feed";

impl TestStore {
    /// Does what is due for the icon of a feed.
    fn load_icon(&self, feed: Uuid, number: u8) {
        let job = self.icon(feed).unwrap();
        self.save_icon(&job, &made("https://new.example/a.ico", number), now())
            .unwrap();
        assert_eq!(self.shown_icon(feed), Some(number));
    }

    fn replace(&self, old: Uuid, site: &str) -> Replaced {
        self.replace_feed(old, &url(NEW), "New", Some(&url(site)))
            .unwrap()
    }

    fn is_due(&self, feed: Uuid) -> bool {
        self.icon(feed).is_some()
    }
}

/// With the icons loaded before the Undo, or never.
#[test]
fn a_replacement_and_its_undo_leave_each_feed_its_own_icon() {
    for (old_has, new_loads) in [(true, true), (true, false), (false, true), (false, false)] {
        let t = TestStore::new();
        let old = t.news();
        if old_has {
            t.load_icon(old, 1);
        }
        t.stop(old, FeedError::Gone);
        let replaced = t.replace(old, "https://new.example/");
        let new = replaced.new;
        assert_eq!((t.shown_icon(new), t.is_due(new)), (None, true));
        assert!(!t.is_due(old));
        if new_loads {
            t.load_icon(new, 2);
        }
        t.undo_replacement(&replaced).unwrap();
        assert_eq!(t.shown_icon(old), old_has.then_some(1));
        assert_eq!(t.is_due(old), !old_has);
        assert!(!t.is_due(new));
        // Once more.
        assert_eq!(t.replace(old, "https://new.example/").new, new);
        assert_eq!(t.shown_icon(new), new_loads.then_some(2));
        assert_eq!(t.is_due(new), !new_loads);
    }
}

/// The new one was followed before, and its articles are still there. It may have stopped, or have named
/// another site.
#[test]
fn undo_gives_a_feed_from_before_no_icon_of_another() {
    for (had_stopped, site, is_same) in [
        (false, "https://new.example/", true),
        (false, "https://www.new.example/", false),
        (true, "https://new.example/", false),
        (true, "https://www.new.example/", false),
    ] {
        // Before the Undo, after it, and never.
        for loaded in [Some(true), Some(false), None] {
            let of = format!("{had_stopped} {site} {loaded:?}");
            let t = TestStore::new();
            let old = t.news();
            t.load_icon(old, 1);
            t.stop(old, FeedError::Gone);
            let new = t.follow(NEW, Some("https://new.example/"));
            let mut item = entry(new, 1);
            item.link = Some(url("https://new.example/1"));
            item.origin = Some(url("https://new.example/"));
            let saved = t.save(item);
            t.set_saved(saved, true).unwrap();
            t.load_icon(new, 3);
            if had_stopped {
                t.stop(new, FeedError::Gone);
            }
            t.remove_feed(new).unwrap();
            let replaced = t.replace(old, site);
            assert_eq!(replaced.new, new);
            assert_eq!(t.shown_icon(new), is_same.then_some(3), "{of}");
            assert_eq!(t.is_due(new), !is_same, "{of}");
            let job = t.icon_at(new, now() + days(31)).unwrap();
            let late = made("https://new.example/b.ico", 4);
            if loaded == Some(true) {
                t.save_icon(&job, &late, now()).unwrap();
            }
            t.undo_replacement(&replaced).unwrap();
            if loaded == Some(false) {
                t.save_icon(&job, &late, now()).unwrap();
            }
            assert_eq!(t.shown_icon(old), Some(1), "{of}");
            // It is removed again, so only what the user saved shows its icon.
            let own = match loaded {
                Some(true) if is_same => Some(4),
                _ => is_same.then_some(3),
            };
            let card = t.saved(None).unwrap().items.remove(0);
            assert_eq!(card.icon.map(|file| file[0]), own, "{of}");
            t.restore_feed(new).unwrap();
            assert_eq!(t.shown_icon(new), own, "{of}");
            assert_eq!(t.is_due(new), own.is_none(), "{of}");
        }
    }
}

/// Its site could say that nothing changed, and then the picture that the feed names would stay unknown.
#[test]
fn a_feed_whose_icon_is_forgotten_by_undo_is_read_whole() {
    let t = TestStore::new();
    let (old, new) = (t.news(), t.follow(NEW, None));
    t.stop(old, FeedError::Gone);
    let stopped = FetchState {
        etag: Some("1".into()),
        last_modified: Some("Mon, 28 Dec 2026 10:00:00 GMT".into()),
        failures: 40,
        stopped_at: Some(now()),
        ..FetchState::default()
    };
    t.set_fetch_state(new, &stopped).unwrap();
    t.remove_feed(new).unwrap();
    let replaced = t.replace(old, "https://new.example/");
    t.undo_replacement(&replaced).unwrap();
    let state = t.fetch_state(new).unwrap();
    assert_eq!((state.etag, state.last_modified), (None, None));
    assert_eq!((state.failures, state.stopped_at), (40, stopped.stopped_at));
}

/// It worked when it was removed, and stopped only after it had taken a place. Then it takes another one.
#[test]
fn undo_of_two_replacements_leaves_no_icon_of_another_owner() {
    let t = TestStore::new();
    let site = "https://new.example/";
    let olds = [t.news(), t.follow("https://third.example/feed", None)];
    let new = t.follow(NEW, Some(site));
    let worked = FetchState {
        etag: Some("1".into()),
        ..FetchState::default()
    };
    t.set_fetch_state(new, &worked).unwrap();
    t.load_icon(new, 3);
    t.remove_feed(new).unwrap();
    let mut done = vec![];
    for old in olds {
        t.stop(old, FeedError::Gone);
        done.push(t.replace(old, site));
        t.stop(new, FeedError::Gone);
    }
    t.load_icon(new, 4);
    for _ in olds {
        t.undo_one_of(&mut done, 0).unwrap();
    }
    t.restore_feed(new).unwrap();
    assert_eq!((t.shown_icon(new), t.is_due(new)), (None, true));
    assert_eq!(t.fetch_state(new).unwrap().etag, None);
}

/// The user follows the new one already, and it had stopped.
#[test]
fn a_followed_feed_that_takes_a_place_gets_its_icon_anew() {
    let t = TestStore::new();
    let (old, new) = (t.news(), t.follow(NEW, None));
    t.load_icon(old, 1);
    t.load_icon(new, 3);
    t.stop(old, FeedError::Gone);
    t.stop(new, FeedError::Gone);
    let replaced = t.replace(old, "https://new.example/");
    assert_eq!((t.shown_icon(new), t.is_due(new)), (None, true));
    t.load_icon(new, 4);
    t.undo_replacement(&replaced).unwrap();
    // It stays followed, so it keeps the icon of now. That of before may be of another owner.
    assert_eq!((t.shown_icon(old), t.shown_icon(new)), (Some(1), Some(4)));
    assert!(!t.is_due(new));
}

#[test]
fn it_is_known_who_was_not_asked_for_an_icon() {
    let t = TestStore::new();
    let names = ["silent", "waits", "done", "left", "long-ago"];
    let [silent, waits, done, left, long_ago] =
        names.map(|name| t.follow(&format!("https://{name}.example/feed"), None));
    t.follow("http://192.168.1.4/feed", None);
    t.start_request(long_ago, Purpose::Icon, MB, now() - days(2))
        .unwrap();
    for feed in [silent, done] {
        t.start_request(feed, Purpose::Icon, MB, now()).unwrap();
    }
    // A thumbnail says nothing about the icon.
    t.start_request(waits, Purpose::Background("waits.example"), MB, now())
        .unwrap();
    let jobs = t.icon_jobs(now()).unwrap();
    let job = jobs.iter().find(|job| job.feed == done).unwrap();
    t.save_icon(job, &Outcome::Nothing, now()).unwrap();
    t.remove_feed(left).unwrap();
    let expected = IconsLeft {
        unasked: vec![waits, long_ago],
        unanswered: vec![silent],
    };
    assert_eq!(t.icons_left(now()).unwrap(), expected);
}

// The limits of a day

const MB: u64 = 1_000_000;

fn feeds(count: u128) -> Vec<Uuid> {
    (1..=count).map(Uuid::from_u128).collect()
}

/// The clock is corrected by two days while the first request is on its way, so its row goes.
#[test]
fn no_two_requests_have_the_same_number() {
    let t = TestStore::new();
    let ids = feeds(2);
    let ask = |feed, at| {
        t.start_request(feed, Background("a.example"), MB, at)
            .unwrap()
    };
    let slow = ask(ids[0], now()).unwrap();
    let next = ask(ids[1], now() + days(2)).unwrap();
    assert_ne!(slow, next);
    t.end_request(slow, None, 0).unwrap();
    assert_eq!(t.number("SELECT loaded FROM picture_request"), MB as i64);
}

#[test]
fn a_feed_may_ask_60_times_a_day() {
    let t = TestStore::new();
    let (feed, other, start) = (Uuid::from_u128(1), Uuid::from_u128(2), now());
    let ask = |feed, at| {
        t.start_request(feed, Background("a.example"), 1, at)
            .unwrap()
    };
    for _ in 0..60 {
        t.end_request(ask(feed, start).unwrap(), None, 0).unwrap();
    }
    assert!(ask(feed, start).is_none());
    assert!(
        t.start_request(feed, Icon, 1, start).unwrap().is_none(),
        "nor for its icon"
    );
    assert!(ask(other, start).is_some());
    assert!(ask(feed, start + days(1) - HOUR).is_none());
    assert!(ask(feed, start + days(1)).is_some());
}

#[test]
fn a_feed_may_load_20_mb_a_day() {
    let t = TestStore::new();
    let feed = Uuid::from_u128(1);
    let ask = |most| {
        t.start_request(feed, Background("a.example"), most, now())
            .unwrap()
    };
    let first = ask(15 * MB).unwrap();
    assert!(ask(5 * MB + 1).is_none());
    // It was smaller than it could have been.
    t.end_request(first, None, 10 * MB).unwrap();
    assert!(ask(10 * MB + 1).is_none());
    assert!(ask(10 * MB).is_some());
    assert!(ask(1).is_none());
}

#[test]
fn all_thumbnails_may_load_200_mb_a_day() {
    let t = TestStore::new();
    let feeds = feeds(12);
    let ask = |feed: Uuid, most| {
        t.start_request(feed, Background("a.example"), most, now())
            .unwrap()
    };
    for feed in &feeds[..10] {
        assert!(ask(*feed, 20 * MB).is_some());
    }
    assert!(ask(feeds[10], 1).is_none());
    // Icons do not wait for that, and do not use it up.
    let icon = t.start_request(feeds[10], Icon, 20 * MB, now()).unwrap();
    assert!(icon.is_some());
    t.change("DELETE FROM picture_request WHERE feed_id = x'00000000000000000000000000000001'");
    assert!(ask(feeds[11], 20 * MB).is_some());
}

#[test]
fn a_host_is_asked_1000_times_a_day_by_all_feeds_together() {
    let t = TestStore::new();
    let feeds = feeds(20);
    let ask = |n: usize, host| {
        t.start_request(feeds[n], Background(host), 1, now())
            .unwrap()
    };
    for n in 0..1_000 {
        assert!(ask(n % 17, "a.example").is_some(), "{n}");
    }
    assert!(ask(18, "a.example").is_none());
    // However it is written.
    assert!(ask(18, "A.example.").is_none());
    assert!(ask(18, "b.example").is_some());
}

#[test]
fn the_host_that_answered_counts_too() {
    let t = TestStore::new();
    let feeds = feeds(40);
    for n in 0..1_000 {
        let host = format!("{n}.evil.example");
        let request = t
            .start_request(feeds[n % 20], Background(&host), 1, now())
            .unwrap();
        t.end_request(request.unwrap(), Some("Victim.example"), 1)
            .unwrap();
    }
    let ask = |host| {
        t.start_request(feeds[30], Background(host), 1, now())
            .unwrap()
    };
    assert!(ask("victim.example").is_none());
    assert!(ask("other.example").is_some());
}

#[test]
fn an_icon_counts_for_its_feed_and_not_for_its_host() {
    let t = TestStore::new();
    let feed = Uuid::from_u128(1);
    let request = t
        .start_request(feed, Icon, 20 * MB, now())
        .unwrap()
        .unwrap();
    assert!(
        t.start_request(feed, Background("a.example"), 1, now())
            .unwrap()
            .is_none()
    );
    t.end_request(request, Some("a.example"), 5).unwrap();
    let named = "SELECT count(*) FROM picture_request WHERE named IS NULL AND answered IS NULL";
    assert_eq!(t.number(named), 1);
    assert!(
        t.start_request(feed, Background("a.example"), 1, now())
            .unwrap()
            .is_some()
    );
}

/// One place is left, and eight ask for it.
#[test]
fn requests_that_start_together_do_not_pass_a_limit() {
    let t = TestStore::new();
    let feed = Uuid::from_u128(1);
    let ask = || {
        t.start_request(feed, Background("a.example"), 1, now())
            .unwrap()
            .is_some()
    };
    for _ in 0..59 {
        assert!(ask());
    }
    let barrier = std::sync::Barrier::new(8);
    let started: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    usize::from(ask())
                })
            })
            .collect();
        threads.into_iter().map(|one| one.join().unwrap()).sum()
    });
    assert_eq!(started, 1);
}

/// So that a run need not try each job in vain.
#[test]
fn the_limit_that_is_full_has_a_name() {
    let t = TestStore::new();
    let feeds = feeds(30);
    let is_full = |feed: Uuid, purpose| t.what_is_full(feed, purpose, MB, now()).unwrap();
    assert_eq!(is_full(feeds[0], Background("a.example")), None);
    let start = |feed, host, most| {
        t.start_request(feed, Background(host), most, now())
            .unwrap()
    };
    assert!(start(feeds[0], "a.example", 20 * MB).is_some());
    assert_eq!(is_full(feeds[0], Background("b.example")), Some(Full::Feed));
    assert_eq!(is_full(feeds[0], Icon), Some(Full::Feed));
    for n in 0..999 {
        assert!(start(feeds[1 + n % 17], "a.example", 0).is_some());
    }
    assert_eq!(
        is_full(feeds[20], Background("A.example.")),
        Some(Full::Host)
    );
    assert_eq!(is_full(feeds[20], Background("b.example")), None);
    for feed in &feeds[18..27] {
        assert!(start(*feed, "b.example", 20 * MB).is_some());
    }
    assert_eq!(is_full(feeds[29], Background("b.example")), Some(Full::Day));
    assert_eq!(is_full(feeds[29], Icon), None, "an icon has room");
}

#[test]
fn an_edited_entry_does_not_reset_the_limits() {
    let t = TestStore::new();
    let feed = t.news();
    let ask = || {
        t.start_request(feed, Background("a.example"), 1, now())
            .unwrap()
    };
    for number in 0..60 {
        t.save(naming(
            entry(feed, 1),
            &format!("https://a.example/{number}.png"),
        ));
        assert!(ask().is_some());
        t.finish(&made(&format!("https://a.example/{number}.png"), number));
    }
    t.save(naming(entry(feed, 1), "https://a.example/60.png"));
    assert!(ask().is_none());
}

#[test]
fn leaving_a_feed_does_not_reset_the_limits() {
    let t = TestStore::new();
    let feed = t.news();
    let ask = || {
        t.start_request(feed, Background("a.example"), 20 * MB, now())
            .unwrap()
    };
    assert!(ask().is_some());
    t.remove_feed(feed).unwrap();
    t.news();
    assert!(ask().is_none());
    t.change("PRAGMA foreign_keys = OFF; DELETE FROM feed");
    assert!(ask().is_none(), "nor when it is gone altogether");
}

#[test]
fn a_request_that_never_ended_counts_in_full() {
    let t = TestStore::new();
    let feed = Uuid::from_u128(1);
    let start = now();
    let ask = |at| {
        t.start_request(feed, Background("a.example"), 20 * MB, at)
            .unwrap()
    };
    assert!(ask(start).is_some());
    assert!(ask(start + HOUR).is_none());
    assert!(ask(start + days(1)).is_some());
}

/// It neither lifts a limit nor keeps one for years.
#[test]
fn a_clock_that_is_set_back_keeps_the_limits_for_a_day() {
    let t = TestStore::new();
    let feed = Uuid::from_u128(1);
    let ahead = now() + days(4_000);
    let ask = |at| {
        t.start_request(feed, Background("a.example"), 20 * MB, at)
            .unwrap()
    };
    assert!(ask(ahead).is_some());
    assert!(ask(now()).is_none());
    assert!(ask(now() + days(1) + HOUR).is_some());
}

// Cleaning

impl TestStore {
    /// An article with a thumbnail of this age.
    fn pictured(&self, feed: Uuid, number: i64, file: u8, age: SignedDuration) -> Uuid {
        let article = self.save(entry(feed, number));
        let sql = "INSERT INTO thumbnail (article_id, source, version, asked, file, made_at)
            VALUES (?1, 'feed', 0, x'', ?2, ?3)";
        let made_at = Time(now() - age);
        self.conn()
            .execute(sql, params![Id(article), [file; 32], made_at])
            .unwrap();
        article
    }

    fn left(&self, most: usize) -> Vec<u8> {
        let files = self.expire_pictures(now() - days(30), most).unwrap();
        let mut files: Vec<_> = files.into_iter().map(|file| file[0]).collect();
        files.sort_unstable();
        files
    }
}

#[test]
fn saved_articles_and_the_20_newest_keep_their_pictures() {
    let t = TestStore::new();
    let feed = t.news();
    let old: Vec<_> = (1..=23)
        .map(|number| t.pictured(feed, number, number as u8, days(31)))
        .collect();
    t.set_saved(old[0], true).unwrap();
    let mut expected = vec![1];
    expected.extend(4..=23);
    assert_eq!(t.left(1_000), expected);
    // Nobody follows the feed any more, so only the saved one stays.
    t.remove_feed(feed).unwrap();
    assert_eq!(t.left(1_000), [1]);
    t.set_saved(old[0], false).unwrap();
    assert!(t.left(1_000).is_empty());
}

#[test]
fn a_picture_that_is_younger_than_30_days_stays() {
    let t = TestStore::new();
    let feed = t.news();
    t.pictured(feed, 1, 1, days(29));
    t.pictured(feed, 2, 2, days(31));
    t.remove_feed(feed).unwrap();
    assert_eq!(t.left(1_000), [1]);
}

/// The user saves a story, and what it shows is the article of another feed.
#[test]
fn a_saved_story_keeps_the_picture_of_what_it_shows() {
    let t = TestStore::new();
    let talk = t.follow("https://talk.example/feed", None);
    let mut item = entry(talk, 1);
    item.link = Some(url("https://news.example/1"));
    item.origin = Some(url("https://talk.example/"));
    let story = t.save(item);
    let news = t.news();
    t.pictured(news, 1, 7, days(31));
    assert_eq!(t.card_file(story), Some(7));
    t.set_saved(story, true).unwrap();
    t.remove_feed(news).unwrap();
    t.remove_feed(talk).unwrap();
    assert_eq!(t.left(1_000), [7]);
}

#[test]
fn a_file_of_two_rows_stays_until_both_are_gone() {
    let t = TestStore::new();
    let feed = t.news();
    let first = t.pictured(feed, 1, 7, days(31));
    let second = t.pictured(feed, 2, 7, days(31));
    t.set_saved(first, true).unwrap();
    t.set_saved(second, true).unwrap();
    t.remove_feed(feed).unwrap();
    assert_eq!(t.left(1_000), [7]);
    t.set_saved(first, false).unwrap();
    assert_eq!(t.left(1_000), [7]);
    t.set_saved(second, false).unwrap();
    assert!(t.left(1_000).is_empty());
}

#[test]
fn above_the_limit_the_oldest_go_first_and_saved_ones_last() {
    let t = TestStore::new();
    let feed = t.news();
    // The saved one is the oldest of all, and the next two are not among the newest of their feed.
    let saved = t.pictured(feed, 1, 1, days(9));
    t.pictured(feed, 2, 2, days(8));
    t.pictured(feed, 3, 3, days(1));
    for number in 4..=23 {
        t.pictured(feed, number, number as u8, days(7) - HOUR * number as i32);
    }
    t.set_saved(saved, true).unwrap();
    assert_eq!(t.left(23).len(), 23);
    let newest = 4..=23;
    assert_eq!(
        t.left(22),
        [1, 3].into_iter().chain(newest.clone()).collect::<Vec<_>>()
    );
    assert_eq!(
        t.left(21),
        [1].into_iter().chain(newest).collect::<Vec<_>>()
    );
    assert_eq!(t.left(2), [1, 23]);
    assert_eq!(t.left(1), [1]);
    assert!(t.left(0).is_empty());
}

#[test]
fn the_icon_of_a_left_feed_stays_for_undo_and_goes_after_30_days() {
    let t = TestStore::new();
    let feed = t.news();
    let job = t.icon(feed).unwrap();
    t.save_icon(&job, &made("https://news.example/a.ico", 7), now())
        .unwrap();
    t.remove_feed(feed).unwrap();
    assert_eq!(t.left(0), [7]);
    let later = now() + days(1);
    assert!(t.expire_pictures(later, 0).unwrap().is_empty());
    assert_eq!(t.number("SELECT count(*) FROM feed_icon"), 0);
}

// Size

/// 300 feeds with 100,000 articles, each with a picture of its own and a text of about 5,000 letters.
const LARGE: &str = "
    BEGIN;
    INSERT INTO feed (id, url, title)
        WITH RECURSIVE n (n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM n WHERE n < 300)
        SELECT CAST(printf('%016d', n) AS BLOB), 'https://feed-' || n || '.example/rss', 'Feed' FROM n;
    INSERT INTO subscription (id, feed_id, updated_at, device_id) SELECT id, id, '', x'' FROM feed;
    INSERT INTO fetch_state (feed_id, etag, failures) SELECT id, 'e', 0 FROM feed;
    CREATE TEMP TABLE entry AS
        WITH RECURSIVE n (n) AS (SELECT 0 UNION ALL SELECT n + 1 FROM n WHERE n < 99999)
        SELECT n AS number, CAST(printf('%016d', n) AS BLOB) AS id, n % 300 + 1 AS feed FROM n;
    INSERT INTO article (id, first_seen, sort_date, title, site_name, page_key)
        SELECT id, '2026-01-01T00:00:00.000000000Z',
            strftime('%Y-%m-%dT%H:%M:%S.000000000Z', '2026-01-01', number || ' minutes'),
            'Story ' || number, 'News', 'https://news.example/' || number
        FROM entry;
    INSERT INTO article_content
            (article_id, source, feed_version, metadata, block_format, blocks, text)
        SELECT id, 'feed', number,
            json_object('title', json_object('value', 'Story ' || number, 'origin', 'Feed'),
                'site_name', json_object('value', 'News', 'origin', 'Feed'),
                'image', json_object('value', 'https://a.example/' || number || '.png', 'origin', 'Feed')),
            1,
            json_array(
                json_object('id', 1, 'kind', json_object('Paragraph', json_object('text',
                    json_array(json_object('Text', hex(zeroblob(2500))))))),
                json_object('id', 2, 'kind', json_object('Image', json_object(
                    'src', 'https://a.example/in-' || number || '.png', 'alt', '',
                    'caption', json_array())))),
            hex(zeroblob(2500))
        FROM entry;
    INSERT INTO item (feed_id, item_key, article_id, link, fingerprint)
        SELECT feed.id, number, entry.id, 'https://news.example/' || number, 0
        FROM entry JOIN feed ON feed.rowid = entry.feed;
    DROP TABLE entry;
    COMMIT;";

#[test]
#[cfg_attr(debug_assertions, ignore = "measures a release build")]
fn pictures_of_100_000_articles_take_little_time() {
    use std::time::{Duration, Instant};

    use super::super::migrations::MIGRATIONS;
    use crate::test_folder::TestFolder;

    /// The best of several, because the computer may be busy.
    fn best<T>(mut work: impl FnMut() -> T) -> Duration {
        let mut once = || {
            let start = Instant::now();
            work();
            start.elapsed()
        };
        (0..7).map(|_| once()).min().unwrap()
    }

    let folder = TestFolder::new();
    let path = folder.join("test.db");
    let old = Store::open_with(&path, &MIGRATIONS[..13]).unwrap();
    old.conn().execute_batch(LARGE).unwrap();
    drop(old);

    let start = Instant::now();
    let store = Store::open(&path).unwrap();
    println!("migration, with its backup: {:?}", start.elapsed());
    let start = Instant::now();
    let mut longest = Duration::ZERO;
    let mut is_left = true;
    while is_left {
        let start = Instant::now();
        let waiting = "SELECT EXISTS (SELECT 1 FROM article WHERE pictures_of IS NULL)";
        merge::backlog(&mut store.conn(), 100).unwrap();
        is_left = store
            .conn()
            .query_row(waiting, [], |row| row.get(0))
            .unwrap();
        longest = longest.max(start.elapsed());
    }
    println!("backlog: {:?}, longest step {longest:?}", start.elapsed());

    let first = Instant::now();
    let jobs = store.thumbnail_jobs(now(), now()).unwrap();
    let first = first.elapsed();
    assert_eq!(jobs.len(), 300 * 20);
    let again = best(|| store.thumbnail_jobs(now(), now()).unwrap());
    for (number, job) in (0..).zip(&jobs) {
        let made = made(&format!("https://a.example/{number}.png"), number as u8);
        store.save_thumbnail(job, &made, now()).unwrap();
    }
    for job in store.icon_jobs(now()).unwrap() {
        store
            .save_icon(&job, &made("https://a.example/icon.png", 7), now())
            .unwrap();
    }
    let nothing_to_do = best(|| assert!(store.thumbnail_jobs(now(), now()).unwrap().is_empty()));
    println!("jobs: first {first:?}, again {again:?}, with nothing to do {nothing_to_do:?}");
    println!(
        "cleaning: {:?}",
        best(|| store.expire_pictures(now() - MONTH, 50_000).unwrap())
    );

    // Six pages of a feed that name one picture.
    let feed = jobs[0].feed;
    let pages = jobs.iter().filter(|job| job.feed == feed).take(6);
    let logo = made("https://news.example/logo.png", 7);
    let mut conn = store.conn();
    let tx = conn.transaction().unwrap();
    for job in pages {
        let Outcome::Made { address, file } = &logo else {
            unreachable!()
        };
        let page = ThumbnailJob {
            source: ContentSource::Page,
            ..job.clone()
        };
        let address = hash_of(address.as_str());
        note(&tx, &page, &address, Some((&address, file)), now()).unwrap();
    }
    let logos = best(|| drop_logos_of_pages(&tx, feed).unwrap());
    let left = "SELECT count(*) FROM thumbnail WHERE source = 'page' AND file IS NULL";
    let left: u32 = tx.query_row(left, [], |row| row.get(0)).unwrap();
    assert_eq!(left, 6);
    drop(tx);
    drop(conn);
    println!("logos of the pages of one feed: {logos:?}");

    let cards = best(|| assert!(store.latest(100).unwrap()[99].thumbnail.is_some()));
    let view = include_str!("../sql/009_merge.sql");
    let view = &view[view.find("CREATE VIEW article_card AS").unwrap()..];
    let view = view.replace(
        "AS important\n",
        "AS important, NULL AS icon, NULL AS thumbnail\n",
    );
    store
        .conn()
        .execute_batch("DROP VIEW article_card")
        .unwrap();
    store.conn().execute_batch(&view).unwrap();
    let before = best(|| assert!(store.latest(100).unwrap()[99].thumbnail.is_none()));
    println!("100 cards: {cards:?}, before {before:?}");

    // The first time cannot be repeated, so it may be what the computer was busy with.
    assert!(first < Duration::from_secs(1));
    assert!(again.max(nothing_to_do) < Duration::from_millis(300));
    assert!(cards < before + Duration::from_millis(10));
    assert!(logos < Duration::from_millis(10));
}

#[test]
fn card_pictures_are_those_of_the_list() {
    let store = TestStore::new();
    let feed = store.news();
    store.load_icon(feed, 7);
    // More than are read at a time.
    let articles: Vec<_> = (0..130)
        .map(|n| {
            store.save(naming(
                entry(feed, n),
                &format!("https://news.example/{n}.png"),
            ))
        })
        .collect();
    for job in store.thumbnails() {
        let number = articles.iter().position(|id| *id == job.article).unwrap();
        let outcome = made(&format!("https://news.example/{number}.png"), number as u8);
        store.save_thumbnail(&job, &outcome, now()).unwrap();
    }
    let asked: Vec<_> = articles.iter().copied().chain([Uuid::now_v7()]).collect();
    let mut found = store.card_pictures(&asked).unwrap();
    found.sort_by_key(|card| card.id);
    let cards = store
        .latest(200)
        .unwrap()
        .into_iter()
        .map(|card| CardPictures {
            id: card.id,
            site: card.site,
            icon: card.icon,
            thumbnail: card.thumbnail,
        });
    let mut cards: Vec<_> = cards.collect();
    cards.sort_by_key(|card| card.id);
    assert_eq!(found, cards);
    assert_eq!(
        found.iter().filter(|card| card.thumbnail.is_some()).count(),
        20
    );
    assert!(found.iter().all(|card| card.icon == Some([7; 32])));

    let mut settings = store.settings().unwrap();
    settings.list_pictures = false;
    store.save_settings(&settings).unwrap();
    let found = store.card_pictures(&asked).unwrap();
    assert!(
        found
            .iter()
            .all(|card| card.icon.is_some() && card.thumbnail.is_none())
    );
    assert_eq!(store.card_pictures(&[]).unwrap(), []);
}

/// A list is drawn while a refresh writes.
#[test]
fn card_pictures_wait_for_nobody_who_writes() {
    let store = TestStore::new();
    let (send, answer) = std::sync::mpsc::channel();
    let busy = store.hold();
    std::thread::scope(|scope| {
        let store = &store;
        scope.spawn(move || send.send(store.card_pictures(&[Uuid::now_v7()]).is_ok()));
        let answer = answer.recv_timeout(std::time::Duration::from_secs(20));
        drop(busy);
        assert_eq!(answer, Ok(true));
    });
}

// In view

impl TestStore {
    fn seen(&self, cards: &[Uuid]) -> Vec<ThumbnailJob> {
        self.seen_at(cards, now())
    }

    fn seen_at(&self, cards: &[Uuid], at: Timestamp) -> Vec<ThumbnailJob> {
        self.jobs_in_view(cards, at - HOUR, at).unwrap()
    }

    fn wanted_in_view(&self, cards: &[Uuid]) -> Vec<String> {
        shown(&self.seen(cards))
    }

    /// Brings 20 newer articles, so that those before are no longer among the newest of the feed.
    fn bury(&self, feed: Uuid) {
        let first = 1_000 * (1 + self.feeds().unwrap().len() as i64);
        for number in first..first + 20 {
            let mut item = entry(feed, number);
            item.link = Some(url(&format!("https://{feed}.example/{number}")));
            self.save(item);
        }
    }

    /// So many articles, the oldest first, each with a picture of its own.
    fn save_many(&self, feed: Uuid, count: i64) -> Vec<Uuid> {
        let save = |n| {
            self.save(naming(
                entry(feed, n),
                &format!("https://a.example/{n}.png"),
            ))
        };
        (1..=count).map(save).collect()
    }
}

/// Why older articles had none: after a refresh only the 20 newest are looked at, however often.
#[test]
fn an_older_article_gets_its_picture_when_it_is_in_view() {
    let t = TestStore::new();
    let all = t.save_many(t.news(), 25);
    for job in t.thumbnails() {
        t.save_thumbnail(&job, &made("https://a.example/x.png", 1), now())
            .unwrap();
    }
    assert!(t.wanted().is_empty(), "nothing else would ever come");
    let without = all.iter().filter(|one| t.card_file(**one).is_none());
    assert_eq!(without.copied().collect::<Vec<_>>(), all[..5]);
    // In the order of the cards. The one that has its picture is not asked for.
    assert_eq!(
        t.wanted_in_view(&[all[3], all[10], all[0]]),
        ["https://a.example/4.png", "https://a.example/1.png"]
    );
    let job = t.seen(&all[..1]).remove(0);
    t.save_thumbnail(&job, &made("https://a.example/1.png", 7), now())
        .unwrap();
    assert_eq!(t.card_file(all[0]), Some(7));
    assert!(t.wanted_in_view(&all[..1]).is_empty());
}

/// From before the pictures existed: whose they are is worked out first, and then they are as any other.
#[test]
fn an_old_article_from_before_014_gets_its_picture_after_the_backlog() {
    let t = TestStore::new();
    let all = t.save_many(t.news(), 25);
    t.change("UPDATE article SET pictures_of = NULL");
    assert!(t.wanted_in_view(&all).is_empty());
    while t.catch_up(10).unwrap() {}
    assert_eq!(t.wanted_in_view(&all).len(), 5);
}

/// The background waits for the next day, and scrolling has room of its own.
#[test]
fn a_full_day_of_the_background_leaves_room_for_what_is_in_view() {
    let t = TestStore::new();
    let feed = t.news();
    for feed in feeds(10) {
        let all = Background("a.example");
        assert!(
            t.start_request(feed, all, 20 * MB, now())
                .unwrap()
                .is_some()
        );
    }
    let ask = |purpose| t.start_request(feed, purpose, MB, now()).unwrap();
    assert!(ask(Background("a.example")).is_none());
    assert!(ask(InView("a.example")).is_some());
}

#[test]
fn a_picture_that_went_after_30_days_comes_back_in_view_and_stays_for_30_more() {
    let t = TestStore::new();
    let all = t.save_many(t.news(), 21);
    let load = |at| {
        let job = t.seen_at(&all[..1], at).remove(0);
        let made = made("https://a.example/1.png", 7);
        t.save_thumbnail(&job, &made, at).unwrap();
    };
    let clean = |at: Timestamp| t.expire_pictures(at - days(30), 1_000).unwrap().len();
    let start = now();
    load(start);
    assert_eq!(clean(start + days(1)), 1, "not the next day");
    assert_eq!(clean(start + days(29)), 1);
    assert_eq!(clean(start + days(31)), 0);
    load(start + days(31));
    assert_eq!(clean(start + days(60)), 1);
}

#[test]
fn above_the_limit_what_was_loaded_last_stays() {
    let t = TestStore::new();
    let feed = t.news();
    let old = t.pictured(feed, 1, 1, days(20));
    t.pictured(feed, 2, 2, SignedDuration::ZERO);
    for number in 3..=22 {
        t.pictured(feed, number, number as u8, days(25));
    }
    assert_eq!(t.left(21), (2..=22).collect::<Vec<_>>());
    assert_eq!(t.card_file(old), None);
}

/// Scrolling up and down must not ask a server that is down each time.
#[test]
fn what_failed_is_tried_again_after_an_hour_and_the_third_time_is_the_last() {
    let t = TestStore::new();
    let all = t.save_many(t.news(), 21);
    let mut at = now();
    for _ in 0..3 {
        let jobs = t.seen_at(&all[..1], at);
        t.save_thumbnail(&jobs[0], &Outcome::Failed, at).unwrap();
        let later = |minutes| {
            let at = at + SignedDuration::from_mins(minutes);
            t.seen_at(&all[..1], at).len()
        };
        assert_eq!(later(0), 0);
        assert_eq!(later(59), 0);
        at += SignedDuration::from_mins(61);
    }
    assert!(t.seen_at(&all[..1], at + days(20)).is_empty());
}

#[test]
fn a_page_without_a_picture_is_asked_once() {
    let t = TestStore::new();
    let feed = t.news();
    let all: Vec<_> = (1..=21).map(|n| t.save(entry(feed, n))).collect();
    let job = t.seen(&all[..1]).remove(0);
    assert_eq!(
        shown(std::slice::from_ref(&job)),
        ["page https://news.example/1"]
    );
    t.save_thumbnail(&job, &Outcome::Nothing, now()).unwrap();
    assert!(t.wanted_in_view(&all[..1]).is_empty());
}

/// Those of old articles may lack what the new ones have.
#[test]
fn useless_pages_of_old_articles_end_only_the_asking_for_more_of_them() {
    let t = TestStore::new();
    let feed = t.news();
    let all: Vec<_> = (1..=40).map(|n| t.save(entry(feed, n))).collect();
    let jobs = t.seen(&all[..10]);
    assert_eq!(jobs.len(), USELESS, "not all of them at once");
    for job in &jobs {
        t.save_thumbnail(job, &Outcome::Nothing, now()).unwrap();
    }
    assert!(t.wanted_in_view(&all[..20]).is_empty());
    // They say nothing about the newest.
    let jobs = t.thumbnails();
    assert_eq!(jobs.len(), USELESS);
    // Pages with pictures open the way for the old ones too.
    for (n, job) in (0..2).zip(&jobs) {
        let made = made(&format!("https://news.example/{n}.png"), n);
        t.save_thumbnail(job, &made, now()).unwrap();
    }
    assert!(!t.wanted_in_view(&all[..20]).is_empty());
}

/// The rule for the newest holds here as well.
#[test]
fn a_feed_whose_pages_are_useless_is_not_asked_for_those_in_view() {
    let t = TestStore::new();
    let feed = t.news();
    let all: Vec<_> = (1..=30).map(|n| t.save(entry(feed, n))).collect();
    assert!(!t.wanted_in_view(&all[..10]).is_empty());
    for job in t.thumbnails() {
        t.save_thumbnail(&job, &Outcome::Nothing, now()).unwrap();
    }
    assert!(t.wanted_in_view(&all[..10]).is_empty());
}

#[test]
fn a_logo_of_the_newest_is_none_for_an_old_article_either() {
    let t = TestStore::new();
    let feed = t.news();
    let logo = "https://a.example/logo.png";
    let first = t.save(naming(entry(feed, 1), logo));
    for number in 2..=21 {
        t.save(naming(entry(feed, number), logo));
    }
    assert_eq!(t.wanted_in_view(&[first]), ["page https://news.example/1"]);
}

/// A script in the UI may name anything.
#[test]
fn only_articles_in_a_list_of_the_user_are_asked_for() {
    let t = TestStore::new();
    let unknown = Uuid::from_u128(1);
    assert!(t.wanted_in_view(&[unknown]).is_empty());
    let feed = t.news();
    let left = t.save(naming(entry(feed, 1), "https://a.example/1.png"));
    t.bury(feed);
    assert_eq!(t.wanted_in_view(&[left, unknown, left]).len(), 1);
    t.remove_feed(feed).unwrap();
    assert!(t.wanted_in_view(&[left]).is_empty());
}

#[test]
fn a_story_in_view_gets_the_picture_of_what_it_shows() {
    let t = TestStore::new();
    let feed = t.news();
    let news = t.save(naming(entry(feed, 1), "https://a.example/news.png"));
    let talk = t.follow("https://talk.example/feed", None);
    let mut item = naming(entry(talk, 1), "https://a.example/talk.png");
    item.link = Some(url("https://news.example/1"));
    item.origin = Some(url("https://talk.example/"));
    let other = t.save(item);
    let lead = t.latest(10).unwrap()[0].id;
    t.bury(feed);
    t.bury(talk);
    let member = if lead == news { other } else { news };
    assert_eq!(t.wanted_in_view(&[lead]), ["https://a.example/news.png"]);
    assert!(t.wanted_in_view(&[member]).is_empty(), "it is no card");
}

#[test]
fn what_a_thumbnail_may_not_ask_is_not_asked_in_view() {
    let t = TestStore::new();
    // At home.
    let home = t.follow("http://192.168.1.10/feed", Some("https://news.example/"));
    let mut item = naming(entry(home, 1), "https://a.example/a.png");
    item.origin = Some(url("http://192.168.1.10/"));
    let at_home = t.save(item);
    // A picture at home, and a page on the site of somebody else.
    let mut item = naming(entry(t.news(), 2), "http://192.168.1.1/admin.png");
    item.link = Some(url("https://bank.example/account"));
    let leads_home = t.save(item);
    let allowed = t.save(naming(entry(t.news(), 4), "https://a.example/b.png"));
    // Many share this service, which allows only its feeds.
    let shared = t.follow("https://ana.substack.com/feed", None);
    let mut item = entry(shared, 3);
    item.link = Some(url("https://ana.substack.com/p/1"));
    item.origin = Some(url("https://ana.substack.com/"));
    let on_service = t.save(item);
    for feed in [home, t.news(), shared] {
        t.bury(feed);
    }
    assert_eq!(
        t.wanted_in_view(&[at_home, leads_home, on_service, allowed]),
        ["https://a.example/b.png"]
    );
}

#[test]
fn without_pictures_in_lists_none_is_asked_for_in_view() {
    let t = TestStore::new();
    let all = &t.save_many(t.news(), 21)[..1];
    assert!(!t.wanted_in_view(all).is_empty());
    let mut settings = t.settings().unwrap();
    settings.list_pictures = false;
    t.save_settings(&settings).unwrap();
    assert!(t.wanted_in_view(all).is_empty());
}

#[test]
fn in_view_a_minute_and_a_day_have_limits() {
    let t = TestStore::new();
    let feeds = feeds(6);
    let start = now();
    let ask = |n: usize, at: Timestamp| {
        let host = format!("{}.example", n % 7);
        let request = t.start_request(feeds[n % 6], InView(&host), 1, at).unwrap();
        request.inspect(|request| t.end_request(*request, None, 1).unwrap())
    };
    let wait = |requests, at| t.wait_in_view(requests, at).unwrap();
    for n in 0..200 {
        assert_eq!(wait(1, start), None);
        assert!(ask(n, start).is_some(), "{n}");
    }
    assert_eq!(wait(1, start), Some(MINUTE));
    assert!(ask(0, start).is_none());
    let full = t.what_is_full(feeds[0], InView("x.example"), 1, start);
    assert_eq!(full.unwrap(), Some(Full::Minute));
    let background = t.start_request(feeds[0], Background("0.example"), 1, start);
    assert!(background.unwrap().is_some(), "it has its own");
    assert_eq!(wait(1, start + MINUTE / 2), Some(MINUTE / 2));
    assert_eq!(wait(200, start + MINUTE), None);
    for n in 200..3_000 {
        assert!(ask(n, start + MINUTE * (n / 200) as i32).is_some(), "{n}");
    }
    let late = start + HOUR;
    assert!(ask(0, late).is_none());
    let full = t.what_is_full(feeds[0], InView("x.example"), 1, late);
    assert_eq!(full.unwrap(), Some(Full::Day));
    assert!(ask(0, start + days(1) + HOUR).is_some());
}

#[test]
fn in_view_a_feed_a_host_and_all_together_have_limits() {
    let t = TestStore::new();
    let feeds = feeds(6);
    let start = now();
    let ask = |feed: Uuid, host, most, n: i32| {
        let request = t.start_request(feed, InView(host), most, start + MINUTE * (n / 200));
        request.unwrap()
    };
    for n in 0..600 {
        assert!(ask(feeds[0], "a.example", 0, n).is_some());
    }
    assert!(ask(feeds[0], "b.example", 0, 600).is_none());
    for n in 600..1_000 {
        let host = ["a.example", "A.example."][n as usize % 2];
        assert!(ask(feeds[1], host, 0, n).is_some());
    }
    assert!(ask(feeds[2], "a.example", 0, 1_000).is_none());
    assert!(ask(feeds[2], "b.example", 100 * MB, 1_000).is_some());
    assert!(ask(feeds[2], "b.example", 1, 1_000).is_none());
    for feed in &feeds[3..6] {
        assert!(ask(*feed, "b.example", 100 * MB, 1_000).is_some());
    }
    assert!(ask(feeds[1], "b.example", 1, 1_000).is_none(), "400 MB");
    // The background of the same feed and host has all of its own.
    let background = Background("a.example");
    let request = t.start_request(feeds[0], background, 20 * MB, start + MINUTE * 5);
    assert!(request.unwrap().is_some());
}

#[test]
fn in_view_the_host_that_answered_counts_too() {
    let t = TestStore::new();
    let feeds = feeds(3);
    let start = now();
    let ask = |n: usize, host: &str| {
        let at = start + MINUTE * (n / 200) as i32;
        t.start_request(feeds[n % 3], InView(host), 1, at).unwrap()
    };
    for n in 0..1_000 {
        let request = ask(n, &format!("{n}.evil.example")).unwrap();
        t.end_request(request, Some("Victim.example"), 1).unwrap();
    }
    assert!(ask(1_000, "victim.example").is_none());
    assert!(ask(1_000, "other.example").is_some());
}

/// They wait for the background, whatever keeps it: its site would learn that somebody looked.
#[test]
fn the_newest_and_saved_articles_are_never_asked_for_because_they_are_in_view() {
    let t = TestStore::new();
    let feed = t.news();
    let all = t.save_many(feed, 30);
    assert_eq!(t.wanted_in_view(&all).len(), 10);
    assert!(t.wanted_in_view(&all[10..]).is_empty());
    for job in t.thumbnails() {
        t.save_thumbnail(&job, &Outcome::Failed, now()).unwrap();
    }
    assert!(t.seen_at(&all[10..], now() + HOUR * 2).is_empty());
    t.set_saved(all[0], true).unwrap();
    assert!(t.wanted_in_view(&all[..1]).is_empty());
    assert!(t.wanted().contains(&"https://a.example/1.png".to_owned()));
    t.set_saved(all[0], false).unwrap();
    assert_eq!(t.wanted_in_view(&all[..1]).len(), 1);
}

#[test]
fn what_is_old_in_one_feed_and_new_in_another_waits_for_the_background() {
    let t = TestStore::new();
    let feed = t.news();
    let old = t.save(naming(entry(feed, 1), "https://a.example/1.png"));
    t.bury(feed);
    let other = t.follow("https://news.example/other", None);
    assert_eq!(t.wanted_in_view(&[old]).len(), 1);
    let copy = "INSERT INTO item (feed_id, item_key, article_id, link, fingerprint)
                SELECT ?1, item_key, article_id, link, fingerprint FROM item WHERE article_id = ?2";
    let copied = t.conn().execute(copy, params![Id(other), Id(old)]);
    assert_eq!(copied.unwrap(), 1);
    assert!(t.wanted_in_view(&[old]).is_empty());
}

/// The clock was ahead, and somebody set it back.
#[test]
fn requests_from_the_future_hold_the_view_back_for_a_minute_at_most() {
    let t = TestStore::new();
    let start = now();
    for _ in 0..200 {
        let request = t.start_request(Uuid::from_u128(1), InView("a.example"), 0, start + HOUR * 5);
        assert!(request.unwrap().is_some());
    }
    assert_eq!(
        t.wait_in_view(1, start).unwrap(),
        Some(MINUTE),
        "they still count"
    );
    assert_eq!(t.wait_in_view(1, start + MINUTE).unwrap(), None);
}

/// No longer one of the newest, so only the whole feed tells what it is.
#[test]
fn an_address_that_many_old_articles_share_is_a_logo_too() {
    let t = TestStore::new();
    let feed = t.news();
    let logo = "https://a.example/old-logo.png";
    let old: Vec<_> = (1..=40)
        .map(|n| t.save(naming(entry(feed, n), logo)))
        .collect();
    let twice = [41, 42].map(|n| t.save(naming(entry(feed, n), "https://a.example/two.png")));
    let own = t.save(naming(entry(feed, 43), "https://a.example/43.png"));
    let in_text = "https://a.example/in-text.png";
    let texts = [44, 45, 46].map(|number| {
        let blocks = vec![picture(1, in_text)];
        t.save(NewItem {
            blocks,
            ..entry(feed, number)
        })
    });
    t.bury(feed);
    let wanted = t.wanted_in_view(&[&old[..], &twice[..], &[own], &texts].concat());
    assert!(!wanted.contains(&logo.to_owned()));
    assert!(!wanted.contains(&in_text.to_owned()));
    assert_eq!(
        wanted.iter().filter(|one| one.ends_with("two.png")).count(),
        2
    );
    assert!(wanted.contains(&"https://a.example/43.png".to_owned()));
}

/// While it waits, newer ones may go, or the feed may bring it again.
#[test]
fn what_is_saved_or_becomes_one_of_the_newest_is_for_the_background() {
    let t = TestStore::new();
    let feed = t.news();
    let all = t.save_many(feed, 21);
    let is = |article| t.is_for_background(article).unwrap();
    assert!(!is(all[0]));
    assert!(is(all[1]) && is(all[20]));
    t.set_saved(all[0], true).unwrap();
    assert!(is(all[0]));
    t.set_saved(all[0], false).unwrap();
    assert!(!is(all[0]));
    let later = "UPDATE article SET sort_date = '2999-01-01T00:00:00.000000000Z' WHERE id = ?1";
    t.conn().execute(later, [Id(all[0])]).unwrap();
    assert!(is(all[0]));
    assert!(!is(all[1]));
    t.remove_feed(feed).unwrap();
    assert!(!is(all[0]), "nobody loads it");
}
