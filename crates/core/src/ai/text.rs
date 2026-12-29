//! What is left of a text before it goes to an AI.

use crate::extract::metadata::{is_hidden, is_joiner, start_of};

/// What ends the host of an address. Browsers read a backslash as a slash.
const ENDS: [char; 4] = ['/', '?', '#', '\\'];

/// Shortens the web addresses in a text, because a token can stand in them, and stops after `max` bytes. What
/// nobody sees goes too, and each gap becomes one space or one new line.
///
/// Of a private text only the hosts stay. A word counts as an address there also without `https://`. Of any
/// other the path stays too, and only what begins with a scheme or with `www.` counts.
pub(super) fn shortened(text: &str, is_private: bool, max: usize) -> String {
    let mut short = String::new();
    let mut gap = None;
    for part in text.split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        let seen: String = word
            .chars()
            .filter(|c| !c.is_control() && !is_hidden(*c))
            .collect();
        if !seen.is_empty() {
            short.extend(gap.take().filter(|_| !short.is_empty()));
            short.push_str(&short_word(seen, is_private));
            if short.len() >= max {
                break;
            }
        }
        if part.ends_with('\n') {
            gap = Some('\n');
        } else if part.len() > word.len() {
            gap = gap.or(Some(' '));
        }
    }
    start_of(&short, max).trim_end().to_owned()
}

fn short_word(word: String, is_private: bool) -> String {
    // They belong into words of some languages, but not into an address, which they could hide.
    let plain: String = word.chars().filter(|c| !is_joiner(*c)).collect();
    let short = match is_private {
        true => only_host(&plain),
        false => without_secrets(&plain),
    };
    short.unwrap_or(word)
}

/// `None` when there is no address in the word. What follows the host of the first one goes, whatever it is.
fn only_host(word: &str) -> Option<String> {
    let mut start = 0;
    while let Some(length) = word[start..].find(ENDS) {
        let end = start + length;
        let before = &word[start..end];
        if let Some(scheme) = before.strip_suffix(':') {
            let name =
                scheme.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "+-.".contains(c));
            let rest = &word[end..];
            let is_slash = |c: &char| matches!(c, '/' | '\\');
            let slashes = rest.chars().take(2).take_while(is_slash).count();
            let lead = &word[..start + name.len()];
            if slashes == 0 {
                return Some(word[..end].to_owned());
            }
            return Some(format!("{lead}{}", host_of(&rest[slashes..])));
        }
        let host = host_of(before);
        let is_local = host.to_ascii_lowercase().ends_with("localhost");
        if is_local || host.contains('.') || has_port(before) {
            return Some(format!("{}{host}", &word[..start]));
        }
        start = end + 1;
    }
    None
}

/// The host at the start of a text, without a login and a port.
fn host_of(text: &str) -> &str {
    let authority = text.split(ENDS).next().unwrap_or_default();
    let place = without_login(authority);
    match place.rsplit_once(':') {
        // The last part of an IPv6 address is no port.
        Some((host, port)) if !port.contains(']') => host,
        _ => place,
    }
}

fn without_login(authority: &str) -> &str {
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, place)| place)
}

fn has_port(authority: &str) -> bool {
    let port = authority.rsplit_once(':').map(|(_, port)| port);
    port.is_some_and(|port| !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit()))
}

/// Takes the login, the query and the fragment from each address in a word. `None` when there is none.
fn without_secrets(word: &str) -> Option<String> {
    let first = addresses_in(word)(0)?;
    let end = word[first..].find(['?', '#']);
    let word = end.map_or(word, |end| &word[..first + end]);
    let mut next = addresses_in(word);
    let mut short = String::new();
    let mut done = 0;
    // An address can stand in the path of another one.
    while let Some(start) = next(done) {
        short.push_str(&word[done..start]);
        let rest = &word[start..];
        let authority = &rest[..rest.find(ENDS).unwrap_or(rest.len())];
        let place = without_login(authority);
        // What is no port is the start of a password with a sign that ended it too early.
        let is_whole = place.ends_with([']', ':']) || !place.contains(':') || has_port(place);
        if !is_whole {
            return Some(short + host_of(place));
        }
        short.push_str(place);
        done = start + authority.len();
    }
    Some(short + &word[done..])
}

/// Tells where the login or the host of the next address begins, from a place on that only grows. So a long word
/// is read once, however many addresses a hostile feed puts into it.
fn addresses_in(word: &str) -> impl FnMut(usize) -> Option<usize> {
    let is_alone = |at: &usize| !word[..*at].ends_with(char::is_alphanumeric);
    let lower = word.to_ascii_lowercase();
    let hosts = lower.match_indices("www.").map(|(at, _)| at);
    let hosts: Vec<_> = hosts.filter(is_alone).collect();
    let schemes: Vec<_> = word.match_indices("://").map(|(at, _)| at).collect();
    let (mut hosts, mut schemes) = (hosts.into_iter().peekable(), schemes.into_iter().peekable());
    move |from| {
        while hosts.next_if(|at| *at < from).is_some() {}
        while schemes.next_if(|at| *at < from).is_some() {}
        let scheme = schemes.peek().map(|at| at + "://".len());
        // Behind a scheme, `www.` is only the host.
        match (scheme, hosts.peek().copied()) {
            (Some(scheme), Some(www)) => Some(scheme.min(www)),
            (scheme, www) => scheme.or(www),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::shortened;

    const ALL: usize = 1_000_000;

    #[track_caller]
    fn check(is_private: bool, cases: &[(&str, &str)]) {
        for (text, expected) in cases {
            assert_eq!(shortened(text, is_private, ALL), *expected, "{text:?}");
        }
    }

    #[test]
    fn a_private_text_keeps_only_hosts() {
        check(
            true,
            &[
                ("See https://a.example/x?token=1 now", "See a.example now"),
                ("a.example/x and a.example?x", "a.example and a.example"),
                ("(https://a.example/x)", "(a.example"),
                ("a.example#x", "a.example"),
                ("https://a.example", "a.example"),
                ("https://ana:pw@a.example/x", "a.example"),
                ("ana:pw@a.example/x", "a.example"),
                ("https://ana:p@w@a.example:81/x", "a.example"),
                // Without a dot.
                ("http://intranet/x", "intranet"),
                ("localhost/x LOCALHOST:3000/x", "localhost LOCALHOST"),
                ("server:8080/x", "server"),
                ("http://[::1]:80/x", "[::1]"),
                // Other schemes.
                ("feed:https://a.example/x", "feed:a.example"),
                ("zoommtg://a.example/join?pwd=x", "a.example"),
                ("magnet:?xt=secret", "magnet:"),
                ("mailto:ana@a.example?body=x", "a.example"),
                ("file:///Users/ana", ""),
                (r"https:\\a.example\x", "a.example"),
                ("https:/a.example/x", "a.example"),
                // Behind another word, and one in another.
                ("and/or/a.example/x", "and/or/a.example"),
                ("x|https://a.example/x", "x|a.example"),
                ("https://a.example/x,https://b.example/y", "a.example"),
                ("a.example/x?u=https://b.example/y", "a.example"),
                // Characters that nobody sees.
                ("https:\u{200b}//a.example/x", "a.example"),
                ("https:\u{200d}//a.example/x", "a.example"),
                ("a.exam\u{ad}ple\u{2060}/x", "a.example"),
                ("local\u{200c}host/x", "localhost"),
                // The price.
                ("node.js/express", "node.js"),
                // No addresses.
                ("and/or", "and/or"),
                ("Really? 1/2 #tag", "Really? 1/2 #tag"),
                (
                    "ana@a.example wrote a.example.",
                    "ana@a.example wrote a.example.",
                ),
            ],
        );
    }

    #[test]
    fn a_public_text_keeps_the_path() {
        check(
            false,
            &[
                (
                    "See https://a.example/x/y?token=1#z now",
                    "See https://a.example/x/y now",
                ),
                ("(https://a.example/x)", "(https://a.example/x)"),
                ("https://ana:pw@a.example/x", "https://a.example/x"),
                ("https://ana:p@w@a.example/x", "https://a.example/x"),
                ("https://ana:p/w@a.example/x", "https://ana"),
                ("https://ana:p?w@a.example/x", "https://ana"),
                ("https://a.example:81/x", "https://a.example:81/x"),
                ("https://[::1]:80/x?y", "https://[::1]:80/x"),
                ("https://a.example?x", "https://a.example"),
                ("https://a.example/@ana", "https://a.example/@ana"),
                ("www.a.example/x?y", "www.a.example/x"),
                ("(WWW.a.example/x?y)", "(WWW.a.example/x"),
                ("ftp://ana:pw@a.example/x", "ftp://a.example/x"),
                (
                    "https://old.example/https://ana:pw@a.example/x?y",
                    "https://old.example/https://a.example/x",
                ),
                (
                    "https:\u{200d}//ana:pw@a.example/x\u{200b}?y",
                    "https://a.example/x",
                ),
            ],
        );
    }

    #[test]
    fn words_with_a_slash_stay_in_public_texts() {
        for text in [
            "node.js/express",
            "and/or",
            "a.example/x?y",
            "Really?",
            "awww.so/x?y",
        ] {
            check(false, &[(text, text)]);
        }
    }

    #[test]
    fn what_nobody_sees_goes_and_words_stay_whole() {
        for is_private in [true, false] {
            check(
                is_private,
                &[
                    (
                        "  a \t b\u{a0}c\r\n\n d \u{202e}\u{200b} e\0 ",
                        "a b c\nd e",
                    ),
                    // Persian needs the one, an emoji the other.
                    (
                        "می\u{200c}خواهم 👩\u{200d}💻",
                        "می\u{200c}خواهم 👩\u{200d}💻",
                    ),
                    ("", ""),
                    ("\u{200b} \u{ad}", ""),
                ],
            );
        }
    }

    /// A feed can send one long word that is full of addresses.
    #[test]
    fn a_word_of_many_addresses_takes_no_time() {
        let start = std::time::Instant::now();
        for one in ["a://", "www.a/", "a://www.a/"] {
            let word = one.repeat(300_000 / one.len());
            for is_private in [true, false] {
                shortened(&word, is_private, 4_000);
            }
        }
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    }

    /// Cut before the address is shortened, half of a password would look like a host.
    #[test]
    fn the_end_is_cut_after_addresses_are_shortened() {
        let text = "https://ana:password@a.example/x";
        for max in 0..60 {
            for is_private in [true, false] {
                let short = shortened(text, is_private, max);
                assert!(short.len() <= max && !short.contains("ana"), "{short}");
            }
        }
        assert_eq!(shortened("aé b", false, 2), "a");
        assert_eq!(shortened("aé b", false, 4), "aé");
    }
}
