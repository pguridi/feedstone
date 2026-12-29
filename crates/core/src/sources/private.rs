//! Whether an address could hold a secret, for the one question where a miss is dear: what goes to an AI.

use url::{Url, form_urlencoded};

use super::{is_youtube, looks_private, youtube_channel};
use crate::catalogue;

/// Words in the name of a parameter, whatever it holds.
const SECRETS: [&str; 28] = [
    "access",
    "accesscode",
    "authcode",
    "bearer",
    "code",
    "credential",
    "credentials",
    "email",
    "hash",
    "hmac",
    "invite",
    "jwt",
    "login",
    "member",
    "otp",
    "pass",
    "passcode",
    "passphrase",
    "passwd",
    "pin",
    "pw",
    "pwd",
    "session",
    "sessionid",
    "sid",
    "subscriber",
    "ticket",
    "uuid",
];
/// Names that also have harmless uses, such as `?p=` with the number of an article. They count with letters and
/// digits, from this length on.
const SHORT: [&str; 6] = ["h", "k", "p", "t", "u", "x"];
const SHORT_TOKEN: usize = 8;
/// From these lengths on, a word can be random: one with digits, and one of letters only.
const WITH_DIGITS: usize = 12;
const LETTERS: usize = 16;
/// Fewer pairs of characters say nothing.
const MIN_PAIRS: usize = 8;
/// A word has more pairs of letters that are common than this, in percent. A random one has fewer.
const COMMON: usize = 45;
/// The 150 most common pairs of letters in the texts of the catalogue, in its three languages.
const PAIRS: &str = "acadagaialamanaparasatazbablbobrcacechcicocrcsctcudadedidoeaecedeeeielemeneresetevewexfifogagegogrguhahehihoiaicidieigiliminioirisitivlaleliloltlymamemimomunancndnengninonsntnyobocodofogolomonoooporosotouowpapeplpoprptqurarcrerirorprsrtsascsesisospsssttatethtitotrtstutyuaueulunurusutveviwewhwnwsxczi";
/// Parts of a path that stand for what not everybody may read.
const CLOSED: [&str; 2] = ["members", "secret"];
/// Parts of a host that stand for the inside of a company.
const INSIDE: [&str; 4] = ["corp", "internal", "intra", "intranet"];

/// Whether an address could hold a secret, or lead inside a company. It sees more than `looks_private`, and is
/// wrong more often: the user can allow the feed. An address of the catalogue is public, whatever it looks like.
pub fn may_be_private(url: &Url) -> bool {
    // The catalogue last, because it takes the longest.
    looks_private(url) || (is_suspicious(url) && catalogue::known_at(url).is_none())
}

fn is_suspicious(url: &Url) -> bool {
    let channel = youtube_channel(url);
    let mut host = url.domain().unwrap_or_default().split('.');
    let mut parts = url.path_segments().into_iter().flatten();
    host.any(|part| INSIDE.contains(&part))
        || url.query_pairs().any(|(name, value)| {
            let is_public = is_youtube(url) && ["channel_id", "playlist_id"].contains(&&*name);
            !is_public && is_secret(&name.to_ascii_lowercase(), &value)
        })
        || parts.any(|part| {
            CLOSED.iter().any(|one| part.eq_ignore_ascii_case(one))
                || (Some(part) != channel && is_random(&decoded(part)))
        })
}

fn is_secret(name: &str, value: &str) -> bool {
    let mut words = name.split(|c: char| !c.is_ascii_alphanumeric());
    !value.is_empty()
        && (words.any(|word| SECRETS.contains(&word))
            || (SHORT.contains(&name) && value.len() >= SHORT_TOKEN && has_both(value))
            || is_random(value))
}

fn has_both(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_alphabetic()) && text.contains(|c: char| c.is_ascii_digit())
}

fn has_cases(text: &str) -> bool {
    text.contains(|c: char| c.is_ascii_uppercase())
        && text.contains(|c: char| c.is_ascii_lowercase())
}

/// Letters of other alphabets are written with `%` in an address, and would look random.
fn decoded(part: &str) -> String {
    let pairs = form_urlencoded::parse(part.as_bytes());
    pairs
        .flat_map(|(name, value)| [name, value])
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether a text has a part that nobody would write by hand: a UUID, or characters without order.
fn is_random(text: &str) -> bool {
    let words: Vec<_> = text
        .split(|c: char| c.is_ascii() && !c.is_ascii_alphanumeric())
        .collect();
    let is_uuid = |words: &[&str]| {
        let lengths = words.iter().map(|word| word.len());
        lengths.eq([8, 4, 4, 4, 12])
            && words
                .iter()
                .all(|word| word.bytes().all(|byte| byte.is_ascii_hexdigit()))
    };
    let is_random_word = |word: &&str| {
        let digits = word.bytes().any(|byte| byte.is_ascii_digit());
        let is_long = word.len() >= if digits { WITH_DIGITS } else { LETTERS };
        (is_long && (switches(word) >= 4 || has_no_order([*word], COMMON)))
            || (word.len() >= WITH_DIGITS && (is_hexadecimal(word) || is_in_pieces(word)))
    };
    // With "-" and "_" between its characters. A title rarely has small and capital letters and digits.
    let all: usize = words.iter().map(|word| word.len()).sum();
    let is_mixed = has_both(text) && has_cases(text);
    words.windows(5).any(is_uuid)
        || words.iter().any(is_random_word)
        || (all >= 20 && is_mixed && has_no_order(words.iter().copied(), COMMON - 10))
}

/// How often letters and digits take turns. Names have their number at one end.
fn switches(word: &str) -> usize {
    let kinds = word.as_bytes().windows(2);
    kinds
        .filter(|pair| pair[0].is_ascii_digit() != pair[1].is_ascii_digit())
        .count()
}

/// Whether it is a number like "3f9a0c", with letters of one case only.
fn is_hexadecimal(word: &str) -> bool {
    has_both(word) && !has_cases(word) && word.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether it changes between small letters, capitals and digits too often for a name like "TheRedAndBigCat".
fn is_in_pieces(word: &str) -> bool {
    let bytes = word.as_bytes();
    let new_words = bytes.windows(2);
    let new_words =
        new_words.filter(|pair| pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase());
    // "ABc" is "A" and "Bc".
    let after_capitals = bytes.windows(3).filter(|three| {
        three[..2].iter().all(u8::is_ascii_uppercase) && three[2].is_ascii_lowercase()
    });
    let pieces = 1 + switches(word) + new_words.count() + after_capitals.count();
    has_cases(word) && pieces >= 5 && bytes.len() < 3 * pieces
}

/// Whether few of the pairs are common ones. Two digits say nothing.
fn has_no_order<'a>(words: impl IntoIterator<Item = &'a str>, percent: usize) -> bool {
    let (mut pairs, mut common) = (0, 0);
    for word in words {
        for pair in word.as_bytes().windows(2) {
            if pair.is_ascii() && !pair.iter().all(u8::is_ascii_digit) {
                pairs += 1;
                let mut known = PAIRS.as_bytes().chunks(2);
                common += usize::from(known.any(|known| known.eq_ignore_ascii_case(pair)));
            }
        }
    }
    pairs >= MIN_PAIRS && common * 100 < pairs * percent
}
