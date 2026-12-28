//! What the user searches for. The queries are in `store`.

/// A search that was read from text, and has something to find.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query(());

impl Query {
    /// `None` when nothing is left to search.
    pub fn parse(text: &str) -> Option<Query> {
        (!text.trim().is_empty()).then_some(Query(()))
    }
}
