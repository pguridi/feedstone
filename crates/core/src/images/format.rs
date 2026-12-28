//! Recognises an image by its bytes, which are hostile: everything read here may be a lie.

/// The type of a file with several sizes of an icon. The reader does not show it.
pub(crate) const ICO: &str = "image/x-icon";
/// Icon files with more sizes are refused. Real ones have about ten at most.
const MAX_ICO_SIZES: usize = 64;

/// The type of an image and the width and height it declares, or `None` for anything else.
pub(crate) fn inspect(bytes: &[u8]) -> Option<(&'static str, (u32, u32))> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && array(bytes, 12)? == *b"IHDR" {
        let (width, height) = (array(bytes, 16)?, array(bytes, 20)?);
        let size = (u32::from_be_bytes(width), u32::from_be_bytes(height));
        Some(("image/png", size))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(("image/gif", (le(array(bytes, 6)?), le(array(bytes, 8)?))))
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some(("image/jpeg", jpeg_size(bytes)?))
    } else if bytes.starts_with(b"RIFF") && array(bytes, 8)? == *b"WEBP" {
        Some(("image/webp", webp_size(bytes)?))
    } else if array(bytes, 4)? == *b"ftyp" && is_avif(bytes) {
        Some(("image/avif", avif_size(bytes)?))
    } else if bytes.starts_with(&[0, 0, 1, 0]) {
        Some((ICO, largest_in_ico(bytes)?.0))
    } else {
        None
    }
}

pub(crate) fn array<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..)?.first_chunk().copied()
}

pub(crate) fn le(bytes: [u8; 2]) -> u32 {
    u16::from_le_bytes(bytes).into()
}

/// Reads the segments up to the one with the size.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        let [0xff, marker] = array(bytes, at)? else {
            return None;
        };
        match marker {
            // Padding.
            0xff => at += 1,
            // Every kind of frame. The three left out share the range but hold tables.
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                let (height, width) = (array(bytes, at + 5)?, array(bytes, at + 7)?);
                let read = |value| u32::from(u16::from_be_bytes(value));
                return Some((read(width), read(height)));
            }
            // Pixels, the end, or a second start, before any size.
            0xd8..=0xda => return None,
            _ => {
                let length = usize::from(u16::from_be_bytes(array(bytes, at + 2)?));
                if length < 2 {
                    return None;
                }
                at += 2 + length;
            }
        }
    }
}

fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    match &array(bytes, 12)? {
        // The two highest bits of each ask for scaling.
        b"VP8 " => {
            let (width, height) = (array(bytes, 26)?, array(bytes, 28)?);
            Some((le(width) & 0x3fff, le(height) & 0x3fff))
        }
        b"VP8L" => {
            let size = u32::from_le_bytes(array(bytes, 21)?);
            Some(((size & 0x3fff) + 1, (size >> 14 & 0x3fff) + 1))
        }
        b"VP8X" => {
            let [a, b, c, d, e, f] = array(bytes, 24)?;
            let read = |bytes| u32::from_le_bytes(bytes) + 1;
            Some((read([a, b, c, 0]), read([d, e, f, 0])))
        }
        _ => None,
    }
}

/// The largest size in the list of an icon file, and the bytes of that picture, which may say
/// something else. Of two with the same size it is the one with more colors.
pub(crate) fn largest_in_ico(bytes: &[u8]) -> Option<((u32, u32), &[u8])> {
    let count = usize::from(u16::from_le_bytes(array(bytes, 4)?));
    if count > MAX_ICO_SIZES {
        return None;
    }
    let picture = |n: usize| {
        let entry: [u8; 16] = array(bytes, 6 + 16 * n)?;
        // One byte cannot hold 256.
        let side = |side: u8| if side == 0 { 256 } else { u32::from(side) };
        let place = |at| Some(u32::from_le_bytes(array(&entry, at)?) as usize);
        let data = bytes.get(place(12)?..)?.get(..place(8)?)?;
        Some((side(entry[0]), side(entry[1]), le(array(&entry, 6)?), data))
    };
    let pictures: Option<Vec<_>> = (0..count).map(picture).collect();
    let largest = pictures?.into_iter();
    let largest = largest.max_by_key(|(width, height, colors, _)| (width * height, *colors));
    largest.map(|(width, height, _, data)| ((width, height), data))
}

/// Whether the file says it is AVIF, in its main brand or in the list after it.
fn is_avif(bytes: &[u8]) -> bool {
    let size = array(bytes, 0).map_or(0, u32::from_be_bytes) as usize;
    let brands = bytes.get(8..size).unwrap_or_default();
    let (brands, _) = brands.as_chunks::<4>();
    // The second one is a version.
    let mut brands = brands.iter().enumerate().filter(|(n, _)| *n != 1);
    brands.any(|(_, brand)| brand == b"avif")
}

/// The largest size in an AVIF file. It may hold several, for example of a thumbnail. They are
/// searched for in all bytes and not by following the boxes, because a crafted file could hide one
/// from a reader that understands the boxes differently than the browser.
fn avif_size(bytes: &[u8]) -> Option<(u32, u32)> {
    bytes
        .windows(16)
        .filter(|window| window.starts_with(b"ispe"))
        .filter_map(|size| {
            let (width, height) = (array(size, 8)?, array(size, 12)?);
            Some((u32::from_be_bytes(width), u32::from_be_bytes(height)))
        })
        .max_by_key(|(width, height)| u64::from(*width) * u64::from(*height))
}
