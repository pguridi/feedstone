//! Makes small copies of icons and pictures. The files come from strangers, so all that they say is
//! checked before anything is unpacked, and nothing but pixels gets into a copy.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::imageops::{self, FilterType::Triangle};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba, RgbaImage};
use sha2::{Digest, Sha256};

use super::FileKey;
use crate::images::format::{ICO, inspect, largest_in_ico};

/// Twice the size at which a list shows them, for screens with small pixels.
const THUMBNAIL: (u32, u32) = (216, 144);
const ICON: u32 = 64;
const MIN_THUMBNAIL_SIDE: u32 = 96;
const MIN_ICON_SIDE: u32 = 16;
const JPEG_QUALITY: u8 = 80;

const MAX_BYTES: usize = 4_000_000;
const MAX_PIXELS: u64 = 24_000_000;
const MAX_SIDE: u32 = 10_000;
/// For the pixels, and what the decoders count. Some of what JPEG and WebP need is not counted: the
/// worst files that we could make took 430 MB as JPEG and 730 MB as WebP, for half a second.
const MAX_MEMORY: u64 = 128_000_000;

/// A small copy: a JPEG or a PNG that we wrote.
pub(crate) struct Small {
    pub file: FileKey,
    pub bytes: Vec<u8>,
}

/// A copy of an article's picture, cut to the shape of a list. `None` when it is not accepted, for
/// example because it is a logo or a tracking pixel. It blocks.
pub(crate) fn thumbnail(bytes: &[u8]) -> Option<Small> {
    let fits = |(width, height): (u32, u32)| {
        width.min(height) >= MIN_THUMBNAIL_SIDE && width <= 3 * height && height <= 2 * width
    };
    alone(|| make_thumbnail(bytes, fits))
}

/// A copy of a site's icon, always square. `None` when it is not accepted. It blocks.
pub(crate) fn icon(bytes: &[u8]) -> Option<Small> {
    let fits = |(width, height): (u32, u32)| width.min(height) >= MIN_ICON_SIDE;
    alone(|| make_icon(bytes, fits))
}

/// Does this work while no other picture is read, because one may need hundreds of megabytes. A
/// panic in a decoder costs only this picture.
fn alone<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    catch_unwind(AssertUnwindSafe(work)).ok().flatten()
}

fn make_thumbnail(bytes: &[u8], fits: impl Fn((u32, u32)) -> bool) -> Option<Small> {
    let picture = decode(bytes, fits)?;
    let (width, height) = (picture.width(), picture.height());
    // The largest part with the right shape.
    let (to_width, to_height) = THUMBNAIL;
    let cut_width = width.min(height * to_width / to_height).max(1);
    let cut_height = height.min(width * to_height / to_width).max(1);
    // What matters is seldom at the bottom of a tall picture.
    let (x, y) = ((width - cut_width) / 2, (height - cut_height) / 3);
    let cut = picture.crop_imm(x, y, cut_width, cut_height);
    drop(picture);
    let mut cut = cut.into_rgba8();
    for Rgba([colors @ .., alpha]) in cut.pixels_mut() {
        *colors = colors.map(|color| over(color, *alpha, 255));
        *alpha = 255;
    }
    if cut_width > to_width {
        cut = imageops::resize(&cut, to_width, to_height, Triangle);
    }
    let cut = DynamicImage::from(cut).into_rgb8();
    let mut bytes = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY);
    cut.write_with_encoder(encoder).ok()?;
    Some(small(bytes))
}

fn make_icon(bytes: &[u8], fits: impl Fn((u32, u32)) -> bool) -> Option<Small> {
    let mut picture = decode(bytes, fits)?.into_rgba8();
    let (width, height) = picture.dimensions();
    let longer = width.max(height);
    let side = longer.min(ICON);
    if longer > ICON {
        // What is transparent also has a color, which must not get into the edges.
        for Rgba([colors @ .., alpha]) in picture.pixels_mut() {
            *colors = colors.map(|color| over(color, *alpha, 0));
        }
        let shorten = |length: u32| (length * ICON / longer).max(1);
        picture = imageops::resize(&picture, shorten(width), shorten(height), Triangle);
        for Rgba([colors @ .., alpha]) in picture.pixels_mut() {
            let full = |color: u8| (u32::from(color) * 255 / u32::from(*alpha).max(1)).min(255);
            *colors = colors.map(|color| full(color) as u8);
        }
    }
    let mut square = RgbaImage::new(side, side);
    let (x, y) = ((side - picture.width()) / 2, (side - picture.height()) / 2);
    imageops::replace(&mut square, &picture, x.into(), y.into());
    let mut bytes = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut bytes, CompressionType::Best, FilterType::Adaptive);
    square.write_with_encoder(encoder).ok()?;
    Some(small(bytes))
}

fn small(bytes: Vec<u8>) -> Small {
    let file = Sha256::digest(&bytes).into();
    Small { file, bytes }
}

/// A color with this opacity on a ground of black or white.
fn over(color: u8, alpha: u8, ground: u8) -> u8 {
    let (color, alpha, ground) = (u32::from(color), u32::from(alpha), u32::from(ground));
    // A mean of two numbers below 256.
    ((color * alpha + ground * (255 - alpha) + 127) / 255) as u8
}

/// The first image of a file, upright. `fits` gets its size as it is seen, before it is unpacked.
fn decode(bytes: &[u8], fits: impl Fn((u32, u32)) -> bool) -> Option<DynamicImage> {
    if bytes.len() > MAX_BYTES {
        return None;
    }
    let (mime, size) = inspect(bytes)?;
    if mime != ICO {
        return decode_as(format_of(mime)?, bytes, size, fits);
    }
    let (listed, inside) = largest_in_ico(bytes)?;
    match inspect(inside) {
        // Read as a file of its own, because in an icon file `image` takes only some PNGs, and sets
        // no limit to what else they hold.
        Some(("image/png", size)) => {
            let is_as_listed = (size.0.min(256), size.1.min(256)) == listed;
            is_as_listed.then(|| decode_as(ImageFormat::Png, inside, size, fits))?
        }
        Some(_) => None,
        // An old kind of BMP, which only the decoder of icon files knows.
        None => decode_as(
            ImageFormat::Ico,
            &alone_in_ico(listed, inside),
            listed,
            fits,
        ),
    }
}

/// AVIF has no decoder in safe Rust.
fn format_of(mime: &str) -> Option<ImageFormat> {
    match mime {
        "image/png" => Some(ImageFormat::Png),
        "image/jpeg" => Some(ImageFormat::Jpeg),
        "image/gif" => Some(ImageFormat::Gif),
        "image/webp" => Some(ImageFormat::WebP),
        _ => None,
    }
}

/// An icon file with only this picture, so that the decoder takes the one that we looked at.
fn alone_in_ico((width, height): (u32, u32), picture: &[u8]) -> Vec<u8> {
    // 256 becomes 0, as the format wants it.
    let size = [width as u8, height as u8];
    let length = (picture.len() as u32).to_le_bytes();
    let start = [0, 0, 1, 0, 1, 0];
    [
        &start[..],
        &size,
        &[0, 0, 1, 0, 32, 0],
        &length,
        &[22, 0, 0, 0],
        picture,
    ]
    .concat()
}

fn decode_as(
    format: ImageFormat,
    bytes: &[u8],
    size: (u32, u32),
    fits: impl Fn((u32, u32)) -> bool,
) -> Option<DynamicImage> {
    let is_whole = match format {
        ImageFormat::Jpeg => is_whole_jpeg(bytes),
        ImageFormat::WebP => is_sound_webp(bytes, size),
        // The decoders find out.
        _ => true,
    };
    if !is_small_enough(size) || !is_whole {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_MEMORY);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder().ok()?;
    // Otherwise the file has two sizes, and we looked at the wrong one.
    if decoder.dimensions() != size {
        return None;
    }
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let (width, height) = size;
    let is_on_its_side = matches!(
        turn,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    if !fits(if is_on_its_side {
        (height, width)
    } else {
        size
    }) {
        return None;
    }
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turn);
    Some(picture)
}

fn is_small_enough((width, height): (u32, u32)) -> bool {
    let pixels = u64::from(width) * u64::from(height);
    width.max(height) <= MAX_SIDE && (1..=MAX_PIXELS).contains(&pixels)
}

/// Whether its end comes after its last pixels. The decoder would fill what is missing with grey. Both
/// marks cannot stand within pixels.
fn is_whole_jpeg(bytes: &[u8]) -> bool {
    let last = |mark: [u8; 2]| bytes.windows(2).rposition(|two| two == mark);
    last([0xff, 0xd9]) > last([0xff, 0xda])
}

/// Whether all parts of a WebP are there, and no frame is larger than the picture. The decoder makes
/// room for a part or a frame before it finds that out. The frames are searched for in all bytes, as
/// for AVIF in `inspect`.
fn is_sound_webp(bytes: &[u8], (width, height): (u32, u32)) -> bool {
    let mut at = 12;
    while let Some(length) = bytes.get(at + 4..).and_then(|rest| rest.first_chunk()) {
        let length = u32::from_le_bytes(*length) as usize;
        at = at.saturating_add(8 + length).saturating_add(length % 2);
    }
    // The last part may lack the byte that makes its length even.
    let is_whole = at <= bytes.len() + 1;
    let side = |low: u8, high: u8| u32::from(u16::from_le_bytes([low, high]) & 0x3fff);
    is_whole
        && bytes.windows(18).all(|part| match part {
            [
                b'V',
                b'P',
                b'8',
                b' ',
                _,
                _,
                _,
                _,
                _,
                _,
                _,
                0x9d,
                1,
                0x2a,
                a,
                b,
                c,
                d,
            ] => side(*a, *b) <= width && side(*c, *d) <= height,
            _ => true,
        })
}

#[cfg(test)]
mod tests;
