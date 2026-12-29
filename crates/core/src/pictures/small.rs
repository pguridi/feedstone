//! Makes small copies of icons and pictures. The files come from strangers, so all that they say is
//! checked before anything is unpacked, and nothing but pixels gets into a copy.

use std::io::Cursor;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::imageops::{self, FilterType::Triangle};
use image::metadata::Orientation;
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageFormat, ImageReader, Limits, Pixel, Rgb,
    Rgba, RgbaImage, SubImage,
};
use sha2::{Digest, Sha256};

use super::FileKey;
use crate::images::format::{ICO, array, inspect, largest_in_ico, le};

/// Twice the size at which a list shows them, for screens with small pixels.
const THUMBNAIL: (u32, u32) = (216, 144);
const ICON: u32 = 64;
const MIN_THUMBNAIL_SIDE: u32 = 96;
const MIN_ICON_SIDE: u32 = 16;
const JPEG_QUALITY: u8 = 80;
/// Whatever has this or more of each color cannot be seen on the white tile that the UI gives an icon.
const NEARLY_WHITE: u8 = 225;
/// Below this it is hard to see there. That is no reason to refuse it.
const PALE: u8 = 240;
/// One pixel in so many may be a thin line.
const THIN: usize = 500;
/// The ground for a white drawing. It can be told from the dark theme too.
const DARK: Rgba<u8> = Rgba([63, 63, 70, 255]);

const MAX_BYTES: usize = 1_000_000;
const MAX_PIXELS: u64 = 12_000_000;
const MAX_SIDE: u32 = 10_000;
/// For the pixels, and what the decoders count. WebP needs more, which is not counted: the worst file
/// that we could make, an animation with transparency, took 276 MB in all. A PNG took 222 MB.
const MAX_MEMORY: u64 = 128_000_000;

/// For what a PNG holds beside its pixels. A longer profile is dropped, which changes nothing for us.
const MAX_BESIDE: u64 = 8_000_000;
/// Of a WebP, or of the first frame of an animation. The tables can take 170 times the bytes that they
/// have in the file.
const MAX_LOSSLESS: usize = 500_000;
/// Of a JPEG. Each one walks the whole picture. Usual are 1, or about 10 when it is progressive.
const MAX_SCANS: usize = 20;

/// Whether a picture of this width and height is wanted.
type Fits = fn((u32, u32)) -> bool;
const FITS_ICON: Fits = |(width, height)| width.min(height) >= MIN_ICON_SIDE;

/// A small copy: a JPEG or a PNG that we wrote.
pub(crate) struct Small {
    pub file: FileKey,
    pub bytes: Vec<u8>,
}

/// A copy of an article's picture, cut to the shape of a list. `None` when it is not accepted, for
/// example because it is a logo or a tracking pixel. It blocks.
pub(crate) fn thumbnail(bytes: &[u8]) -> Option<Small> {
    let fits: Fits = |(width, height)| {
        width.min(height) >= MIN_THUMBNAIL_SIDE && width <= 3 * height && height <= 2 * width
    };
    alone(|| make_thumbnail(decode(bytes, fits)?))
}

/// A copy of a site's icon, always square, that can be seen on white. `None` when it is not accepted, or shows
/// nothing. It blocks.
pub(crate) fn icon(bytes: &[u8]) -> Option<Small> {
    alone(|| make_icon(decode(bytes, FITS_ICON)?, ICON))
}

/// A copy of an icon with at most this many pixels on a side, made in the same way. For what ships with the app.
/// It blocks.
pub fn smaller_icon(bytes: &[u8], side: u32) -> Option<Vec<u8>> {
    alone(|| make_icon(decode(bytes, FITS_ICON)?, side)).map(|small| small.bytes)
}

/// Does this work while no other picture is read, because one may need hundreds of megabytes. A
/// panic in a decoder costs only this picture.
fn alone<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    catch_unwind(AssertUnwindSafe(work)).ok().flatten()
}

fn make_thumbnail(picture: DynamicImage) -> Option<Small> {
    let (width, height) = (picture.width(), picture.height());
    // The largest part with the right shape.
    let (to_width, to_height) = THUMBNAIL;
    let cut_width = width.min(height * to_width / to_height).max(1);
    let cut_height = height.min(width * to_height / to_width).max(1);
    // What matters is seldom at the bottom of a tall picture.
    let (x, y) = ((width - cut_width) / 2, (height - cut_height) / 3);
    let on_white = Painted {
        picture: picture.view(x, y, cut_width, cut_height),
        paint: |Rgba([colors @ .., alpha])| Rgb(colors.map(|color| over(color, alpha, 255))),
    };
    // One that is small enough keeps its size, and is only copied.
    let (width, height) = if cut_width > to_width {
        THUMBNAIL
    } else {
        (cut_width, cut_height)
    };
    let small_copy = imageops::resize(&on_white, width, height, Triangle);
    let mut bytes = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY);
    small_copy.write_with_encoder(encoder).ok()?;
    Some(small(bytes))
}

fn make_icon(picture: DynamicImage, most: u32) -> Option<Small> {
    let (width, height) = (picture.width(), picture.height());
    let longer = width.max(height);
    let side = longer.min(most);
    let picture = if longer > most {
        // What is transparent also has a color, which must not get into the edges.
        let on_black = Painted {
            picture: picture.view(0, 0, width, height),
            paint: |Rgba([colors @ .., alpha])| {
                let [red, green, blue] = colors.map(|color| over(color, alpha, 0));
                Rgba([red, green, blue, alpha])
            },
        };
        let shorten = |length: u32| (length * most / longer).max(1);
        let mut picture = imageops::resize(&on_black, shorten(width), shorten(height), Triangle);
        for Rgba([colors @ .., alpha]) in picture.pixels_mut() {
            let full = |color: u8| (u32::from(color) * 255 / u32::from(*alpha).max(1)).min(255);
            *colors = colors.map(|color| full(color) as u8);
        }
        picture
    } else {
        picture.into_rgba8()
    };
    let (x, y) = ((side - picture.width()) / 2, (side - picture.height()) / 2);
    let square = if needs_ground(&picture)? {
        let mut square = RgbaImage::from_pixel(side, side, DARK);
        imageops::overlay(&mut square, &picture, x.into(), y.into());
        square
    } else {
        let mut square = RgbaImage::new(side, side);
        imageops::replace(&mut square, &picture, x.into(), y.into());
        square
    };
    let mut bytes = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut bytes, CompressionType::Best, FilterType::Adaptive);
    square.write_with_encoder(encoder).ok()?;
    Some(small(bytes))
}

/// Whether an icon needs the dark ground to be seen. `None` when it shows nothing on any ground. In doubt it is
/// kept as it is.
fn needs_ground(icon: &RgbaImage) -> Option<bool> {
    // One in so many pixels.
    let has = |one_in: usize, is: fn(&Rgba<u8>) -> bool| {
        let count = icon.pixels().filter(|pixel| is(pixel)).count();
        count * one_in >= icon.pixels().len()
    };
    fn is_seen(pixel: &Rgba<u8>) -> bool {
        darkest(pixel, 255) < NEARLY_WHITE
    }
    // Fewer than one in 100 may be a thin line, or only the edge of something. What stands on a white tile of its
    // own is no edge.
    let has_own_ground = has(THIN, |pixel| pixel[3] == 255 && is_seen(pixel))
        && has(2, |pixel| pixel[3] == 255 && !is_seen(pixel));
    if has(100, is_seen) || has_own_ground {
        return Some(false);
    }
    // Something light that is not the whole picture.
    let is_light =
        |one_in| has(one_in, is_light_on_dark) && has(100, |pixel| !is_light_on_dark(pixel));
    if is_light(100) {
        return Some(true);
    }
    let is_pale = has(100, |pixel| darkest(pixel, 255) < PALE);
    if has(THIN, is_seen) || is_pale {
        return Some(false);
    }
    // A thin white line.
    is_light(THIN).then_some(true)
}

/// Whether a stored icon has not one pixel that can be seen, on either ground. It says so of nothing that `icon`
/// makes, and not of a file that cannot be read.
pub(crate) fn is_blank(stored: &[u8]) -> bool {
    let is_blank = alone(|| {
        let icon = decode(stored, |_| true)?.into_rgba8();
        let is_seen = icon.pixels().any(|pixel| darkest(pixel, 255) < PALE);
        let is_light = icon.pixels().any(is_light_on_dark);
        Some(!is_seen && !(is_light && icon.pixels().any(|pixel| !is_light_on_dark(pixel))))
    });
    is_blank.unwrap_or(false)
}

fn is_light_on_dark(pixel: &Rgba<u8>) -> bool {
    darkest(pixel, DARK[0]) >= DARK[0] + 40
}

/// The darkest of the three colors of a pixel on this grey.
fn darkest(Rgba([colors @ .., alpha]): &Rgba<u8>, ground: u8) -> u8 {
    let [red, green, blue] = colors.map(|color| over(color, *alpha, ground));
    red.min(green).min(blue)
}

fn small(bytes: Vec<u8>) -> Small {
    let file = Sha256::digest(&bytes).into();
    Small { file, bytes }
}

/// A part of a picture whose pixels are changed when they are read, so that nothing is copied before
/// it is small.
struct Painted<'a, F> {
    picture: SubImage<&'a DynamicImage>,
    paint: F,
}

impl<P: Pixel, F: Fn(Rgba<u8>) -> P> GenericImageView for Painted<'_, F> {
    type Pixel = P;

    fn dimensions(&self) -> (u32, u32) {
        self.picture.dimensions()
    }

    fn get_pixel(&self, x: u32, y: u32) -> P {
        (self.paint)(self.picture.get_pixel(x, y))
    }
}

/// A color with this opacity on a ground of black or white.
fn over(color: u8, alpha: u8, ground: u8) -> u8 {
    let (color, alpha, ground) = (u32::from(color), u32::from(alpha), u32::from(ground));
    // A mean of two numbers below 256.
    ((color * alpha + ground * (255 - alpha) + 127) / 255) as u8
}

/// The first image of a file, upright. `fits` gets its size as it is seen, before it is unpacked.
fn decode(bytes: &[u8], fits: Fits) -> Option<DynamicImage> {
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
        Some(("image/png", size)) if (size.0.min(256), size.1.min(256)) == listed => {
            decode_as(ImageFormat::Png, inside, size, fits)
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
    fits: Fits,
) -> Option<DynamicImage> {
    if !is_small_enough(size) {
        return None;
    }
    let bytes = match format {
        ImageFormat::Jpeg => whole_jpeg(bytes)?,
        ImageFormat::WebP => sound_webp(bytes, size)?,
        // The decoders find out.
        _ => bytes,
    };
    let mut decoder = open(format, bytes)?;
    // Otherwise the file has two sizes, and we looked at the wrong one.
    if decoder.dimensions() != size {
        return None;
    }
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    // From 5 on, the camera was on its side.
    let (width, height) = size;
    let seen = if turn.to_exif() >= 5 {
        (height, width)
    } else {
        size
    };
    if !fits(seen) {
        return None;
    }
    let mut limits = limits(MAX_MEMORY);
    limits.reserve(decoder.total_bytes()).ok()?;
    decoder.set_limits(limits).ok()?;
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turn);
    Some(picture)
}

/// Reads what stands before the pixels.
fn open(format: ImageFormat, bytes: &[u8]) -> Option<impl ImageDecoder> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits(MAX_BESIDE));
    reader.into_decoder().ok()
}

fn limits(memory: u64) -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(memory);
    limits
}

fn is_small_enough((width, height): (u32, u32)) -> bool {
    let pixels = u64::from(width) * u64::from(height);
    width.max(height) <= MAX_SIDE && (1..=MAX_PIXELS).contains(&pixels)
}

/// A JPEG up to its end, if it has one and not too many scans. The decoder would fill what is missing
/// with grey. Behind the end may be anything, such as the video of a phone, and nobody reads it.
fn whole_jpeg(bytes: &[u8]) -> Option<&[u8]> {
    let mut at = 2;
    let mut first_scan = None;
    loop {
        match array(bytes, at)? {
            [0xff, 0xd9] => break,
            [0xff, 0xda] => first_scan = first_scan.or(Some(at)),
            // Padding.
            [0xff, 0xff] => {
                at += 1;
                continue;
            }
            // Pixels, and marks that belong to them.
            [0..=0xfe, _] | [0xff, 0 | 0xd0..=0xd7] if first_scan.is_some() => {
                at += 1;
                continue;
            }
            // Before the pixels, the decoder reads some gaps in another way than we do.
            [0..=0xfe, _] | [0xff, 0] => return None,
            _ => {}
        }
        at += 2 + usize::from(u16::from_be_bytes(array(bytes, at + 2)?));
    }
    let whole = &bytes[..at + 2];
    // Counted in all bytes, so that no scan can hide in a part that we skipped.
    let scans = whole[first_scan?..].windows(2);
    let scans = scans.filter(|two| *two == [0xff, 0xda]).count();
    (scans <= MAX_SCANS).then_some(whole)
}

/// A WebP, if all its parts are there, and what is read of it is neither larger than the picture nor
/// has too much lossless data. The decoder makes room for all of these before it finds out.
fn sound_webp(bytes: &[u8], (width, height): (u32, u32)) -> Option<&[u8]> {
    let mut parts = webp_parts(bytes.get(12..)?)?;
    let mut is_first = true;
    for (kind, data) in parts.clone() {
        if kind == b"ANMF" {
            let frame = webp_parts(data.get(16..)?)?;
            // After transparency, the decoder takes any part for the pixels.
            let begins_with_pixels = matches!(
                frame[..],
                [(b"VP8 " | b"VP8L", _), ..] | [(b"ALPH", _), (b"VP8 ", _), ..]
            );
            if !begins_with_pixels {
                return None;
            }
            // The decoder unpacks no other.
            if is_first {
                parts.extend(frame);
                is_first = false;
            }
        }
    }
    let mut lossless = 0;
    for (kind, data) in parts {
        match kind {
            b"VP8L" | b"ALPH" => lossless += data.len(),
            b"VP8 " => {
                let side = |at| Some(le(array(data, at)?) & 0x3fff);
                if side(6)? > width || side(8)? > height {
                    return None;
                }
            }
            _ => {}
        }
    }
    (lossless <= MAX_LOSSLESS).then_some(bytes)
}

/// The parts of a WebP, or of a frame in it, each with its name. `None` if one is longer than what is
/// there.
fn webp_parts(mut rest: &[u8]) -> Option<Vec<(&[u8; 4], &[u8])>> {
    let mut parts = vec![];
    while let Some((kind, after)) = rest.split_first_chunk() {
        let Some((length, after)) = after.split_first_chunk() else {
            break;
        };
        let length = u32::from_le_bytes(*length) as usize;
        let (data, after) = after.split_at_checked(length)?;
        parts.push((kind, data));
        // The last part may lack the byte that makes its length even.
        rest = after.get(length % 2..).unwrap_or_default();
    }
    Some(parts)
}

#[cfg(test)]
mod tests;
