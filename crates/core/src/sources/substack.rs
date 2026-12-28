//! Publications on Substack.

use url::Url;

use super::{Resolution, Source};

pub struct Substack;

impl Source for Substack {
    fn id(&self) -> &'static str {
        "substack"
    }

    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}
