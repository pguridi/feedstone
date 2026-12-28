//! Whose turn it is to ask a host or a source.

use std::marker::PhantomData;

use url::Url;

use crate::sources::Source;

/// Keeps requests from being too many for one host, or too close for one source. The app makes one,
/// and everything that asks for feeds or pages shares it. Images take no turn: a page with many
/// pictures would be slow.
///
/// For now nobody waits.
#[derive(Default)]
pub struct Pace(());

/// Holds the host and the source until it is dropped.
#[must_use = "the turn ends when this is dropped"]
pub struct Turn<'a>(PhantomData<&'a Pace>);

impl Drop for Turn<'_> {
    fn drop(&mut self) {}
}

impl Pace {
    pub fn new() -> Pace {
        Pace::default()
    }

    /// Waits for the host of `url` and the gap of `source`, which is `None` for a page. A page goes
    /// first, because somebody is reading. Call the fetcher only then, so that its time limit begins
    /// after the wait. The host is that of the address that is asked, not those that it redirects to.
    pub async fn turn<'a>(&'a self, _url: &Url, _source: Option<&dyn Source>) -> Turn<'a> {
        Turn(PhantomData)
    }
}
