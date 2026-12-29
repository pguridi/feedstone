//! Checks the feeds of the catalogue, with the fetcher and the readers of the app.
//!
//! - `cargo run -p feedstone-core --example catalogue -- check [OPTIONS]`: asks each feed, and says
//!   which died, moved or stopped. Then it asks each site which feed it names, and says where that is
//!   none of the catalogue: whoever pastes the address of the site gets that one. Last, it says which
//!   addresses in `also` no longer lead to their feed. Unless too many failed, it writes the day to
//!   `checked.txt`: the app then shows again what had stopped there before.
//!   - `--report FILE`: writes that as Markdown.
//!   - `--history FILE`: remembers on which days a feed failed. Needed for the next one.
//!   - `--remove-after DAYS`: takes a feed out of the catalogue once it failed on so many different
//!     days, with no good answer between them.
//! - `cargo run -p feedstone-core --example catalogue -- probe ADDRESSES OUTPUT`: reads candidates
//!   from a file with one address on each line, of a feed or a site, and writes what each feed has
//!   as a line of JSON. For choosing new feeds.
//! - `cargo run -p feedstone-core --example catalogue -- icons [FOLDER [--missing]]`: loads the icon of each
//!   feed that ships with the app, or only of those that have none, and writes a page with all of them
//!   into the folder, to look at. It asks at most two things at a time of each host. Without a folder it
//!   asks nobody, and only takes out the icons of the feeds in `letters.txt`.
//!
//! Otherwise it asks one thing at a time of each host, and a second time only when there was no answer. Never
//! run it in CI for a pull request: whether a site answers says nothing about a change.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::error::Error;
use std::fmt::{Display, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use feedstone_core::blocks::plain_text;
use feedstone_core::catalogue::{CatalogueFeed, Rhythm, TextLength, at_address, feeds, leading_to};
use feedstone_core::extract::choose::{Mode, extract};
use feedstone_core::fetch::{FetchError, Fetcher, Request, Response};
use feedstone_core::sources::{ParsedFeed, ParsedItem, Sources, declared, discover};
use jiff::{SignedDuration, Timestamp};
use serde::Serialize;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use url::Url;

// Beside this file, Cargo would take it for an example of its own.
#[path = "catalogue/icons.rs"]
mod icons;

const CATALOGUE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/starter/catalogue.json");
const CHECKED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/starter/checked.txt");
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
        ["icons"] => icons::take_out(),
        ["icons", folder] => icons::load(Path::new(folder), false).await,
        ["icons", folder, "--missing"] => icons::load(Path::new(folder), true).await,
        _ => Err("usage: check [--report FILE] [--history FILE] [--remove-after DAYS], probe ADDRESSES OUTPUT, or icons [FOLDER [--missing]]".into()),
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
    let fetcher = Arc::new(fetcher());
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

/// Why there is no good answer.
#[derive(Debug, PartialEq)]
enum Problem {
    /// The site is there but does not want to answer this computer, or not now.
    Refused(u16),
    /// No answer came at all, perhaps because of our network.
    Lost(String),
    Failed(String),
}

impl From<String> for Problem {
    fn from(why: String) -> Problem {
        Problem::Failed(why)
    }
}

impl Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Problem::Refused(status) => write!(f, "status {status}"),
            Problem::Lost(why) | Problem::Failed(why) => f.write_str(why),
        }
    }
}

/// The fetcher of the app, which takes no http here.
fn fetcher() -> Fetcher {
    Fetcher::new(HashSet::new()).https_only(TIMEOUT)
}

/// Asks once more when there was no answer, because one lost connection says little.
async fn get(fetcher: &Fetcher, request: Request) -> Result<Response, Problem> {
    let mut answer = fetcher.get(request.clone()).await;
    if matches!(answer, Err(FetchError::Timeout | FetchError::Network)) {
        tokio::time::sleep(BEFORE_RETRY).await;
        answer = fetcher.get(request).await;
    }
    let response = answer.map_err(|error| match error {
        FetchError::Timeout | FetchError::Network => Problem::Lost(error.to_string()),
        _ => Problem::Failed(error.to_string()),
    })?;
    check_status(response.status)?;
    Ok(response)
}

fn check_status(status: u16) -> Result<(), Problem> {
    match status {
        200..300 => Ok(()),
        401 | 403 | 429 | 500.. => Err(Problem::Refused(status)),
        _ => Err(Problem::Failed(format!("status {status}"))),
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

async fn ask(fetcher: &Fetcher, feed: &Url) -> Result<Answer, Problem> {
    let plan = Sources::built_in().of(feed).plan(feed);
    let response = get(fetcher, plan).await?;
    let feed = feed.clone();
    let answer = tokio::task::spawn_blocking(move || read(&feed, &response, Timestamp::now()));
    Ok(answer.await.map_err(|_| "it broke the parser".to_owned())?)
}

/// Like [`ask`], for an address that must be a feed.
async fn ask_feed(fetcher: &Fetcher, feed: &Url) -> Result<Reading, Problem> {
    match ask(fetcher, feed).await? {
        Answer::Feed(reading) => Ok((*reading)?),
        Answer::NoFeed(_) => Err("not a feed".to_owned().into()),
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
    /// Says nothing about the feed, so it never counts as a failure.
    Refused(u16),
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

/// Whether so many failed that the reason is probably the network of this computer.
fn is_our_network(failed: usize, all: usize) -> bool {
    failed * MANY > all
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
    let counts = !is_our_network(failed.len(), checked.len());

    let mut removed = BTreeSet::new();
    if let Some(file) = options.history.filter(|_| counts) {
        let old = match std::fs::read_to_string(&file) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => History::new(),
            Err(error) => return Err(error.into()),
        };
        let mut history = remember(old, &checked, &today);
        if let Some(days) = options.remove_after {
            removed = take_dead(&mut history, days);
            if !removed.is_empty() {
                let text = std::fs::read_to_string(CATALOGUE)?;
                std::fs::write(CATALOGUE, without(&text, &removed)?)?;
            }
        }
        std::fs::write(file, serde_json::to_string_pretty(&history)? + "\n")?;
    }

    note_day(Path::new(CHECKED), &today, counts)?;

    let mut report = report(&checked, &removed, &today, counts);
    report += &report_sites(&ask_sites().await);
    report += &report_others(&ask_others().await);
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
    if !counts {
        return Err("more than a quarter of the feeds failed".into());
    }
    Ok(())
}

/// What a site names as its feed: nothing when it could not be asked.
type Named = Option<Vec<Url>>;

/// Asks each site of the catalogue once.
async fn ask_sites() -> Vec<(Url, Named)> {
    let sites: BTreeSet<_> = feeds().iter().map(|feed| feed.site.clone()).collect();
    for_each_host(
        sites.into_iter().collect(),
        |site| site,
        |fetcher, site| async move {
            let named = named_by(&fetcher, site.clone()).await.ok();
            (site, named)
        },
    )
    .await
}

async fn named_by(fetcher: &Fetcher, site: Url) -> Result<Vec<Url>, Problem> {
    let page = get(fetcher, page_request(site)).await?;
    let named = tokio::task::spawn_blocking(move || declared(&page.body, &page.final_url));
    Ok(named.await.map_err(|_| "it broke the parser".to_owned())?)
}

/// The feed that a site names first, when the catalogue does not have it.
fn unknown_feed(named: &Named) -> Option<&Url> {
    let first = named.as_ref()?.first()?;
    let known = at_address(first).or_else(|| leading_to(first));
    known.is_none().then_some(first)
}

fn report_sites(sites: &[(Url, Named)]) -> String {
    let others: Vec<_> = sites
        .iter()
        .filter_map(|(site, named)| Some((site, unknown_feed(named)?)))
        .collect();
    let mut text = format!("\n## Sites that name another feed: {}\n\n", others.len());
    for (site, feed) in others {
        let _ = writeln!(text, "- <{site}>: <{feed}>");
    }
    let unread = sites.iter().filter(|(_, named)| named.is_none()).count();
    let _ = writeln!(
        text,
        "\n{unread} of {} sites could not be read.",
        sites.len()
    );
    text
}

/// Another address of a feed, and where it leads.
type Other = (&'static CatalogueFeed, &'static Url, Result<Url, Problem>);

/// Asks each other address of the feeds once.
async fn ask_others() -> Vec<Other> {
    let others = feeds()
        .iter()
        .flat_map(|feed| feed.also.iter().map(move |url| (feed, url)));
    for_each_host(
        others.collect(),
        |(_, url)| url,
        |fetcher, (feed, url)| async move {
            let reading = ask_feed(&fetcher, url).await;
            (feed, url, reading.map(|reading| reading.answered_from))
        },
    )
    .await
}

fn report_others(others: &[Other]) -> String {
    let (mut wrong, mut unknown) = (vec![], vec![]);
    for (feed, url, answer) in others {
        let line = |what: &dyn Display| format!("- `{}` <{url}>: {what}\n", feed.id);
        match answer {
            Ok(answered) if at_address(answered) == Some(*feed) => {}
            Ok(answered) => wrong.push(line(answered)),
            Err(why @ Problem::Failed(_)) => wrong.push(line(why)),
            Err(why) => unknown.push(line(why)),
        }
    }
    format!(
        "\n## Other addresses that do not lead to their feed: {}\n\n{}\n## Other addresses that gave no answer, which counts for nothing: {}\n\n{}",
        wrong.len(),
        wrong.concat(),
        unknown.len(),
        unknown.concat()
    )
}

/// Remembers the day of a check, unless it says more about our network than about the feeds.
fn note_day(file: &Path, today: &str, counts: bool) -> std::io::Result<()> {
    if counts {
        std::fs::write(file, format!("{today}\n"))?;
    }
    Ok(())
}

async fn visit(fetcher: &Fetcher, feed: CatalogueFeed) -> Checked {
    let (state, differs) = match ask_feed(fetcher, &feed.url).await {
        Err(Problem::Refused(status)) => (State::Refused(status), None),
        Err(Problem::Lost(why) | Problem::Failed(why)) => (State::Dead(why), None),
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

/// Adds today to the feeds that failed, and forgets those that are good. A refusal changes nothing.
fn remember(mut old: History, checked: &[Checked], today: &str) -> History {
    let mut history = History::new();
    for checked in checked {
        let id = &checked.feed.id;
        let mut days = old.remove(id).unwrap_or_default();
        if checked.failed() {
            days.insert(today.to_owned());
        } else if !matches!(checked.state, State::Refused(_)) {
            continue;
        }
        if !days.is_empty() {
            history.insert(id.clone(), days);
        }
    }
    history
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
    section(
        "Refused, which counts for nothing",
        &|checked| match checked.state {
            State::Refused(status) => Some(format!("status {status}")),
            _ => None,
        },
    );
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
                error: Some(error.to_string()),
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
async fn find(fetcher: &Fetcher, link: Url) -> Result<(Url, Reading), Problem> {
    let named = match ask(fetcher, &link).await? {
        Answer::Feed(reading) => return Ok((link, (*reading)?)),
        Answer::NoFeed(named) => named,
    };
    let mut error = Problem::Failed("no feed found".to_owned());
    for feed in named.into_iter().take(MAX_FOUND) {
        match ask_feed(fetcher, &feed).await {
            Ok(reading) => return Ok((feed, reading)),
            Err(why) => error = why,
        }
    }
    Err(error)
}

fn page_request(url: Url) -> Request {
    Request {
        url,
        max_bytes: MAX_PAGE_BYTES,
        etag: None,
        last_modified: None,
        read: None,
    }
}

async fn words_of_page(fetcher: &Fetcher, url: Url) -> Result<usize, String> {
    let page = get(fetcher, page_request(url))
        .await
        .map_err(|error| error.to_string())?;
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
    use feedstone_core::sources::{FeedSource, Source};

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

    fn checked(state: State) -> Checked {
        Checked {
            feed: first_feed(),
            state,
            differs: None,
        }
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
        let empty = "<item><pubDate>27 Dec 2026 10:00:00 GMT</pubDate></item>";
        assert!(!matches!(reading(&rss(&empty.repeat(3))), Some(Ok(_))));
        let half = item("27") + empty;
        assert!(reading(&rss(&half)).unwrap().is_err());
    }

    #[test]
    fn a_refusal_is_no_failure() {
        for status in [401, 403, 429, 500, 503] {
            assert_eq!(check_status(status), Err(Problem::Refused(status)));
        }
        for status in [304, 404, 410] {
            assert!(matches!(check_status(status), Err(Problem::Failed(_))));
        }
        assert_eq!(check_status(200), Ok(()));
        assert!(!checked(State::Refused(403)).failed());
    }

    #[tokio::test]
    async fn http_is_not_asked() {
        let plan = FeedSource.plan(&"http://one.example/feed".parse().unwrap());
        let answer = fetcher().get(plan).await;
        assert!(matches!(answer, Err(FetchError::BadScheme)));
    }

    #[test]
    fn more_than_a_quarter_is_our_network() {
        assert!(!is_our_network(0, 8));
        assert!(!is_our_network(2, 8));
        assert!(is_our_network(3, 8));
    }

    #[test]
    fn days_of_failure_add_up_until_a_good_answer() {
        let after = |state, old, day| remember(old, &[checked(state)], day);
        let failed = |old, day| after(State::Dead("gone".to_owned()), old, day);
        let history = failed(History::new(), "2026-12-01");
        // The same day counts once.
        let history = failed(failed(history, "2026-12-08"), "2026-12-08");
        assert_eq!(
            history,
            History::from([("one".to_owned(), ids(&["2026-12-01", "2026-12-08"]))])
        );
        assert_eq!(take_dead(&mut history.clone(), 3), ids(&[]));
        assert!(after(State::Good, history.clone(), "2026-12-15").is_empty());
        let refused = after(State::Refused(403), history.clone(), "2026-12-15");
        assert_eq!(refused, history);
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
        // Git on Windows may end the lines of a file with \r\n.
        let feeds = FEEDS.replace("\r\n", "\n");
        for text in [feeds.clone(), feeds.replace('\n', "\r\n")] {
            assert_eq!(without(&text, &ids(&[])).unwrap(), feeds);
        }
    }

    #[test]
    fn only_a_check_that_counts_is_noted() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("checked");
        std::fs::write(&file, "2026-12-01\n").unwrap();
        note_day(&file, "2026-12-08", false).unwrap();
        let after_a_bad_day = std::fs::read_to_string(&file).unwrap();
        note_day(&file, "2026-12-15", true).unwrap();
        let after_a_good_day = std::fs::read_to_string(&file).unwrap();
        assert_eq!(after_a_bad_day, "2026-12-01\n");
        assert_eq!(after_a_good_day, "2026-12-15\n");
    }

    #[test]
    fn another_address_that_does_not_lead_to_its_feed_is_reported() {
        let feed = feeds().iter().find(|feed| feed.id == "xataka").unwrap();
        let other = |path: &str, answer: Result<&str, Problem>| {
            let url: Url = format!("https://www.xataka.com/{path}").parse().unwrap();
            let answer = answer.map(|answered| answered.parse().unwrap());
            (feed, &*Box::leak(Box::new(url)), answer)
        };
        let failed = |why: &str| Err(Problem::Failed(why.to_owned()));
        let report = report_others(&[
            other("good", Ok(feed.url.as_str())),
            // It has something of its own now.
            other("own", Ok("https://www.xataka.com/own")),
            other(
                "section",
                Ok("https://www.xataka.com/tag/inteligencia-artificial/rss2.xml"),
            ),
            other("gone", failed("status 404")),
            other("page", failed("not a feed")),
            other("refused", Err(Problem::Refused(429))),
            other("lost", Err(Problem::Lost("no connection".to_owned()))),
        ]);
        let (wrong, unknown) = report.split_once("gave no answer").unwrap();
        assert!(wrong.contains("their feed: 4\n"), "{report}");
        assert!(wrong.contains("/gone>: status 404"), "{report}");
        assert!(unknown.contains("for nothing: 2\n"), "{report}");
        assert!(unknown.contains("/refused>: status 429"), "{report}");
        assert!(!report.contains("/good>"), "{report}");
    }

    #[test]
    fn a_site_that_names_another_feed_is_reported() {
        let url = |link: &str| link.parse::<Url>().unwrap();
        let page = |links: &[&str]| {
            let tag = |link: &&str| {
                format!("<link rel=alternate type=\"application/rss+xml\" href=\"{link}\">")
            };
            let html: String = links.iter().map(tag).collect();
            Some(declared(&html, &url("https://lwn.net/")))
        };
        let known = "http://www.lwn.net/headlines/rss/";
        for (named, expected) in [
            (page(&[known, "/other"]), None),
            (page(&["/other", known]), Some("https://lwn.net/other")),
            // Nothing is guessed, and only web addresses count.
            (page(&[]), None),
            (page(&["javascript:alert(1)", "file:///etc/passwd"]), None),
            (None, None),
        ] {
            assert_eq!(unknown_feed(&named).map(Url::as_str), expected);
        }
        let sites = [
            (url("https://lwn.net/"), page(&["/other"])),
            (url("https://one.example/"), None),
        ];
        let report = report_sites(&sites);
        assert!(report.contains("name another feed: 1\n"), "{report}");
        assert!(report.contains("- <https://lwn.net/>: <https://lwn.net/other>"));
        assert!(report.contains("1 of 2 sites could not be read."));
    }

    #[test]
    fn removing_needs_a_history() {
        assert!(Options::read(&["--remove-after", "3"]).is_err());
        assert!(Options::read(&["--remove-after", "0", "--history", "h"]).is_err());
        assert!(Options::read(&["--report"]).is_err());
        assert!(Options::read(&["--remove-after", "3", "--history", "h"]).is_ok());
    }
}
