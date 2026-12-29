//! What is left of a text before it goes to an AI.

use std::net::Ipv4Addr;
use std::ops::Range;

use crate::extract::metadata::{is_hidden, is_joiner, start_of};

/// What ends the host of an address. Browsers read a backslash as a slash.
const ENDS: [char; 4] = ['/', '?', '#', '\\'];
/// How often an address can be encoded and is still found.
const MAX_ENCODED: usize = 4;

/// Shortens the web addresses in a text, because a token can stand in them, and stops after `max` bytes. What
/// nobody sees goes too, and each gap becomes one space or one new line.
///
/// Of a private text only the hosts stay. A word counts as an address there also without `https://`, and one with a
/// login also without a slash. Of any other the path stays too, and only what begins with a scheme or with `www.`
/// counts. An address that is percent-encoded is one too.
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
    // Usual paths have encoded letters and stay as they are.
    let addresses = |text: &str| text.matches("://").count();
    let decoded = decoded(&plain).filter(|one| is_private || addresses(one) > addresses(&plain));
    let text = decoded.as_ref().unwrap_or(&plain);
    let short = match is_private {
        true => only_host(text),
        false => without_secrets(text),
    };
    short.unwrap_or(word)
}

/// Without percent-encoding, or `None` when there is none.
fn decoded(word: &str) -> Option<String> {
    if !word.contains('%') {
        return None;
    }
    let mut text = word.to_owned();
    for _ in 0..MAX_ENCODED {
        let Some(next) = decoded_once(&text) else {
            break;
        };
        text = next;
    }
    text.retain(|c| !c.is_control() && !is_hidden(c) && !is_joiner(c));
    (text != word).then_some(text)
}

fn decoded_once(text: &str) -> Option<String> {
    let mut parts = text.split('%');
    let mut bytes = parts.next()?.as_bytes().to_vec();
    let mut is_encoded = false;
    for part in parts {
        let part = part.as_bytes();
        let digit = |at: usize| part.get(at).and_then(|c| char::from(*c).to_digit(16));
        if let (Some(high), Some(low)) = (digit(0), digit(1)) {
            bytes.push((high * 16 + low) as u8);
            bytes.extend(&part[2..]);
            is_encoded = true;
        } else {
            bytes.push(b'%');
            bytes.extend(part);
        }
    }
    is_encoded.then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// `None` when there is no address in the word. What follows the host of the first one goes, whatever it is.
fn only_host(word: &str) -> Option<String> {
    let colon = word.find(':');
    let mut has_fraction = false;
    let mut start = 0;
    loop {
        let length = word[start..].find(ENDS);
        let end = length.map_or(word.len(), |length| start + length);
        let before = &word[start..end];
        if let Some(scheme) = before.strip_suffix(':').filter(|_| length.is_some()) {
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
        if let Some(lead) = colon.and_then(|colon| before_login(word, colon, start..end)) {
            return Some(format!("{lead}{host}"));
        }
        // At its end, a word with a dot is no address.
        length?;
        let is_local = host.to_ascii_lowercase().ends_with("localhost");
        let has_port = has_port(before);
        let rest = &word[end + 1..];
        let is_fraction = !has_port && is_number(host) && begins_with_number(rest);
        if is_local || ((host.contains('.') || has_port) && !is_fraction) {
            return Some(format!("{}{host}", &word[..start]));
        }
        has_fraction |= is_fraction;
        // Perhaps it was an address.
        if has_fraction && !rest.is_empty() && word[end..].starts_with(['?', '#']) {
            return Some(word[..end].to_owned());
        }
        start = end + 1;
    }
}

/// What stands before a login with a password, such as `ana:pw@`, that ends in this part of a word. In doubt it is one,
/// because a password can have any sign in it.
fn before_login(word: &str, colon: usize, part: Range<usize>) -> Option<&str> {
    let at = part.start + word[part.clone()].rfind('@')?;
    let place = &word[at + 1..part.end];
    let is_host = place.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '[');
    let is_login = at > colon + 1 && (is_host || place.contains('.'));
    let is_name = |c: char| c.is_ascii() && !"(<[{\"'|,;".contains(c);
    is_login.then(|| word[..colon].trim_end_matches(is_name))
}

/// Whether what looks like a host ends with a number, as in "3.5/10". Hardly any name of a host does, only an address of
/// four numbers. Without spaces a whole sentence can stand before both.
fn is_number(host: &str) -> bool {
    let after = |is_part: fn(char) -> bool| &host[host.trim_end_matches(is_part).len()..];
    let last = after(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let numbers = after(|c| c.is_ascii_digit() || c == '.');
    let start = numbers.rmatch_indices('.').nth(3);
    let last_four = start.map_or(numbers, |(at, _)| &numbers[at + 1..]);
    !last.is_empty()
        && !last.contains(|c: char| c.is_ascii_alphabetic())
        && last_four.parse::<Ipv4Addr>().is_err()
}

/// Whether a number stands here alone, as the "10" of "3.5/10", or nothing at all. In doubt it is a part of a path.
fn begins_with_number(text: &str) -> bool {
    let rest = text.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    let is_alone = rest.is_empty()
        || rest == "?"
        || rest.starts_with(|c: char| !c.is_ascii() || ",;!)]\"'".contains(c));
    is_alone && (text.is_empty() || rest.len() < text.len())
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
    fn a_login_needs_no_slash_after_it() {
        check(
            true,
            &[
                ("ana:password@host now", "host now"),
                ("(ana:p:w@a.example:81),", "(a.example"),
                ("ana:p/w@a.example", "a.example"),
                ("ana:pw@intranet/x", "intranet"),
                ("请看ana:pw@a.example。谢谢", "请看a.example。谢谢"),
                // No password.
                (
                    "ana@a.example cc:@ana 你好:我们@微博",
                    "ana@a.example cc:@ana 你好:我们@微博",
                ),
            ],
        );
    }

    #[test]
    fn an_encoded_address_is_an_address() {
        let whole = "https%3A%2F%2Fana%3Apw%40a.example%2Fx%3ftoken%3D1";
        let twice = whole.replace('%', "%25");
        check(
            true,
            &[
                (whole, "a.example"),
                (&twice, "a.example"),
                ("a.example%2Fx%3Ftoken%3D1", "a.example"),
                ("ana%3Apw%40a.example", "a.example"),
                (&format!("{whole},https://b.example/"), "a.example"),
                ("100% 5%2F6 %zz %", "100% 5%2F6 %zz %"),
            ],
        );
        check(
            false,
            &[
                (whole, "https://a.example/x"),
                (&twice, "https://a.example/x"),
                (
                    &format!("https://old.example/{whole}"),
                    "https://old.example/https://a.example/x",
                ),
                // Usual paths stay as they are.
                ("https://a.example/a%20b%3Fc", "https://a.example/a%20b%3Fc"),
            ],
        );
    }

    /// What stands before the address can look like a part of it, and a network at home can have any name.
    #[test]
    fn a_home_address_with_something_stuck_to_it_keeps_no_token() {
        for (address, host) in [
            ("see...192.168.1.2/x", "see...192.168.1.2"),
            ("v1.192.168.1.2/x", "v1.192.168.1.2"),
            ("1.192.168.1.2:80/x", "1.192.168.1.2"),
            ("用户1.2/x", "用户1.2"),
            ("nas.2/x", "nas.2"),
            ("127.1:3000/x", "127.1"),
            ("2130706433:8080/x", "2130706433"),
            ("nas.2/10", "nas.2"),
            ("nas.2", "nas.2"),
        ] {
            for secret in ["?token=S", "#token=S"] {
                check(true, &[(&format!("{address}{secret}"), host)]);
            }
        }
        check(
            true,
            &[
                // Also in the path.
                ("nas.2/share/S", "nas.2"),
                ("127.1:3000/9S", "127.1"),
                ("nas.2/9/S", "nas.2"),
                ("nas.2/9用户?token=S", "nas.2/9用户"),
                ("1.192.168.1.2/9S", "1.192.168.1.2"),
                ("nas.2/1,https://a.example/x?token=S", "nas.2/1,a.example"),
            ],
        );
    }

    /// Without spaces a whole sentence is one word.
    #[test]
    fn a_number_is_no_host() {
        check(
            true,
            &[
                (
                    "这部电影评分3.5/10，非常好看。",
                    "这部电影评分3.5/10，非常好看。",
                ),
                ("上半场，评分3.5-4/10。", "上半场，评分3.5-4/10。"),
                ("3.5/10，见a.example/x?token=1", "3.5/10，见a.example"),
                (
                    "3.5/10，见https://a.example/x?token=1",
                    "3.5/10，见a.example",
                ),
                ("3.5/10? 2024.12.29/30", "3.5/10? 2024.12.29/30"),
                // In doubt it is an address.
                ("比分3:2/上半场 3.5/km", "比分3 3.5"),
                (
                    "192.168.1.2/x 在192.168.1.2:80/x",
                    "192.168.1.2 在192.168.1.2",
                ),
                ("server-1:80/x", "server-1"),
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
        for one in [
            "a://",
            "www.a/",
            "a://www.a/",
            "3.5/",
            "%2525",
            "a:b@@/",
            "a%3A%2F%2F",
        ] {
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
