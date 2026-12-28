//! Finds what makes an MP4 file name other files. The player of macOS fetches those by itself, also from
//! this computer, and also when the file says that it is an ordinary MP4.
//!
//! It looks for the names of the boxes in all bytes instead of following the boxes, because a hostile file
//! can be built so that the player follows them in another way.

/// How much from before and after a chunk is needed to see what lies across its ends.
pub(super) const EDGE: usize = 128;

/// The boxes looked for are much smaller. The same letters in the middle of sound have any number before
/// them, and this tells the two apart.
const MAX_BOX: u32 = 1 << 20;

/// As many files as a `dref` may list, which all have to be this one. Usually it is one.
const MAX_FILES: u32 = 8;

/// Whether these bytes of an MP4 file name another file. What is cut off at an end is not judged: it is
/// seen when the bytes beside it are there.
pub(super) fn names_a_file(bytes: &[u8]) -> bool {
    let names = bytes.windows(4).enumerate();
    let mut names = names.filter(|(_, name)| name[0].is_ascii_lowercase());
    names.any(|(place, name)| match name {
        // A reference movie, and an index that is packed, so that nobody sees what is in it.
        b"rmra" | b"cmov" => is_small(size(bytes, place)) && is_small(number(bytes, place + 4)),
        // How it is packed. This box has nothing but a name, and a size of 32 or 64 bits.
        b"dcom" => matches!(size(bytes, place), Some(1 | 12)),
        // Where a movie is. The kind stands later when the size has 64 bits.
        b"rdrf" => is_kind(bytes, place + 8) || is_kind(bytes, place + 16),
        // Where the samples of a track are.
        b"dref" => is_dref(bytes, place) && lists_another(bytes, place),
        _ => false,
    })
}

fn number(bytes: &[u8], place: usize) -> Option<u32> {
    let bytes = bytes.get(place..)?.first_chunk()?;
    Some(u32::from_be_bytes(*bytes))
}

/// The size of the box with a name at this place.
fn size(bytes: &[u8], place: usize) -> Option<u32> {
    number(bytes, place.checked_sub(4)?)
}

/// Also 0 and 1, which stand for a size that is written elsewhere.
fn is_small(size: Option<u32>) -> bool {
    size.is_some_and(|size| size <= MAX_BOX)
}

/// A way to name a file.
fn is_kind(bytes: &[u8], place: usize) -> bool {
    let kind = bytes.get(place..place + 4);
    kind.is_some_and(|kind| matches!(kind, b"url " | b"urn " | b"alis" | b"rsrc" | b"cios"))
}

/// Whether it can be a box, and is not only the same letters. One sign is enough.
fn is_dref(bytes: &[u8], place: usize) -> bool {
    is_small(size(bytes, place))
        // A track names its file with 16 bits.
        || number(bytes, place + 8).is_some_and(|count| count <= 0xffff)
        || is_kind(bytes, place + 16)
}

/// Whether a `dref` is anything else than a list of entries that all say "in this file".
fn lists_another(bytes: &[u8], place: usize) -> bool {
    let Some(count) = number(bytes, place + 8) else {
        return false;
    };
    let is_whole = |size| count <= MAX_FILES && size == 16 + 12 * count;
    let is_other = |entry: usize| {
        let start = place + 12 + 12 * entry;
        let flags = number(bytes, start + 8);
        number(bytes, start).is_some_and(|size| size != 12)
            || flags.is_some_and(|flags| flags & 1 == 0 || !is_kind(bytes, start + 4))
    };
    size(bytes, place).is_some_and(|size| !is_whole(size))
        || (0..count.min(MAX_FILES) as usize).any(is_other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(name: &[u8], content: &[u8]) -> Vec<u8> {
        let size = (content.len() as u32 + 8).to_be_bytes();
        [&size, name, content].concat()
    }

    /// With a size of 64 bits.
    fn large(name: &[u8], content: &[u8]) -> Vec<u8> {
        let size = (content.len() as u64 + 16).to_be_bytes();
        [&[0, 0, 0, 1], name, &size, content].concat()
    }

    fn dref(entries: &[Vec<u8>]) -> Vec<u8> {
        let count = (entries.len() as u32).to_be_bytes();
        boxed(b"dref", &[&[0; 4], &count[..], &entries.concat()].concat())
    }

    fn reference() -> Vec<u8> {
        [&[0; 4], &b"url \0\0\0\x14http://127.0.0.1/a\0"[..]].concat()
    }

    #[test]
    fn a_file_with_all_its_samples_is_good() {
        let here = boxed(b"url ", &[0, 0, 0, 1]);
        for good in [
            dref(&[here.clone()]),
            dref(&[boxed(b"alis", &[0, 0, 0, 1]), here.clone()]),
            dref(&vec![here; 8]),
            // Only letters: in a text, and in the middle of sound.
            b"The boxes rmra, cmov, dcom, rdrf and dref of a url ".to_vec(),
            b"\x91\x02\x33\x04rmra\x91\x02\x33\x04".to_vec(),
            b"\x91\x02\x33\x04dref\x91\x02\x33\x04\x91\x02\x33\x04\x91\x02\x33\x04\x91\x02\x33\x04"
                .to_vec(),
            vec![],
        ] {
            assert!(!names_a_file(&good), "{}", good.escape_ascii());
        }
    }

    #[test]
    fn a_file_that_names_another_is_found() {
        let here = boxed(b"url ", &[0, 0, 0, 1]);
        let there = boxed(b"url ", b"\0\0\0\0http://127.0.0.1/a\0");
        let mut claims_none = dref(&[there.clone()]);
        claims_none[15] = 0;
        let mut claims_many = dref(&[here.clone(), there.clone()]);
        claims_many[12..16].fill(0xff);
        let mut huge = dref(&[there.clone()]);
        huge[0] = 0x40;
        for bad in [
            dref(&[there.clone()]),
            dref(&[here.clone(), there.clone()]),
            dref(&[boxed(b"alis", b"\0\0\0\0alias")]),
            // The flag says that it is this file, but there is an address.
            dref(&[boxed(b"url ", b"\0\0\0\x01http://127.0.0.1/a\0")]),
            dref(&[large(b"url ", b"\0\0\0\0http://127.0.0.1/a\0")]),
            dref(&vec![here; 9]),
            large(b"dref", &dref(&[there])[8..]),
            claims_none,
            claims_many,
            huge,
            boxed(b"rmra", &boxed(b"free", b"")),
            large(b"rmra", b""),
            boxed(b"rdrf", &reference()),
            large(b"rdrf", &reference()),
            boxed(b"cmov", &boxed(b"free", b"")),
            boxed(b"dcom", b"zlib"),
            large(b"dcom", b"zlib"),
        ] {
            let inside = [&[0xaa; 50], &bad[..], &[0xaa; 50]].concat();
            assert!(names_a_file(&inside), "{}", bad.escape_ascii());
        }
    }

    #[test]
    fn what_the_edges_need_is_enough() {
        let here = boxed(b"url ", &[0, 0, 0, 1]);
        let last = boxed(b"url ", b"\0\0\0\0http://127.0.0.1/a\0");
        let entries = [vec![here; 7], vec![last]].concat();
        let mut bad = dref(&entries);
        // So that only the last entry is wrong.
        bad[..4].copy_from_slice(&112_u32.to_be_bytes());
        let bytes = [&[0xaa; 300], &bad[..], &[0xaa; 300]].concat();
        // Wherever a chunk ends.
        for end in 250..450 {
            let across = &bytes[end - EDGE..end + EDGE];
            let sides = [&bytes[..end], &bytes[end..], across];
            assert!(sides.into_iter().any(names_a_file), "{end}");
        }
    }
}
