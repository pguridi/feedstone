//! The order of folders and feeds beside each other, as digits of a fraction.
//!
//! Positions sort as text. There is always one between two others, so a move changes only one row.

/// In the order in which they sort.
const DIGITS: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const MIDDLE: char = 'V';
const LAST: char = 'z';

/// Whether there is room before and after a position. A `0` at the end would leave none before it.
pub(super) fn is_valid(position: &str) -> bool {
    !position.is_empty() && !position.ends_with('0') && position.chars().all(|c| DIGITS.contains(c))
}

/// A position between two others. `None` is the start or the end. For two that are not in order it is
/// after the first.
pub(super) fn between(after: Option<&str>, before: Option<&str>) -> String {
    let after = after.unwrap_or_default();
    before
        .and_then(|before| inside(after, before))
        .unwrap_or_else(|| behind(after))
}

/// `count` positions in order between two others. All are short, because each halves what is left.
pub(super) fn run_between(after: Option<&str>, before: Option<&str>, count: usize) -> Vec<String> {
    let mut run = Vec::with_capacity(count);
    fill(&mut run, after, before, count);
    run
}

fn fill(run: &mut Vec<String>, after: Option<&str>, before: Option<&str>, count: usize) {
    if count == 0 {
        return;
    }
    let middle = between(after, before);
    fill(run, after, Some(&middle), count / 2);
    run.push(middle.clone());
    fill(run, Some(&middle), before, count - count / 2 - 1);
}

/// The next digit in place of the first one that has a next. Also after what is no position.
fn behind(after: &str) -> String {
    let digit = after.char_indices().find(|(_, c)| *c < LAST);
    let next = digit.and_then(|(at, c)| Some((at, DIGITS.chars().find(|next| *next > c)?)));
    match next {
        Some((at, next)) => format!("{}{next}", &after[..at]),
        None => format!("{after}{MIDDLE}"),
    }
}

/// `None` when nothing is between the two.
fn inside(after: &str, before: &str) -> Option<String> {
    let after: Vec<usize> = after.chars().map(value).collect();
    let before: Vec<usize> = before.chars().map(value).collect();
    // What is behind the end of a fraction is 0.
    let low = |at: usize| after.get(at).copied().unwrap_or(0);
    let at = (0..before.len()).find(|at| low(*at) != before[*at])?;
    let room = before[at].checked_sub(low(at))?;
    let mut position = text(&before[..at]);
    if room > 1 {
        position.push_str(&text(&[low(at) + room / 2]));
    } else if before.len() > at + 1 {
        position.push_str(&text(&before[at..=at]));
    } else {
        position.push_str(&text(&[low(at)]));
        // Half of what is left up to the end, because this gap can get many more.
        let mut at = at + 1;
        while low(at) == DIGITS.len() - 1 {
            position.push(LAST);
            at += 1;
        }
        position.push_str(&text(&[(low(at) + DIGITS.len()) / 2]));
    }
    Some(position)
}

fn value(digit: char) -> usize {
    DIGITS.find(digit).unwrap_or(0)
}

fn text(digits: &[usize]) -> String {
    digits
        .iter()
        .map(|digit| &DIGITS[*digit..=*digit])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(after: Option<&str>, before: Option<&str>) -> String {
        let new = between(after, before);
        assert!(is_valid(&new), "{after:?} {new} {before:?}");
        assert!(after.is_none_or(|after| after < &*new), "{after:?} {new}");
        assert!(
            before.is_none_or(|before| &*new < before),
            "{new} {before:?}"
        );
        new
    }

    /// Always the same numbers, so that a failure comes back.
    fn random(state: &mut u64, below: usize) -> usize {
        *state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*state >> 33) as usize % below
    }

    #[test]
    fn there_is_always_a_position_between_two() {
        let mut state = 1;
        let mut position = || {
            // Few digits, so that many start alike.
            let digits = ['0', '1', 'V', 'y', 'z'];
            let mut text: String = (0..random(&mut state, 6))
                .map(|_| digits[random(&mut state, 5)])
                .collect();
            text.push(digits[1 + random(&mut state, 4)]);
            text
        };
        let mut pairs = 0;
        while pairs < 1_000 {
            let (a, b) = (position(), position());
            check(Some(&a), None);
            check(None, Some(&a));
            if a != b {
                check(Some(a.as_str().min(&b)), Some(a.as_str().max(&b)));
                pairs += 1;
            }
        }
        check(None, None);
    }

    #[test]
    fn there_is_room_beside_those_of_migration_8() {
        let positions: Vec<_> = (1..=1_100).map(|n| format!("{n:08}V")).collect();
        for pair in positions.windows(2) {
            check(Some(&pair[0]), Some(&pair[1]));
        }
        check(None, positions.first().map(String::as_str));
        check(positions.last().map(String::as_str), None);
    }

    #[test]
    fn a_thousand_changes_at_one_place_stay_short() {
        let (mut last, mut first) = (None::<String>, None::<String>);
        let (mut low, mut high) = ("V".to_owned(), "W".to_owned());
        for n in 0..1_000 {
            last = Some(check(last.as_deref(), None));
            first = Some(check(None, first.as_deref()));
            low = check(Some(&low), Some("W"));
            high = check(Some("V"), Some(&high));
            for position in [last.as_ref().unwrap(), first.as_ref().unwrap(), &low, &high] {
                assert!(position.len() < 300, "{n}: {position}");
            }
        }
        // From both sides in turn, so that the gap itself gets smaller.
        let (mut low, mut high) = ("V".to_owned(), "W".to_owned());
        for n in 0..1_000 {
            let new = check(Some(&low), Some(&high));
            assert!(new.len() < 300, "{n}: {new}");
            *(if n % 2 == 0 { &mut low } else { &mut high }) = new;
        }
    }

    #[test]
    fn a_run_is_in_order_and_short() {
        for (after, before) in [
            (None, None),
            (Some("V"), None),
            (Some("zzz"), None),
            (Some("00000042V"), None),
            (Some("V"), Some("W")),
            (Some("V"), Some("V1")),
            (None, Some("001")),
        ] {
            let run = run_between(after, before, 10_000);
            assert_eq!(run.len(), 10_000);
            assert!(run.is_sorted_by(|a, b| a < b), "{after:?} {before:?}");
            assert!(after.is_none_or(|after| after < &*run[0]));
            assert!(before.is_none_or(|before| &*run[9_999] < before));
            let known = after.map_or(0, str::len).max(before.map_or(0, str::len));
            for position in &run {
                assert!(is_valid(position), "{position}");
                assert!(position.len() <= known + 8, "{position}");
            }
        }
        assert!(run_between(None, None, 0).is_empty());
    }

    /// As sync or damage may bring them. The caller stores valid ones before it needs the order.
    #[test]
    fn what_is_no_position_does_no_harm() {
        for text in ["", "0", "V0", "~", "V ", "é", "\u{10ffff}"] {
            assert!(!is_valid(text), "{text}");
            assert!(*between(Some(text), None) > *text, "{text}");
            between(None, Some(text));
            between(Some(text), Some("V"));
            between(Some("V"), Some(text));
        }
        assert!(*between(Some("W"), Some("V")) > *"W");
        assert!(*between(Some("V"), Some("V")) > *"V");
    }
}
