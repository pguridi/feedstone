//! Days with a large library and chosen topics, through the commands. Nobody waits for a day to pass and no clock is
//! changed: all that the app has stored becomes a day older instead. The feeds have addresses of the catalogue, but
//! every name leads to a server on this computer.

use std::{collections::HashSet, fmt::Write, fs, ops::Range, sync::Arc};

use feedstone_core::catalogue::{self, CatalogueFeed, Rhythm};
use jiff::{SignedDuration, Timestamp, fmt::rfc2822, tz::TimeZone};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{Value, json};

use crate::{
    common::{Folder, Setup, new_server, rss, until},
    web::Web,
};

/// For how many hours an article can be picked.
const RECENT: i64 = 3 * 24;
const CHOSEN: [&str; 4] = ["programming", "science", "books", "food"];

struct Feed {
    /// Without `http://`.
    address: String,
    title: String,
    /// The hours from one article to the next one.
    pause: i64,
    is_known: bool,
}

/// An app with feeds that go on posting. `now` counts the hours since the library began.
struct Library {
    app: Option<Setup>,
    web: Arc<Web>,
    feeds: Vec<Feed>,
    /// The ID that the app gave each feed.
    ids: Vec<String>,
    start: Timestamp,
    now: i64,
    /// The `now` of the last refresh that had a network.
    refreshed: i64,
    is_offline: bool,
}

/// An article of the daily set, as Home shows it.
#[derive(Clone, Debug, PartialEq)]
struct Pick {
    id: String,
    feed: usize,
    /// When it was posted.
    hour: i64,
    reason: Value,
}

type Set = Vec<Pick>;

/// 200 of the whole catalogue, and 30 that it does not know.
fn feeds() -> Vec<Feed> {
    let is_plain = |feed: &&CatalogueFeed| feed.url.query().is_none();
    let known: Vec<_> = catalogue::feeds().iter().filter(is_plain).collect();
    let some = (0..200).map(|n| known[n * known.len() / 200]);
    let some = some.map(|feed| Feed {
        address: format!("{}{}", feed.url.host_str().unwrap(), feed.url.path()),
        title: feed.id.clone(),
        pause: match feed.rhythm {
            Rhythm::ManyDaily => 4,
            Rhythm::Daily => 24,
            _ => 7 * 24,
        },
        is_known: true,
    });
    let mut feeds: Vec<_> = some.collect();
    feeds.extend((0..30).map(|n| Feed {
        address: format!("mine{n}.example/feed"),
        title: format!("mine{n}"),
        pause: 24,
        is_known: false,
    }));
    feeds
}

impl Library {
    /// 230 feeds, imported from a file. The user has not opened Home yet.
    fn new() -> Library {
        let web = Web::new();
        let mut library = Library {
            app: None,
            web,
            feeds: feeds(),
            ids: vec![],
            start: Timestamp::now(),
            now: 0,
            refreshed: -RECENT,
            is_offline: false,
        };
        library.publish();
        let app = library.open(Folder::new());
        let mut list = String::from("<opml version=\"2.0\"><body>");
        for Feed { address, title, .. } in &library.feeds {
            write!(
                list,
                "<outline text=\"{title}\" xmlUrl=\"http://{address}\"/>"
            )
            .unwrap();
        }
        let file = app.folder.0.join("feeds.opml");
        fs::write(&file, list + "</body></opml>").unwrap();
        app.dialogs.choose(&file);
        let report = app.call("import_feeds", json!({})).unwrap();
        assert_eq!(report["added"], 230);
        app.call("refresh", json!({})).unwrap();
        let known = app.call("feeds", json!({})).unwrap();
        let known = known.as_array().unwrap();
        let id_of = |feed: &Feed| {
            let mut known = known.iter();
            let found = known.find(|one| one["title"] == feed.title.as_str());
            let found = found.unwrap_or_else(|| panic!("{}", feed.title));
            assert_eq!(found["lastError"], json!(null), "{}", feed.title);
            assert_eq!(
                !found["topics"].as_array().unwrap().is_empty(),
                feed.is_known
            );
            found["id"].as_str().unwrap().to_owned()
        };
        library.ids = library.feeds.iter().map(id_of).collect();
        library.app = Some(app);
        library.refreshed = 0;
        library
    }

    fn open(&self, folder: Folder) -> Setup {
        let app = Setup::with(folder, self.web.fetcher(), new_server(), || Ok(()));
        until("the first look ends", || app.changes() > 0);
        app
    }

    fn app(&self) -> &Setup {
        self.app.as_ref().unwrap()
    }

    fn call(&self, command: &str, args: Value) -> Value {
        let answer = self.app().call(command, args);
        answer.unwrap_or_else(|error| panic!("{command}: {error}"))
    }

    fn restart(&mut self) {
        let folder = self.app.take().unwrap().close();
        self.app = Some(self.open(folder));
    }

    /// When a feed posted during these hours. Two feeds never do at the same moment.
    fn posts(&self, feed: usize, hours: Range<i64>) -> Vec<i64> {
        let pause = self.feeds[feed].pause;
        let first = feed as i64 * 37 % pause;
        let all = hours.filter(|hour| (hour - first).rem_euclid(pause) == 0);
        all.collect()
    }

    /// Each feed lists what is new since the last refresh, but at least its newest article.
    fn publish(&self) {
        for (number, Feed { address, title, .. }) in self.feeds.iter().enumerate() {
            let mut items = String::new();
            let mut hours = self.posts(number, self.refreshed..self.now);
            if hours.is_empty() {
                hours.extend(self.posts(number, self.now - 7 * 24..self.now).pop());
            }
            for hour in hours {
                // What is stored has become older by `now` hours.
                let hours = SignedDuration::from_hours(hour - self.now);
                let date = self.start + hours + SignedDuration::from_secs(600 + number as i64);
                let date = rfc2822::to_string(&date.to_zoned_datetime(TimeZone::UTC)).unwrap();
                write!(
                    items,
                    "<item><guid isPermaLink=\"false\">{hour}</guid><title>{title} {hour}</title>\
                     <pubDate>{date}</pubDate><description>Text</description></item>"
                )
                .unwrap();
            }
            self.web
                .serve(address, "application/rss+xml", rss(title, &items));
        }
    }

    /// Time passes: everything stored is so many hours older, and its days are so many days earlier.
    /// The app starts again, because what a running one remembers, such as when a site answered last, stays new.
    /// Dates inside JSON stay as they are, so an entry that is listed again counts as edited.
    fn pass(&mut self, hours: i64, days: i64) {
        let folder = self.app.take().unwrap().close();
        let database = folder.0.join("feedstone.db");
        let mut sql = Connection::open(database).unwrap();
        let tx = sql
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        let columns: Vec<(String, String)> = {
            let all =
                "SELECT t.name, c.name FROM pragma_table_list AS t, pragma_table_xinfo(t.name) AS c
                WHERE t.schema = 'main' AND t.type = 'table' AND t.name NOT LIKE 'sqlite_%'
                    AND c.type = 'TEXT' AND c.hidden = 0";
            let mut all = tx.prepare(all).unwrap();
            let all = all.query_map([], |row| Ok((row.get(0)?, row.get(1)?)));
            all.unwrap().map(Result::unwrap).collect()
        };
        let day = "[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]";
        for (table, column) in columns {
            let time = format!(
                "UPDATE \"{table}\" SET \"{column}\" = strftime('%Y-%m-%dT%H:%M:%S', substr(\"{column}\", 1, 19), \
                 '-{hours} hours') || substr(\"{column}\", 20) WHERE \"{column}\" GLOB '{day}T*Z'"
            );
            tx.execute(&time, []).unwrap();
            // Far away and back, because no two rows may have the same day in between.
            for change in [format!("-{} days", 9_999 + days), "+9999 days".into()] {
                let date = format!(
                    "UPDATE \"{table}\" SET \"{column}\" = date(\"{column}\", '{change}')
                     WHERE \"{column}\" GLOB '{day}'"
                );
                tx.execute(&date, []).unwrap();
            }
        }
        tx.commit().unwrap();
        drop(sql);
        self.now += hours;
        self.publish();
        self.app = Some(self.open(folder));
    }

    fn place(&self, feed: &Value) -> usize {
        let place = self.ids.iter().position(|id| feed == id.as_str());
        place.unwrap()
    }

    fn set_of(&self, home: &Value) -> Set {
        let cards = home["priority"].as_array().unwrap().iter();
        let set = cards.map(|card| {
            let (_, hour) = card["title"].as_str().unwrap().rsplit_once(' ').unwrap();
            Pick {
                id: card["id"].as_str().unwrap().to_owned(),
                feed: self.place(&card["feeds"][0]),
                hour: hour.parse().unwrap(),
                reason: card["reason"].clone(),
            }
        });
        let mut set: Set = set.collect();
        set.sort_by_key(|pick| (pick.feed, pick.hour));
        set
    }

    fn home(&self) -> Set {
        self.set_of(&self.app().home())
    }

    fn set_offline(&mut self, is_offline: bool) {
        self.web.set_offline(is_offline);
        self.is_offline = is_offline;
    }

    fn refresh(&mut self) {
        self.call("refresh", json!({}));
        if !self.is_offline {
            self.refreshed = self.now;
        }
    }

    fn mark(&self, name: &str, article: &str) {
        self.call(&format!("set_{name}"), json!({ "id": article, name: true }));
    }

    fn make_important(&self, feeds: impl IntoIterator<Item = usize>) {
        for feed in feeds {
            let args = json!({ "id": self.ids[feed], "important": true });
            self.call("set_feed_important", args);
        }
    }
}

fn has(set: &Set, pick: &Pick) -> bool {
    set.iter().any(|one| one.id == pick.id)
}

fn is_important(pick: &Pick) -> bool {
    pick.reason["code"] == "important_feed"
}

impl Library {
    /// What came since yesterday from the feeds that count: how many articles, and from how many feeds.
    fn news(&self, eligible: &[usize]) -> (usize, usize) {
        let counts = eligible
            .iter()
            .map(|feed| self.posts(*feed, self.now - 24..self.now).len());
        let counts: Vec<_> = counts.filter(|count| *count > 0).collect();
        (counts.iter().sum(), counts.len())
    }

    /// Both sides have half of the ten places, and no feed of a topic has two. What it prints is for the table in the
    /// plan of phase 2a.
    fn check(&self, name: &str, set: &Set) {
        let new = set.iter().filter(|pick| pick.hour >= self.now - 24).count();
        let eligible = self.eligible();
        let (articles, feeds) = self.news(&eligible);
        let (important, of_topics): (Vec<_>, Vec<_>) =
            set.iter().partition(|pick| is_important(pick));
        let different: HashSet<_> = of_topics.iter().map(|pick| pick.feed).collect();
        let shown: Vec<_> = set
            .iter()
            .map(|pick| &self.feeds[pick.feed].title)
            .collect();
        println!(
            "{name}: {} + {}, {new} since yesterday, of {articles} from {feeds} feeds. {shown:?}",
            important.len(),
            of_topics.len(),
        );
        assert_eq!((important.len(), of_topics.len()), (5, 5), "{name}");
        assert_eq!(different.len(), 5, "{name}");
        assert!(
            set.iter().all(|pick| eligible.contains(&pick.feed)),
            "{name}"
        );
        assert!(
            set.iter()
                .all(|pick| pick.hour >= self.now - RECENT - 24 * 2),
            "{name}"
        );
    }

    /// Later in the day more arrives, and changes nothing.
    fn stays(&mut self, set: &Set) {
        self.pass(3, 0);
        self.refresh();
        assert_eq!(self.home(), *set);
    }

    /// The user finishes seven, and sleeps until the next morning.
    fn sleep(&mut self, set: &Set, hours: i64) {
        for pick in &set[..7] {
            self.mark("done", &pick.id);
        }
        self.pass(hours, 1);
    }

    fn eligible(&self) -> Vec<usize> {
        let feeds = self.call("feeds", json!({}));
        let chosen = self.call("topics", json!({}))["chosen"].clone();
        let chosen = chosen.as_array().unwrap().clone();
        let is_chosen = |topic: &Value| {
            let id = topic.as_str().unwrap();
            let above = catalogue::topic(id).unwrap().parent.as_deref();
            chosen.contains(topic) || above.is_some_and(|above| chosen.contains(&json!(above)))
        };
        let counts = |feed: &&Value| {
            feed["important"] == true || feed["topics"].as_array().unwrap().iter().any(is_chosen)
        };
        let counting = feeds.as_array().unwrap().iter().filter(counts);
        counting.map(|feed| self.place(&feed["id"])).collect()
    }
}

#[test]
fn seven_mornings_with_230_feeds() {
    let mut library = Library::new();
    library.call("set_topics", json!({ "ids": CHOSEN }));
    let loud = library
        .feeds
        .iter()
        .position(|feed| feed.pause == 4)
        .unwrap();
    library.make_important([loud, 200, 201, 202]);
    let by_hand = json!({ "id": library.ids[203], "topic": { "type": "topic", "id": "rust" } });
    library.call("set_feed_topic", by_hand);
    let eligible = library.eligible();
    assert!(eligible.contains(&203) && !eligible.contains(&204));

    // Opened just after a refresh, so nothing changes later. The one of the import was before the topics.
    library.refresh();
    let set = library.home();
    library.check("1, after the refresh", &set);
    library.stays(&set);

    // Opened before the refresh.
    library.sleep(&set, 21);
    let early = library.home();
    library.refresh();
    let set = library.home();
    library.check("2, before the refresh", &set);
    assert!(set.iter().any(|pick| !has(&early, pick)));
    library.stays(&set);

    // Without a network until noon.
    library.sleep(&set, 21);
    library.set_offline(true);
    let early = library.home();
    library.refresh();
    library.pass(4, 0);
    library.refresh();
    assert_eq!(library.home(), early);
    library.set_offline(false);
    library.refresh();
    let set = library.home();
    library.check("3, offline until noon", &set);
    assert!(set.iter().any(|pick| !has(&early, pick)));
    library.stays(&set);

    // The refresh finds some of them opened, saved and finished.
    library.sleep(&set, 17);
    let early = library.home();
    let today: Vec<_> = early.iter().filter(|pick| !has(&set, pick)).collect();
    library.call("open_article", json!({ "id": today[0].id, "asked": true }));
    library.mark("saved", &today[1].id);
    library.mark("done", &today[2].id);
    library.refresh();
    let mut set = library.home();
    assert_eq!(set.len(), 9);
    assert!(has(&set, today[0]) && has(&set, today[1]));
    set.push(today[2].clone());
    library.check("4, some opened, saved, finished", &set);
    set.pop();

    // A refresh at half past twelve, and then the computer slept.
    library.sleep(&set, 16);
    library.refresh();
    library.pass(8, 0);
    let early = library.home();
    library.refresh();
    let set = library.home();
    library.check("5, asleep since 00:30", &set);
    assert!(set.iter().any(|pick| !has(&early, pick)));
    library.stays(&set);

    // Another topic. The ten are there already, so only the next picks follow it, also after a restart.
    library.sleep(&set, 21);
    library.home();
    library.refresh();
    let set = library.home();
    library.check("6, with other topics", &set);
    library.call(
        "set_topics",
        json!({ "ids": ["programming", "science", "books", "music"] }),
    );
    let behind = json!({ "cursor": null, "isBehind": true });
    assert_eq!(library.set_of(&library.call("home", behind)), set);
    library.restart();
    assert_eq!(library.home(), set);

    library.sleep(&set, 24);
    library.home();
    library.refresh();
    let set = library.home();
    library.check("7, with the new topic", &set);
    assert!(set.iter().any(|pick| pick.reason["topic"] == "music"));
}
