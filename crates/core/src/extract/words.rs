//! Counting words.

/// Fewer words are hardly a sentence, but a caption, a button or a link.
pub(crate) const MIN_SENTENCE: u32 = 8;

/// Words are what stands between spaces. Japanese and Chinese have none, so there every two characters
/// count as one word.
pub(crate) fn count_words(text: &str) -> u32 {
    let words = text
        .split(|c: char| c.is_whitespace() || is_unspaced(c))
        .filter(|word| word.contains(char::is_alphanumeric));
    let characters = text.chars().filter(|c| is_unspaced(*c));
    let count = words.count() + characters.count().div_ceil(2);
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Whether this is a character of Japanese or Chinese, and no mark.
pub(super) fn is_unspaced(c: char) -> bool {
    matches!(c,
        '\u{3005}'..='\u{3007}'     // Repeats the character before it, and zero
        | '\u{3040}'..='\u{30ff}'   // Hiragana and Katakana
        | '\u{31f0}'..='\u{31ff}'
        | '\u{3400}'..='\u{4dbf}'   // Han
        | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{ff66}'..='\u{ff9f}'   // Narrow Katakana
        | '\u{20000}'..='\u{3ffff}'
    ) && c.is_alphanumeric()
}

#[cfg(test)]
mod tests {
    use super::count_words;

    #[test]
    fn languages_with_spaces_count_the_words_between_them() {
        for (text, count) in [
            ("", 0),
            (" \n - … ", 0),
            ("The keeper's well-known light — back in 2026.", 7),
            ("El faro volverá a brillar, según el concejo.", 8),
            ("A luz do farol não voltará; é o que diz o conselho.", 12),
            ("https://a.example/one-two v1.2.3", 2),
            ("등대의 불빛이 돌아온다", 3),
        ] {
            assert_eq!(count_words(text), count, "{text:?}");
        }
    }

    #[test]
    fn japanese_and_chinese_count_one_word_for_two_characters() {
        for (text, count) in [
            ("灯台", 1),
            ("灯", 1),
            ("灯台の光が港に戻る。", 5),
            ("港口的灯塔，重新亮了起来！", 6),
            ("データベース", 3),
            // Written with a mark of its own, which is no character.
            ("か\u{3099}か\u{3099}", 1),
            // Spaces and lines change nothing.
            ("灯 台\nの 光", 2),
            // Words of another script in between.
            ("新しいiPhone 17を発売", 5),
            ("Rust言語", 2),
            ("𠮷野家", 2),
        ] {
            assert_eq!(count_words(text), count, "{text:?}");
        }
        assert_eq!(count_words(&"灯".repeat(400)), 200);
    }
}
