//! Reads tags the way HTML does, in one pass and without building a tree.

use std::collections::HashSet;

/// The parser stores shorter names without a table.
const LONG_NAME: usize = 8;

pub(super) enum Token<'a> {
    Text(&'a str),
    Start(Tag<'a>),
    End(Tag<'a>),
}

#[derive(Clone, Copy)]
pub(super) struct Tag<'a> {
    /// In lower case.
    pub name: &'a str,
    /// Everything between the name and the end of the tag, as written.
    pub attributes: &'a str,
    pub attribute_count: usize,
    pub self_closing: bool,
}

impl<'a> Tag<'a> {
    /// The raw value of an attribute, with character references left as they are.
    pub fn attribute(&self, name: &str) -> Option<&'a str> {
        let mut found = None;
        read_attributes(self.attributes, 0, |key, value| {
            if found.is_none() && key.eq_ignore_ascii_case(name) {
                found = Some(value);
            }
        });
        found
    }
}

pub(super) struct Scanner<'a> {
    html: &'a str,
    /// The same text in lower case, so positions match.
    lower: &'a str,
    position: usize,
    long_names: HashSet<&'a str>,
}

impl<'a> Scanner<'a> {
    /// `lower` is `html.to_ascii_lowercase()`.
    pub fn new(html: &'a str, lower: &'a str) -> Self {
        debug_assert_eq!(html.len(), lower.len());
        Self {
            html,
            lower,
            position: 0,
            long_names: HashSet::new(),
        }
    }

    /// The next piece of text or tag; comments are skipped. `foreign` says whether the current
    /// element is SVG or MathML, where `<![CDATA[` starts text instead of a comment.
    pub fn next(&mut self, foreign: bool) -> Option<Token<'a>> {
        let bytes = self.html.as_bytes();
        loop {
            let start = self.position;
            let open = self.next_markup();
            if open > start {
                self.position = open;
                return Some(Token::Text(&self.html[start..open]));
            }
            let rest = &self.html[open..];
            if bytes.get(open + 1)?.is_ascii_alphabetic() {
                return self.tag(open + 1).map(Token::Start);
            }
            if rest.starts_with("</") && bytes[open + 2].is_ascii_alphabetic() {
                return self.tag(open + 2).map(Token::End);
            }
            if foreign && rest.starts_with("<![CDATA[") {
                let text = open + 9;
                let end = find(self.html, text, "]]>");
                self.position = end.map_or(bytes.len(), |end| end + 3);
                return Some(Token::Text(&self.html[text..end.unwrap_or(bytes.len())]));
            }
            self.position = if rest.starts_with("<!--") {
                comment_end(self.html, open)
            } else {
                find(self.html, open + 1, ">").map_or(bytes.len(), |end| end + 1)
            };
        }
    }

    /// Where the next tag or comment starts, or the end. A `<` followed by anything else is text.
    fn next_markup(&self) -> usize {
        let bytes = self.html.as_bytes();
        let mut from = self.position;
        while let Some(open) = self.html[from..].find('<').map(|at| from + at) {
            match bytes.get(open + 1) {
                Some(b'!' | b'?') => return open,
                Some(b'/') if open + 2 < bytes.len() => return open,
                Some(byte) if byte.is_ascii_alphabetic() => return open,
                _ => from = open + 1,
            }
        }
        bytes.len()
    }

    fn tag(&mut self, name: usize) -> Option<Tag<'a>> {
        let bytes = self.html.as_bytes();
        let length = bytes[name..].iter().position(|&byte| ends_name(byte));
        let attributes = name + length.unwrap_or(bytes.len() - name);
        let mut attribute_count = 0;
        let long_names = &mut self.long_names;
        let mut see = |name: &'a str| {
            if name.len() >= LONG_NAME {
                long_names.insert(name);
            }
        };
        see(&self.lower[name..attributes]);
        let end = read_attributes(self.html, attributes, |name, _| {
            attribute_count += 1;
            see(name);
        });
        // A tag cut off by the end of the page is ignored.
        self.position = end.map_or(bytes.len(), |(end, _)| end);
        end.map(|(end, self_closing)| Tag {
            name: &self.lower[name..attributes],
            attributes: &self.html[attributes..end],
            attribute_count,
            self_closing,
        })
    }

    /// How many different long names tags and attributes had so far.
    pub fn long_names(&self) -> usize {
        self.long_names.len()
    }

    /// Skips the content of a tag that only holds text, such as `<style>`, and its closing tag,
    /// which is returned.
    pub fn skip_text_only(&mut self, name: &str) -> Option<Tag<'a>> {
        let end = if name == "script" {
            script_end(self.lower, self.position)
        } else {
            text_only_end(self.lower, self.position, name)
        };
        if let Some(end) = end {
            return self.tag(end + 2);
        }
        self.skip_all();
        None
    }

    /// Like `next` for HTML read without a tree: tags that only hold text are skipped with their
    /// content.
    pub fn next_outside_text_only(&mut self) -> Option<Token<'a>> {
        loop {
            match self.next(false)? {
                Token::Start(tag) if is_text_only(tag.name) => {
                    self.skip_text_only(tag.name);
                }
                token => return Some(token),
            }
        }
    }

    pub fn skip_all(&mut self) {
        self.position = self.html.len();
    }
}

/// Tags whose content is only text, when they are HTML and not SVG or MathML.
pub(super) fn is_text_only(name: &str) -> bool {
    matches!(
        name,
        "script" | "style" | "title" | "textarea" | "xmp" | "iframe" | "noembed" | "noframes"
    )
}

/// Whether every one of these tags is closed later, each by its own name. A closing tag too many
/// also counts as no.
pub(super) fn closes_all(html: &str, lower: &str, names: &[&str]) -> bool {
    let mut scanner = Scanner::new(html, lower);
    let mut open = vec![0_usize; names.len()];
    while let Some(token) = scanner.next_outside_text_only() {
        let (tag, starts) = match token {
            Token::Text(_) => continue,
            Token::Start(tag) => (tag, true),
            Token::End(tag) => (tag, false),
        };
        let Some(place) = names.iter().position(|name| *name == tag.name) else {
            continue;
        };
        if starts {
            open[place] += 1;
        } else if open[place] == 0 {
            return false;
        } else {
            open[place] -= 1;
        }
    }
    open.iter().all(|&count| count == 0)
}

fn find(text: &str, from: usize, what: &str) -> Option<usize> {
    text.get(from..)?.find(what).map(|at| from + at)
}

fn ends_name(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>')
}

/// Reads attributes from `at`, just after a tag's name. Returns where the tag ends and whether it
/// closes itself, or `None` when the text ends first.
fn read_attributes<'a>(
    text: &'a str,
    mut at: usize,
    mut visit: impl FnMut(&'a str, &'a str),
) -> Option<(usize, bool)> {
    let bytes = text.as_bytes();
    let skip = |mut at: usize, stop: &dyn Fn(u8) -> bool| {
        while !stop(*bytes.get(at)?) {
            at += 1;
        }
        Some(at)
    };
    loop {
        at = skip(at, &|byte| !byte.is_ascii_whitespace())?;
        match bytes[at] {
            b'>' => return Some((at + 1, false)),
            b'/' if *bytes.get(at + 1)? == b'>' => return Some((at + 2, true)),
            b'/' => at += 1,
            _ => {
                // The first character belongs to the name even when it is `=`.
                let name = at;
                at = skip(at + 1, &|byte| ends_name(byte) || byte == b'=')?;
                let name = &text[name..at];
                let mut value = "";
                let equals = skip(at, &|byte| !byte.is_ascii_whitespace())?;
                if bytes[equals] == b'=' {
                    at = skip(equals + 1, &|byte| !byte.is_ascii_whitespace())?;
                    let quote = bytes[at];
                    if matches!(quote, b'"' | b'\'') {
                        let end = skip(at + 1, &|byte| byte == quote)?;
                        value = &text[at + 1..end];
                        at = end + 1;
                    } else {
                        let end = skip(at, &|byte| byte.is_ascii_whitespace() || byte == b'>')?;
                        value = &text[at..end];
                        at = end;
                    }
                }
                visit(name, value);
            }
        }
    }
}

/// Where the comment starting at `open` ends.
fn comment_end(text: &str, open: usize) -> usize {
    // From the opening dashes, because `<!-->` is a whole comment.
    let mut from = open + 2;
    while let Some(dashes) = find(text, from, "--") {
        let rest = &text[dashes + 2..];
        if rest.starts_with('>') {
            return dashes + 3;
        }
        if rest.starts_with("!>") && dashes >= open + 4 {
            return dashes + 4;
        }
        from = dashes + 1;
    }
    text.len()
}

/// Whether `text` has this tag's opening, such as `</style`, followed by the end of the name.
fn is_tag(text: &str, open: &str, name: &str) -> bool {
    text.strip_prefix(open)
        .and_then(|rest| rest.strip_prefix(name))
        .and_then(|rest| rest.bytes().next())
        .is_some_and(ends_name)
}

fn text_only_end(lower: &str, mut from: usize, name: &str) -> Option<usize> {
    loop {
        let open = find(lower, from, "</")?;
        if is_tag(&lower[open..], "</", name) {
            return Some(open);
        }
        from = open + 2;
    }
}

/// Inside a script, `<!--` followed by `<script` hides the next `</script>`.
fn script_end(lower: &str, mut from: usize) -> Option<usize> {
    let (mut comment, mut nested) = (false, false);
    loop {
        from += lower.get(from..)?.find(['<', '-'])?;
        let rest = &lower[from..];
        if comment && rest.starts_with("-->") {
            (comment, nested) = (false, false);
            from += 3;
        } else if !comment && rest.starts_with("<!--") {
            comment = true;
            from += 2;
        } else if is_tag(rest, "</", "script") {
            if !nested {
                return Some(from);
            }
            nested = false;
            from += 8;
        } else {
            nested |= comment && is_tag(rest, "<", "script");
            from += 1;
        }
    }
}
