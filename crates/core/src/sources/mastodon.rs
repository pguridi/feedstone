//! Profiles and tags on any Mastodon server.

use url::Url;

use super::{Resolution, Source};

pub struct Mastodon;

impl Source for Mastodon {
    fn id(&self) -> &'static str {
        "mastodon"
    }

    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}
