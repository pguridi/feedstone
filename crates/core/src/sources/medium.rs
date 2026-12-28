//! Profiles, publications and tags on Medium.

use url::Url;

use super::{Resolution, Source};

pub struct Medium;

impl Source for Medium {
    fn id(&self) -> &'static str {
        "medium"
    }

    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}
