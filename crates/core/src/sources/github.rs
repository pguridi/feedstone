//! Releases on GitHub.

use url::Url;

use super::{Resolution, Source};

pub struct GitHub;

impl Source for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}
