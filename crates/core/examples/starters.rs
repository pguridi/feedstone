//! Checks that each feed of the starter lists still answers, and has something new.
//!
//! Usage: `cargo run -p feedstone-core --example starters`
//!
//! It asks each feed once, never two of one host at the same time. Run it by hand, never in CI.

use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::sync::Arc;

use feedstone_core::fetch::Fetcher;
use feedstone_core::sources::Sources;
use feedstone_core::starter::{StarterFeed, starter_feeds};
use jiff::{SignedDuration, Timestamp};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

const AT_ONCE: usize = 6;
/// A feed without a post for this long is no good start.
const QUIET: SignedDuration = SignedDuration::from_hours(60 * 24);

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut hosts: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for (at, feed) in starter_feeds().iter().enumerate() {
        hosts
            .entry(feed.url.host_str())
            .or_default()
            .push((at, feed));
    }
    let fetcher = Arc::new(Fetcher::new(HashSet::new()));
    let turns = Arc::new(Semaphore::new(AT_ONCE));
    let mut tasks = JoinSet::new();
    for feeds in hosts.into_values() {
        let (fetcher, turns) = (fetcher.clone(), turns.clone());
        tasks.spawn(async move {
            let mut lines = vec![];
            for (at, feed) in feeds {
                let _turn = turns.acquire().await;
                lines.push((at, check(feed, &fetcher).await));
            }
            lines
        });
    }
    let mut lines: Vec<_> = tasks.join_all().await.into_iter().flatten().collect();
    lines.sort_by_key(|(at, _)| *at);

    let mut bad = 0;
    for ((_, result), feed) in lines.iter().zip(starter_feeds()) {
        let (mark, text) = match result {
            Ok(text) => ("ok ", text),
            Err(text) => ("BAD", text),
        };
        bad += usize::from(result.is_err());
        let StarterFeed {
            topic,
            language,
            title,
            url,
        } = feed;
        println!("{mark} {topic:<11} {language:?} {title} <{url}>\n    {text}");
    }
    match bad {
        0 => Ok(()),
        bad => Err(format!("{bad} of {} feeds are no good", lines.len()).into()),
    }
}

async fn check(feed: &StarterFeed, fetcher: &Fetcher) -> Result<String, String> {
    let sources = Sources::built_in();
    let source = sources.of(&feed.url);
    let response = fetcher.get(source.plan(&feed.url)).await;
    let response = response.map_err(|error| error.to_string())?;
    if !(200..300).contains(&response.status) {
        return Err(format!("status {}", response.status));
    }
    if response.final_url.scheme() != "https" {
        return Err(format!("not over https: {}", response.final_url));
    }
    let parsed = source.parse(&response).map_err(|error| error.to_string())?;
    let dates = parsed.items.iter().filter_map(|item| {
        let date = item
            .metadata
            .published
            .as_ref()
            .or(item.metadata.updated.as_ref())?;
        Some((date.value.at, item.metadata.title.as_ref()))
    });
    let (newest, title) = dates.max_by_key(|(at, _)| *at).ok_or("no dates")?;
    let excerpts = parsed.items.iter().filter(|item| item.is_excerpt).count();
    let mut text = format!(
        "newest {}, {} items, {excerpts} excerpts, \"{}\": {}",
        newest.strftime("%Y-%m-%d"),
        parsed.items.len(),
        parsed.title,
        title.map_or("", |title| &title.value),
    );
    if response.final_url != feed.url {
        text = format!("{text}\n    answered from {}", response.final_url);
    }
    if Timestamp::now().duration_since(newest) > QUIET {
        return Err(format!("quiet: {text}"));
    }
    Ok(text)
}
