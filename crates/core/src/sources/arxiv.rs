//! New papers on arXiv.

use url::Url;

use super::{Resolution, Source};

pub struct Arxiv;

impl Source for Arxiv {
    fn id(&self) -> &'static str {
        "arxiv"
    }

    fn resolve(&self, _link: &Url) -> Option<Resolution> {
        None
    }

    fn reads(&self, _feed: &Url) -> bool {
        false
    }
}
