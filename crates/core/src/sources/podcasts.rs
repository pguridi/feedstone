//! Podcasts, from their page on Apple Podcasts.

use url::Url;

use super::{Resolution, Source};

pub struct ApplePodcasts;

impl Source for ApplePodcasts {
    fn id(&self) -> &'static str {
        "podcasts"
    }

    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}
