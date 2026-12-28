//! The front page of Hacker News.

use url::Url;

use super::{Resolution, Source};

pub struct HackerNews;

impl Source for HackerNews {
    fn id(&self) -> &'static str {
        "hacker_news"
    }

    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}
