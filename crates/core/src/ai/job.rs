//! What a feature asks.

use uuid::Uuid;

use super::Rules;
use super::schema::Schema;
use crate::store::ai::{JobKind, Payer, Results};

/// A question of a feature. It names articles and never has their words: the gate reads those itself, and decides
/// whether they may leave.
pub struct Job<'a> {
    pub kind: JobKind,
    pub start: Start,
    /// None for the test of a connection. With several, all of them have to be allowed.
    pub articles: Vec<Uuid>,
    /// The feed that the request counts for, with its share of a day.
    pub payer: Option<Payer>,
    pub rules: Rules,
    pub schema: &'a Schema,
    /// The most bytes of the articles together. A longer text loses its end.
    pub max_input: usize,
    /// In tokens, without the thinking. The gate allows 4,000 at most.
    pub max_answer: u32,
    /// How often one question may be paid.
    pub max_paid: u32,
    /// Where the answers are. All jobs of one kind have the same.
    pub results: &'a dyn Results,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    ByUser,
    /// Nobody waits for it, and it needs a switch of its own.
    Automatic,
}
