//! Profiles on Bluesky.

use url::Url;

use super::{Resolution, Source};

pub struct Bluesky;

impl Source for Bluesky {
    fn id(&self) -> &'static str {
        "bluesky"
    }

    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}
