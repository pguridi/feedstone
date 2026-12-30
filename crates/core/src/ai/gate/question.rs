//! The only thing that [`KeyFetcher::ask`](crate::fetch::KeyFetcher::ask) sends.

use crate::ai::format::Format;
use crate::store::ai::Reservation;

/// A question to an AI. Only the gate can make one, and only for money that is reserved: its fields and `new` are
/// not visible anywhere else. It has no `Debug`, because it holds the words of an article.
pub struct Question<'a> {
    format: Format,
    body: &'a str,
    _reserved: &'a Reservation,
}

impl<'a> Question<'a> {
    pub(super) fn new(reserved: &'a Reservation, format: Format, body: &'a str) -> Self {
        Question {
            format,
            body,
            _reserved: reserved,
        }
    }

    pub(crate) fn path(&self) -> &'static str {
        self.format.path()
    }

    pub(crate) fn headers(&self) -> &'static [(&'static str, &'static str)] {
        self.format.headers()
    }

    pub(crate) fn body(&self) -> &str {
        self.body
    }
}
