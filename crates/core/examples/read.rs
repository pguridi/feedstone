//! Runs the whole path on a real site and prints what a reader would get.
//!
//! Usage: `cargo run -p feedstone-core --example read -- <link>`
//!
//! It subscribes to the link, loads the newest 3 articles and prints them. The database is
//! temporary.

use std::collections::HashSet;
use std::error::Error;
use std::fmt::Debug;

use feedstone_core::blocks::plain_text;
use feedstone_core::extract::metadata::Sourced;
use feedstone_core::fetch::Fetcher;
use feedstone_core::pipeline::{Pace, load_full, subscribe};
use feedstone_core::store::Store;
use url::Url;
use uuid::Uuid;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let link = std::env::args().nth(1).ok_or("usage: read <link>")?;
    let folder = std::env::temp_dir().join(format!("feedstone-read-{}", Uuid::now_v7()));
    std::fs::create_dir(&folder)?;
    let result = read(&Url::parse(&link)?, &Store::open(&folder.join("read.db"))?).await;
    std::fs::remove_dir_all(&folder)?;
    result
}

async fn read(link: &Url, store: &Store) -> Result<(), Box<dyn Error>> {
    let fetcher = Fetcher::new(HashSet::new());
    let pace = Pace::new();
    let feed = subscribe(link, &fetcher, store).await?;
    println!("{:?}\n", store.feed(feed)?);

    for summary in store.latest(3)? {
        let loaded = load_full(summary.id, &fetcher, &pace, store).await;
        let Some(article) = store.article(summary.id)? else {
            continue;
        };
        println!("{}", "=".repeat(80));
        println!("link: {}", article.link.map_or(String::new(), Url::into));
        println!("content: {:?}, page: {loaded:?}", article.content_source);
        let m = article.metadata;
        show("title", &m.title);
        show("authors", &m.authors);
        show("published", &m.published);
        show("updated", &m.updated);
        show("description", &m.description);
        show(
            "image",
            &m.image.map(|image| Sourced {
                value: String::from(image.value),
                origin: image.origin,
            }),
        );
        show("language", &m.language);
        show("site", &m.site_name);
        show("section", &m.section);
        show("kind", &m.kind);
        println!("words: {}", m.word_count);
        let tags: Vec<_> = article.tags.into_iter().map(|tag| tag.display).collect();
        println!("tags: {tags:?}\n\n{}\n", plain_text(&article.blocks));
    }
    Ok(())
}

fn show<T: Debug>(name: &str, field: &Option<Sourced<T>>) {
    if let Some(Sourced { value, origin }) = field {
        println!("{name}: {value:?} ({origin:?})");
    }
}
