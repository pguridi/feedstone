//! Asks an AI for a feature. The way to it is [`gate::Gate::run`], and there is no other.

pub mod connect;
pub mod format;
pub mod gate;
pub mod job;
pub mod prices;
pub mod schema;
mod text;

/// The rules of a job. Everything in it is a word of the app and none of an article: text that came from
/// outside does not live as long as `'static`.
#[derive(Clone, Debug)]
pub struct Rules {
    pub version: u32,
    pub text: &'static str,
    /// Stand below the text, one on each line. May be empty.
    pub topics: Vec<&'static str>,
}

/// What a request used, with the same meaning for every provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Use {
    /// All tokens that were read, also those from the cache and those written to it.
    pub input: u64,
    pub cached: u64,
    pub written: u64,
    /// With the thinking.
    pub output: u64,
    /// In billionths of a dollar. `None` when no price is known.
    pub cost: Option<u64>,
}
