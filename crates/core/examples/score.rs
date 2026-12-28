//! Measures extraction on the saved pages in `testset/`, which is not in the repository.
//!
//! Usage: `cargo run --release -p feedstone-core --example score [-- OPTIONS]`
//!
//! - `--failures`: explains the bad tuning pages.
//! - `--holdout`: measures the holdout pages, which are left out otherwise. They are never explained,
//!   so that nobody tunes a rule on them.
//! - `--testset DIR` and `--expectations FILE`: other pages.
//! - `--text DIR`: writes the text of each tuning page there, as our rules choose it.
//!
//! A page is good when every `keep` quote is in the text and no `drop` quote is, comparing
//! letters and digits only. `missing` and `extra` count the pages with
//! either problem.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use feedstone_core::blocks::{Block, BlockKind};
use feedstone_core::extract::choose::{Mode, extract};
use serde::Deserialize;
use url::Url;

#[derive(Deserialize)]
struct Expectations {
    page: Vec<Page>,
}

#[derive(Deserialize)]
struct Page {
    url: Url,
    lang: String,
    holdout: bool,
    keep: Vec<String>,
    drop: Vec<String>,
}

#[derive(Default)]
struct Counts {
    code: usize,
    images: usize,
    tables: usize,
}

struct Outcome {
    /// Quotes of the article that are not in the text.
    missing: Vec<String>,
    /// Quotes from around the article that are.
    extra: Vec<String>,
    counts: Counts,
    text: String,
    took: Duration,
}

impl Outcome {
    fn is_good(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty()
    }
}

#[derive(Default)]
struct Total {
    good: usize,
    pages: usize,
    missing: usize,
    extra: usize,
    counts: Counts,
}

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| arguments.iter().any(|argument| argument == name);
    let path = |name: &str| {
        let place = arguments.iter().position(|argument| argument == name)?;
        Some(PathBuf::from(arguments.get(place + 1).expect(name)))
    };
    let file = path("--expectations").unwrap_or(root.join("tests/extraction/expectations.toml"));
    let testset = path("--testset").unwrap_or(root.join("../../testset"));
    let (failures, holdout, texts) = (has("--failures"), has("--holdout"), path("--text"));

    let text = std::fs::read_to_string(file).expect("the expectations can be read");
    let Expectations { page: mut pages } =
        toml::from_str(&text).expect("the expectations are valid");
    pages.retain(|page| holdout || !page.holdout);

    for mode in [Mode::SmoothieOnly, Mode::Both] {
        println!("{mode:?}");
        let outcomes = measure(&pages, &testset, mode);
        report(&pages, &outcomes);
        if failures {
            explain(&pages, &outcomes);
        }
        if let (Some(folder), Mode::Both) = (&texts, mode) {
            for (page, outcome) in pages.iter().zip(&outcomes) {
                if !page.holdout {
                    let file = folder.join(file_name(&page.url)).with_extension("txt");
                    std::fs::write(file, &outcome.text).expect("the text can be written");
                }
            }
        }
        println!();
    }
}

fn measure(pages: &[Page], testset: &Path, mode: Mode) -> Vec<Outcome> {
    let threads = thread::available_parallelism().map_or(1, |count| count.get().min(4));
    let share = pages.len().div_ceil(threads);
    thread::scope(|scope| {
        let workers: Vec<_> = pages
            .chunks(share)
            .map(|pages| {
                scope.spawn(move || {
                    let outcomes = pages.iter().map(|page| check(page, testset, mode));
                    outcomes.collect::<Vec<_>>()
                })
            })
            .collect();
        let results = workers.into_iter().map(|worker| worker.join().unwrap());
        results.flatten().collect()
    })
}

fn check(page: &Page, testset: &Path, mode: Mode) -> Outcome {
    let path = testset.join(file_name(&page.url));
    let html = std::fs::read(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let html = String::from_utf8_lossy(&html);
    let start = Instant::now();
    let result = extract(&html, &page.url, mode);
    let took = start.elapsed();
    let mut counts = Counts::default();
    // A refused page has no text, so all of it is missing.
    let text = result.map_or(String::new(), |article| {
        count(&article.blocks, &mut counts);
        article.text
    });
    let found = letters(&text);
    let has = |quote: &&String| found.contains(&letters(quote));
    Outcome {
        missing: page
            .keep
            .iter()
            .filter(|quote| !has(quote))
            .cloned()
            .collect(),
        extra: page.drop.iter().filter(has).cloned().collect(),
        counts,
        text,
        took,
    }
}

/// The link with everything but letters and digits replaced, cut to a length that every file
/// system takes.
fn file_name(url: &Url) -> String {
    let safe = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    let name: String = url.as_str().chars().map(safe).take(150).collect();
    name + ".html"
}

fn letters(text: &str) -> String {
    let letters = text.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

fn count(blocks: &[Block], counts: &mut Counts) {
    for block in blocks {
        match &block.kind {
            BlockKind::Code { .. } => counts.code += 1,
            BlockKind::Image { .. } => counts.images += 1,
            BlockKind::Table { .. } => counts.tables += 1,
            BlockKind::List { items, .. } => items.iter().for_each(|item| count(item, counts)),
            BlockKind::Quote { blocks } | BlockKind::Collapsible { blocks, .. } => {
                count(blocks, counts);
            }
            _ => {}
        }
    }
}

fn report(pages: &[Page], outcomes: &[Outcome]) {
    let mut totals: BTreeMap<(bool, &str), Total> = BTreeMap::new();
    for (page, outcome) in pages.iter().zip(outcomes) {
        for lang in [page.lang.as_str(), "all"] {
            let total = totals.entry((page.holdout, lang)).or_default();
            total.pages += 1;
            total.good += usize::from(outcome.is_good());
            total.missing += usize::from(!outcome.missing.is_empty());
            total.extra += usize::from(!outcome.extra.is_empty());
            total.counts.code += outcome.counts.code;
            total.counts.images += outcome.counts.images;
            total.counts.tables += outcome.counts.tables;
        }
    }
    println!("  set      lang  good         missing  extra  code  images  tables");
    for ((holdout, lang), total) in totals {
        let set = if holdout { "holdout" } else { "tuning" };
        let Total {
            good,
            pages,
            missing,
            extra,
            counts,
        } = total;
        let percent = 100 * good / pages;
        println!(
            "  {set:<7}  {lang:<4}  {good:>2}/{pages} {percent:>4}%  {missing:>7}  {extra:>5}  {:>4}  {:>6}  {:>6}",
            counts.code, counts.images, counts.tables
        );
    }
    let slowest = outcomes.iter().map(|outcome| outcome.took).max();
    println!("  slowest page: {:?}", slowest.unwrap_or_default());
}

fn explain(pages: &[Page], outcomes: &[Outcome]) {
    for (page, outcome) in pages.iter().zip(outcomes) {
        if !page.holdout && !outcome.is_good() {
            println!("  {}", page.url);
            for quote in &outcome.missing {
                println!("    missing: {quote}");
            }
            for quote in &outcome.extra {
                println!("    extra: {quote}");
            }
        }
    }
}
