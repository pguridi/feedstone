//! Checks the feeds of the catalogue, with the fetcher and the readers of the app.
//!
//! - `cargo run -p feedstone-core --example catalogue -- check [OPTIONS]`: asks each feed, and says
//!   which died, moved or stopped.
//!   - `--report FILE`: writes that as Markdown.
//!   - `--history FILE`: remembers on which days a feed failed. Needed for the next one.
//!   - `--remove-after DAYS`: takes a feed out of the catalogue once it failed on so many different
//!     days, with no good answer between them.
//! - `cargo run -p feedstone-core --example catalogue -- probe ADDRESSES OUTPUT`: reads candidates
//!   from a file with one address on each line, of a feed or a site, and writes what each feed has
//!   as a line of JSON. For choosing new feeds.
//!
//! It asks one thing at a time of each host, and a second time only when there was no answer. Never
//! run it in CI for a pull request: whether a site answers says nothing about a change.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use feedstone_core::blocks::plain_text;
use feedstone_core::catalogue::{CatalogueFeed, Rhythm, TextLength, feeds};
use feedstone_core::extract::choose::{Mode, extract};
use feedstone_core::fetch::{FetchError, Fetcher, Request, Response};
use feedstone_core::sources::{ParsedFeed, ParsedItem, Sources, discover};
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use url::Url;

const CATALOGUE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/starter/catalogue.json");
/// How many hosts are asked at the same time.
const AT_ONCE: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(20);
const BEFORE_RETRY: Duration = Duration::from_secs(3);
const MAX_PAGE_BYTES: usize = 5_000_000;
/// How many addresses of a site are tried.
const MAX_FOUND: usize = 3;
/// How many of the last posts tell the rhythm.
const POSTS: usize = 11;
/// When more than one feed in so many fails, the network of this computer is the likely reason, and
/// nothing is remembered or removed.
const MANY: usize = 4;

type Failure = Box<dyn Error + Send + Sync>;
/// The days on which each feed failed since its last good answer, by its ID.
type History = BTreeMap<String, BTreeSet<String>>;

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["check", options @ ..] => check(Options::read(options)?).await,
        ["probe", addresses, output] => probe(addresses, output).await,
        _ => Err("usage: check [--report FILE] [--history FILE] [--remove-after DAYS], or probe ADDRESSES OUTPUT".into()),
    }
}

#[derive(Default)]
struct Options {
    report: Option<PathBuf>,
    history: Option<PathBuf>,
    remove_after: Option<usize>,
}

impl Options {
    fn read(words: &[&str]) -> Result<Options, Failure> {
        let mut options = Options::default();
        for pair in words.chunks(2) {
            match pair {
                ["--report", file] => options.report = Some(file.into()),
                ["--history", file] => options.history = Some(file.into()),
                ["--remove-after", days] => options.remove_after = Some(days.parse()?),
                _ => return Err(format!("unknown or incomplete option: {pair:?}").into()),
            }
        }
        match options.remove_after {
            Some(0) => Err("--remove-after needs at least one day".into()),
            Some(_) if options.history.is_none() => Err("--remove-after needs --history".into()),
            _ => Ok(options),
        }
    }
}

/// Runs `ask` for each of these, one after the other for each host. The results are in the same order.
async fn for_each_host<T, R, F>(
    items: Vec<T>,
    url: impl Fn(&T) -> &Url,
    ask: impl Fn(Arc<Fetcher>, T) -> F + Clone + Send + 'static,
) -> Vec<R>
where
    T: Send + 'static,
    R: Send + 'static,
    F: Future<Output = R> + Send,
{
    let mut hosts: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (at, item) in items.into_iter().enumerate() {
        let host = url(&item).host_str().unwrap_or_default().to_owned();
        hosts.entry(host).or_default().push((at, item));
    }
    let fetcher = Arc::new(Fetcher::new(HashSet::new()).https_only(TIMEOUT));
    let turns = Arc::new(Semaphore::new(AT_ONCE));
    let mut tasks = JoinSet::new();
    for items in hosts.into_values() {
        let (fetcher, turns, ask) = (fetcher.clone(), turns.clone(), ask.clone());
        tasks.spawn(async move {
            let mut results = vec![];
            for (at, item) in items {
                let _turn = turns.acquire().await;
                results.push((at, ask(fetcher.clone(), item).await));
            }
            results
        });
    }
    let mut results: Vec<_> = tasks.join_all().await.into_iter().flatten().collect();
    results.sort_by_key(|(at, _)| *at);
    results.into_iter().map(|(_, result)| result).collect()
}

/// Asks once more when there was no answer, because one lost connection says little.
async fn get(fetcher: &Fetcher, request: Request) -> Result<Response, String> {
    let mut answer = fetcher.get(request.clone()).await;
    if matches!(answer, Err(FetchError::Timeout | FetchError::Network)) {
        tokio::time::sleep(BEFORE_RETRY).await;
        answer = fetcher.get(request).await;
    }
    let response = answer.map_err(|error| error.to_string())?;
    match response.status {
        200..300 => Ok(response),
        status => Err(format!("status {status}")),
    }
}

/// What a feed had when it was read.
struct Reading {
    answered_from: Url,
    parsed: ParsedFeed,
    newest: Timestamp,
    /// `None` with fewer than two dates.
    rhythm: Option<Rhythm>,
    text: TextLength,
}

/// What a site answered to the request for a feed.
enum Answer {
    Feed(Box<Result<Reading, String>>),
    /// With the feeds that the page names.
    NoFeed(Vec<Url>),
}

async fn ask(fetcher: &Fetcher, feed: &Url) -> Result<Answer, String> {
    let plan = Sources::built_in().of(feed).plan(feed);
    let response = get(fetcher, plan).await?;
    let feed = feed.clone();
    let answer = tokio::task::spawn_blocking(move || read(&feed, &response, Timestamp::now()));
    answer.await.map_err(|_| "it broke the parser".to_owned())
}

/// Like [`ask`], for an address that must be a feed.
async fn ask_feed(fetcher: &Fetcher, feed: &Url) -> Result<Reading, String> {
    match ask(fetcher, feed).await? {
        Answer::Feed(reading) => *reading,
        Answer::NoFeed(_) => Err("not a feed".to_owned()),
    }
}

fn read(feed: &Url, response: &Response, now: Timestamp) -> Answer {
    match Sources::built_in().of(feed).parse(response) {
        Ok(parsed) => Answer::Feed(Box::new(judge(response.final_url.clone(), parsed, now))),
        Err(_) => Answer::NoFeed(discover(&response.body, &response.final_url)),
    }
}

fn judge(answered_from: Url, parsed: ParsedFeed, now: Timestamp) -> Result<Reading, String> {
    let readable = parsed.items.iter().filter(|item| is_readable(item)).count();
    if readable * 2 <= parsed.items.len() {
        return Err(format!(
            "{readable} of {} articles can be read",
            parsed.items.len()
        ));
    }
    let mut dates: Vec<_> = parsed.items.iter().filter_map(date).collect();
    dates.retain(|at| *at <= now);
    dates.sort_unstable();
    dates.dedup();
    let newest = *dates.last().ok_or("no dates")?;
    let excerpts = parsed.items.iter().filter(|item| item.is_excerpt).count();
    let text = match excerpts * 2 > parsed.items.len() {
        true => TextLength::Excerpts,
        false => TextLength::Whole,
    };
    Ok(Reading {
        answered_from,
        newest,
        rhythm: rhythm(&dates),
        text,
        parsed,
    })
}

fn date(item: &ParsedItem) -> Option<Timestamp> {
    let metadata = &item.metadata;
    let date = metadata.published.as_ref().or(metadata.updated.as_ref())?;
    Some(date.value.at)
}

fn is_readable(item: &ParsedItem) -> bool {
    let has_text = !item.blocks.is_empty();
    has_text || (item.link.is_some() && item.metadata.title.is_some())
}

/// From the mean gap between the last posts. `dates` are sorted.
fn rhythm(dates: &[Timestamp]) -> Option<Rhythm> {
    let last = &dates[dates.len().saturating_sub(POSTS)..];
    let [first, .., newest] = last else {
        return None;
    };
    let gaps = i32::try_from(last.len() - 1).ok()?;
    Some(Rhythm::of(first.duration_until(*newest) / gaps))
}

enum State {
    Good,
    /// It answers, but from this other address.
    Moved(Url),
    /// It answers, but nothing new came for longer than its rhythm allows.
    Stopped(Timestamp),
    Dead(String),
}

struct Checked {
    feed: CatalogueFeed,
    state: State,
    /// What the catalogue says otherwise about how it posts.
    differs: Option<String>,
}

impl Checked {
    fn failed(&self) -> bool {
        matches!(self.state, State::Stopped(_) | State::Dead(_))
    }
}

async fn check(options: Options) -> Result<(), Failure> {
    let checked = for_each_host(
        feeds().to_vec(),
        |feed| &feed.url,
        |fetcher, feed| async move { visit(&fetcher, feed).await },
    )
    .await;
    let today = Timestamp::now().strftime("%Y-%m-%d").to_string();
    let failed: Vec<_> = checked.iter().filter(|checked| checked.failed()).collect();
    let counts = failed.len() * MANY <= checked.len();

    let mut removed = BTreeSet::new();
    if let Some(file) = options.history.filter(|_| counts) {
        let old = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => History::new(),
            Err(error) => return Err(error.into()),
        };
        let failed = failed.iter().map(|checked| checked.feed.id.as_str());
        let mut history = remember(old, failed, &today);
        if let Some(days) = options.remove_after {
            removed = take_dead(&mut history, days);
            if !removed.is_empty() {
                let text = std::fs::read_to_string(CATALOGUE)?;
                std::fs::write(CATALOGUE, without(&text, &removed)?)?;
            }
        }
        std::fs::write(file, serde_json::to_string_pretty(&history)? + "\n")?;
    }

    let report = report(&checked, &removed, &today, counts);
    match options.report {
        Some(file) => std::fs::write(file, report)?,
        None => println!("{report}"),
    }
    println!(
        "{} feeds, {} failed, {} removed",
        checked.len(),
        failed.len(),
        removed.len()
    );
    Ok(())
}

async fn visit(fetcher: &Fetcher, feed: CatalogueFeed) -> Checked {
    let (state, differs) = match ask_feed(fetcher, &feed.url).await {
        Err(why) => (State::Dead(why), None),
        Ok(reading) => {
            let mut other = vec![];
            if let Some(rhythm) = reading.rhythm.filter(|rhythm| *rhythm != feed.rhythm) {
                other.push(format!("posts {rhythm:?}"));
            }
            if reading.text != feed.text {
                other.push(format!("has {:?}", reading.text));
            }
            let differs = (!other.is_empty()).then(|| other.join(", "));
            (state(&feed, &reading, Timestamp::now()), differs)
        }
    };
    Checked {
        feed,
        state,
        differs,
    }
}

fn state(feed: &CatalogueFeed, reading: &Reading, now: Timestamp) -> State {
    if now.duration_since(reading.newest) > feed.rhythm.longest_silence() {
        State::Stopped(reading.newest)
    } else if without_query(&reading.answered_from) != without_query(&feed.url) {
        State::Moved(reading.answered_from.clone())
    } else {
        State::Good
    }
}

/// Some sites add a passing value to the address on each visit, which is no move.
fn without_query(url: &Url) -> &str {
    &url[..url::Position::AfterPath]
}

/// Adds today to the feeds that failed, and forgets all others.
fn remember<'a>(mut old: History, failed: impl Iterator<Item = &'a str>, today: &str) -> History {
    failed
        .map(|id| {
            let mut days = old.remove(id).unwrap_or_default();
            days.insert(today.to_owned());
            (id.to_owned(), days)
        })
        .collect()
}

/// Takes out the feeds that failed on at least so many days.
fn take_dead(history: &mut History, days: usize) -> BTreeSet<String> {
    let (dead, alive): (History, History) = std::mem::take(history)
        .into_iter()
        .partition(|(_, failed)| failed.len() >= days);
    *history = alive;
    dead.into_keys().collect()
}

/// The text of the catalogue without these feeds. Every other line stays as it is.
fn without(text: &str, ids: &BTreeSet<String>) -> Result<String, Failure> {
    let mut kept = vec![];
    let mut removed = 0;
    for line in text.lines() {
        let feed = line.trim_end_matches(',');
        match serde_json::from_str::<CatalogueFeed>(feed) {
            Ok(feed) if ids.contains(&feed.id) => removed += 1,
            Ok(_) => kept.push(feed),
            Err(_) if matches!(line, "[" | "]") => {}
            Err(error) => return Err(error.into()),
        }
    }
    match removed == ids.len() {
        true => Ok(format!("[\n{}\n]\n", kept.join(",\n"))),
        false => Err("a feed to remove is not in the catalogue".into()),
    }
}

fn report(checked: &[Checked], removed: &BTreeSet<String>, today: &str, counts: bool) -> String {
    let mut text = format!(
        "# The catalogue on {today}\n\n{} feeds were asked.\n",
        checked.len()
    );
    if !counts {
        text += "\nSo many failed that the network of this computer is the likely reason. Nothing was remembered or removed.\n";
    }
    let mut section = |title: &str, line: &dyn Fn(&Checked) -> Option<String>| {
        let lines: Vec<_> = checked
            .iter()
            .filter_map(|checked| Some((checked, line(checked)?)))
            .collect();
        let _ = writeln!(text, "\n## {title}: {}\n", lines.len());
        for (Checked { feed, .. }, line) in lines {
            let _ = writeln!(text, "- `{}` <{}>: {line}", feed.id, feed.url);
        }
    };
    section("Removed", &|checked| {
        removed
            .contains(&checked.feed.id)
            .then(|| "failed on several days".to_owned())
    });
    section("Dead", &|checked| match &checked.state {
        State::Dead(why) => Some(why.clone()),
        _ => None,
    });
    section("Stopped", &|checked| match checked.state {
        State::Stopped(newest) => Some(format!("nothing since {}", newest.strftime("%Y-%m-%d"))),
        _ => None,
    });
    section("Moved", &|checked| match &checked.state {
        State::Moved(url) => Some(format!("now <{url}>")),
        _ => None,
    });
    section("Not as the catalogue says", &|checked| {
        checked.differs.clone()
    });
    text
}

/// What there is to know about a candidate. The texts are outside content.
#[derive(Default, Serialize)]
struct Candidate {
    asked: String,
    error: Option<String>,
    feed: Option<Url>,
    answered_from: Option<Url>,
    site: Option<Url>,
    title: String,
    language: Option<String>,
    items: usize,
    newest: Option<String>,
    /// Whether it posted within what its rhythm allows.
    is_active: bool,
    rhythm: Option<Rhythm>,
    text: Option<TextLength>,
    titles: Vec<String>,
    sample: String,
    /// Words on the page of the newest article, for a feed with excerpts, or why there are none.
    page: Option<Result<usize, String>>,
}

async fn probe(addresses: &str, output: &str) -> Result<(), Failure> {
    let text = std::fs::read_to_string(addresses)?;
    let links: Result<Vec<_>, _> = text.lines().map(Url::parse).collect();
    let candidates = for_each_host(
        links?,
        |link| link,
        |fetcher, link| async move { candidate(&fetcher, link).await },
    )
    .await;
    let lines: Result<Vec<_>, _> = candidates.iter().map(serde_json::to_string).collect();
    std::fs::write(output, lines?.join("\n") + "\n")?;
    Ok(())
}

async fn candidate(fetcher: &Fetcher, link: Url) -> Candidate {
    let asked = link.to_string();
    let (feed, reading) = match find(fetcher, link).await {
        Ok(found) => found,
        Err(error) => {
            return Candidate {
                asked,
                error: Some(error),
                ..Candidate::default()
            };
        }
    };
    let Reading {
        answered_from,
        parsed,
        newest,
        rhythm,
        text,
    } = reading;
    let mut items: Vec<_> = parsed.items.iter().collect();
    items.sort_by_key(|item| std::cmp::Reverse(date(item)));
    let link = items.iter().find_map(|item| item.link.clone());
    let page = match (text, link) {
        (TextLength::Excerpts, Some(link)) if !parsed.no_pages => {
            Some(words_of_page(fetcher, link).await)
        }
        _ => None,
    };
    let title = |item: &&ParsedItem| Some(short(&item.metadata.title.as_ref()?.value, 110));
    let sample = items.iter().map(|item| plain_text(&item.blocks));
    let language = items
        .iter()
        .find_map(|item| item.metadata.language.as_ref());
    let silence = rhythm.map_or(SignedDuration::from_hours(24 * 60), Rhythm::longest_silence);
    Candidate {
        asked,
        error: None,
        answered_from: Some(answered_from),
        feed: Some(feed),
        site: parsed.site.clone(),
        title: parsed.title.clone(),
        language: language.map(|language| language.value.clone()),
        items: items.len(),
        newest: Some(newest.strftime("%Y-%m-%d").to_string()),
        is_active: Timestamp::now().duration_since(newest) <= silence,
        rhythm,
        text: Some(text),
        titles: items.iter().filter_map(title).take(8).collect(),
        sample: short(
            &sample
                .take(3)
                .find(|text| !text.is_empty())
                .unwrap_or_default(),
            220,
        ),
        page,
    }
}

/// Reads the feed at an address, or the first good one that the page there names.
async fn find(fetcher: &Fetcher, link: Url) -> Result<(Url, Reading), String> {
    let named = match ask(fetcher, &link).await? {
        Answer::Feed(reading) => return Ok((link, (*reading)?)),
        Answer::NoFeed(named) => named,
    };
    let mut error = "no feed found".to_owned();
    for feed in named.into_iter().take(MAX_FOUND) {
        match ask_feed(fetcher, &feed).await {
            Ok(reading) => return Ok((feed, reading)),
            Err(why) => error = why,
        }
    }
    Err(error)
}

async fn words_of_page(fetcher: &Fetcher, url: Url) -> Result<usize, String> {
    let request = Request {
        url,
        max_bytes: MAX_PAGE_BYTES,
        etag: None,
        last_modified: None,
    };
    let page = get(fetcher, request).await?;
    let found =
        tokio::task::spawn_blocking(move || extract(&page.body, &page.final_url, Mode::Both));
    let found = found.await.map_err(|_| "the page broke the parser")?;
    let found = found.map_err(|error| error.to_string())?;
    Ok(found.text.split_whitespace().count())
}

/// The start of a text on one line.
fn short(text: &str, max: usize) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    words.join(" ").chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use feedstone_core::catalogue::FEEDS;

    use super::*;

    const NOW: &str = "2026-12-28T12:00:00Z";
    const LINES: &str = concat!(
        "[\n",
        r#"{"id": "one", "title": "One", "url": "https://one.example/feed", "site": "https://one.example/", "description": {"en": "a", "es": "a", "pt": "a"}, "topics": ["news"], "language": "en", "country": null, "kind": "blog", "rhythm": "daily", "text": "whole", "first_run": false, "origin": "own"}"#,
        ",\n",
        r#"{"id": "two", "title": "Two {\"id\": \"one\",", "url": "https://two.example/feed", "site": "https://two.example/", "description": {"en": "a", "es": "a", "pt": "a"}, "topics": ["news"], "language": "en", "country": null, "kind": "blog", "rhythm": "daily", "text": "whole", "first_run": false, "origin": "own"}"#,
        "\n]\n",
    );

    fn now() -> Timestamp {
        NOW.parse().unwrap()
    }

    fn first_feed() -> CatalogueFeed {
        serde_json::from_str(LINES.lines().nth(1).unwrap().trim_end_matches(',')).unwrap()
    }

    fn response(body: &str) -> Response {
        Response {
            final_url: "https://one.example/feed".parse().unwrap(),
            status: 200,
            body: body.to_owned(),
            content_type: None,
            etag: None,
            last_modified: None,
            retry_after: None,
        }
    }

    fn rss(items: &str) -> Response {
        response(&format!(
            "<rss version=\"2.0\"><channel><title>One</title>{items}</channel></rss>"
        ))
    }

    fn item(day: &str) -> String {
        format!(
            "<item><title>News of {day}</title><link>https://one.example/{day}</link><pubDate>{day} Dec 2026 10:00:00 GMT</pubDate></item>"
        )
    }

    fn reading(response: &Response) -> Option<Result<Reading, String>> {
        match read(&first_feed().url, response, now()) {
            Answer::Feed(reading) => Some(*reading),
            Answer::NoFeed(_) => None,
        }
    }

    fn state_of(response: &Response) -> State {
        let feed = &first_feed();
        state(feed, &reading(response).unwrap().unwrap(), now())
    }

    fn ids(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn a_feed_that_posts_is_good() {
        let response = rss(&(item("26") + &item("27") + &item("28")));
        let read = reading(&response).unwrap().unwrap();
        assert_eq!(read.rhythm, Some(Rhythm::Daily));
        assert!(matches!(state_of(&response), State::Good));
    }

    #[test]
    fn a_feed_with_nothing_new_has_stopped() {
        let old = item("01").replace("Dec", "Nov");
        assert!(matches!(state_of(&rss(&old)), State::Stopped(_)));
    }

    #[test]
    fn another_address_is_a_move_but_another_query_is_not() {
        let mut response = rss(&item("27"));
        response.final_url = "https://one.example/feed?v=c582".parse().unwrap();
        assert!(matches!(state_of(&response), State::Good));
        response.final_url = "https://new.example/feed".parse().unwrap();
        assert!(matches!(state_of(&response), State::Moved(_)));
    }

    /// A page that took the place of a feed, and feeds made to look alive.
    #[test]
    fn hostile_answers_are_no_good_feed() {
        let page = "<!doctype html><title>Casino</title><p>Win <script>alert(1)</script>";
        assert!(reading(&response(page)).is_none());
        let future = item("28").replace("2026", "2999");
        assert_eq!(reading(&rss(&future)).unwrap().err().unwrap(), "no dates");
        assert!(reading(&rss("")).unwrap().is_err());
        let empty = "<item><pubDate>27 Dec 2026 10:00:00 GMT</pubDate></item>".repeat(3);
        assert!(!matches!(reading(&rss(&empty)), Some(Ok(_))));
    }

    #[test]
    fn days_of_failure_add_up_until_a_good_answer() {
        let failed = |old, day| remember(old, ["one"].into_iter(), day);
        let history = failed(History::new(), "2026-12-01");
        // The same day counts once.
        let history = failed(failed(history, "2026-12-08"), "2026-12-08");
        assert_eq!(
            history,
            History::from([("one".to_owned(), ids(&["2026-12-01", "2026-12-08"]))])
        );
        assert_eq!(take_dead(&mut history.clone(), 3), ids(&[]));
        let good = remember(history.clone(), [].into_iter(), "2026-12-15");
        assert!(good.is_empty());
        let mut history = failed(history, "2026-12-15");
        assert_eq!(take_dead(&mut history, 3), ids(&["one"]));
        assert!(history.is_empty());
    }

    #[test]
    fn removing_a_feed_leaves_the_other_lines() {
        let lines: Vec<_> = LINES.lines().collect();
        let first = without(LINES, &ids(&["one"])).unwrap();
        assert_eq!(first, format!("[\n{}\n]\n", lines[2]));
        let last = without(LINES, &ids(&["two"])).unwrap();
        assert_eq!(last, format!("[\n{}\n]\n", lines[1].trim_end_matches(',')));
        assert!(without(LINES, &ids(&["three"])).is_err());
        assert_eq!(without(FEEDS, &ids(&[])).unwrap(), FEEDS);
    }

    #[test]
    fn removing_needs_a_history() {
        assert!(Options::read(&["--remove-after", "3"]).is_err());
        assert!(Options::read(&["--remove-after", "0", "--history", "h"]).is_err());
        assert!(Options::read(&["--report"]).is_err());
        assert!(Options::read(&["--remove-after", "3", "--history", "h"]).is_ok());
    }
}
