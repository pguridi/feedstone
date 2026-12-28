//! Recognises audio and video by the first bytes, which are hostile.

/// The type of a file, or `None` for what is not played. A playlist is text, so it is never one of
/// these, in whatever encoding.
pub(super) fn mime(bytes: &[u8]) -> Option<&'static str> {
    let at = |place: usize| bytes.get(place..place + 4);
    if let Some(sound) = sound(bytes) {
        // Every four bytes are also the size of a box, so a movie can begin like any sound.
        (!at(4).is_some_and(is_box)).then_some(sound)
    } else if at(4)? == b"ftyp" {
        match at(8)? {
            b"M4A " | b"M4B " => Some("audio/mp4"),
            // Pictures.
            b"avif" | b"avis" | b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx"
            | b"mif1" | b"msf1" => None,
            // Of QuickTime. It may only name other files, which the player would fetch. This is no defence
            // against a file with a false brand.
            b"qt  " => None,
            _ => Some("video/mp4"),
        }
    } else {
        None
    }
}

/// Whether a movie may begin with a box of this name, after its size. Tags, Ogg and FLAC have no letter
/// at this place. Only MP3 or AAC that was cut out of a stream could have the same four by chance.
fn is_box(name: &[u8]) -> bool {
    const NAMES: [&[u8]; 15] = [
        b"ftyp", b"moov", b"moof", b"mdat", b"free", b"skip", b"wide", b"uuid", b"pnot", b"PICT",
        b"junk", b"styp", b"sidx", b"meta", b"udta",
    ];
    NAMES.contains(&name)
}

fn sound(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"OggS") {
        Some("audio/ogg")
    } else if bytes.starts_with(b"fLaC") {
        Some("audio/flac")
    } else if bytes.starts_with(b"RIFF") {
        (bytes.get(8..12)? == b"WAVE").then_some("audio/wav")
    } else {
        mpeg(*bytes.first_chunk()?)
    }
}

/// From the start of a tag, or of the first frame.
fn mpeg(start: [u8; 4]) -> Option<&'static str> {
    match start {
        // The version of a tag is never 0xff.
        [b'I', b'D', b'3', version] if version != 0xff => Some("audio/mpeg"),
        // ADTS, which has no layer.
        [0xff, kind, ..] if kind & 0xf6 == 0xf0 => Some("audio/aac"),
        // Layer III only. The mark at the start of text in UTF-16 would be layer I.
        [0xff, kind, rates, _] if kind & 0xe6 == 0xe2 => {
            let is_real = kind & 0x18 != 0x08 && rates & 0xf0 != 0xf0 && rates & 0x0c != 0x0c;
            is_real.then_some("audio/mpeg")
        }
        _ => None,
    }
}
