//! Every picture here is made by the tests, or was drawn by us for them.

use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use cpu_time::ThreadTime;
use image::codecs::gif::GifEncoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, Frame, ImageEncoder, RgbImage};
use sha2::{Digest, Sha256};

use super::*;

/// A lossy WebP and a progressive JPEG of 32 by 24, which `image` cannot write: the left half is red
/// and the right one blue.
const LOSSY: &[u8] = include_bytes!("lossy.webp");
const PROGRESSIVE: &[u8] = include_bytes!("progressive.jpg");

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0; 4];
/// Stands for the place where a photo was taken.
const PLACE: &[u8] = b"52.5163N 13.3777E";

fn draw(width: u32, height: u32, color: impl Fn(u32, u32) -> [u8; 4]) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| Rgba(color(x, y)))
}

fn red(width: u32, height: u32) -> RgbaImage {
    draw(width, height, |_, _| RED)
}

/// Red on the left and blue on the right.
fn halves(width: u32, height: u32) -> RgbaImage {
    draw(width, height, |x, _| if x < width / 2 { RED } else { BLUE })
}

fn png(picture: &RgbaImage) -> Vec<u8> {
    let mut bytes = vec![];
    let to = Cursor::new(&mut bytes);
    picture.write_with_encoder(PngEncoder::new(to)).unwrap();
    bytes
}

fn with_metadata(mut encoder: impl ImageEncoder, picture: &RgbaImage, turn: u8) {
    encoder.set_icc_profile(PLACE.to_vec()).unwrap();
    encoder.set_exif_metadata(exif(turn)).unwrap();
    let (width, height) = picture.dimensions();
    // JPEG has no transparency.
    let rgb: Vec<u8> = picture.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let color = ExtendedColorType::Rgb8;
    encoder.write_image(&rgb, width, height, color).unwrap();
}

/// What a camera writes: how it was held, and where.
fn exif(turn: u8) -> Vec<u8> {
    [
        b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0",
        &[turn, 0, 0, 0, 0, 0, 0, 0][..],
        PLACE,
    ]
    .concat()
}

/// The same picture as a photo of each type that can hold a profile and a place.
fn photos(picture: &RgbaImage, turn: u8) -> [Vec<u8>; 3] {
    let (mut png, mut jpeg, mut webp) = (vec![], vec![], vec![]);
    with_metadata(PngEncoder::new(&mut png), picture, turn);
    with_metadata(JpegEncoder::new(&mut jpeg), picture, turn);
    with_metadata(WebPEncoder::new_lossless(&mut webp), picture, turn);
    [png, jpeg, webp]
}

fn jpeg(picture: &RgbaImage) -> Vec<u8> {
    let [_, jpeg, _] = photos(picture, 1);
    jpeg
}

fn webp(picture: &RgbaImage) -> Vec<u8> {
    let mut bytes = vec![];
    let encoder = WebPEncoder::new_lossless(&mut bytes);
    picture.write_with_encoder(encoder).unwrap();
    bytes
}

fn gif(frames: &[&RgbaImage]) -> Vec<u8> {
    let mut bytes = vec![];
    let frames = frames.iter().map(|frame| Frame::new((*frame).clone()));
    GifEncoder::new(&mut bytes).encode_frames(frames).unwrap();
    bytes
}

/// An icon file with these pictures, each with the size that the list gives. 0 means 256.
fn ico(pictures: &[(u8, &[u8])]) -> Vec<u8> {
    let mut list = [&[0, 0, 1, 0][..], &(pictures.len() as u16).to_le_bytes()].concat();
    let mut at = 6 + 16 * pictures.len();
    for (side, bytes) in pictures {
        list.extend([*side, *side, 0, 0, 1, 0, 32, 0]);
        list.extend((bytes.len() as u32).to_le_bytes());
        list.extend((at as u32).to_le_bytes());
        at += bytes.len();
    }
    let pictures = pictures.iter().flat_map(|(_, bytes)| bytes.iter().copied());
    list.into_iter().chain(pictures).collect()
}

/// A picture as icon files hold it, in one color. `side` is what it says.
fn bmp(side: i32, drawn: u32, color: [u8; 4]) -> Vec<u8> {
    let [red, green, blue, alpha] = color;
    let pixels = [blue, green, red, alpha].repeat((drawn * drawn) as usize);
    // Twice as high, because a mask follows the pixels.
    let size = [side.to_le_bytes(), (2 * side).to_le_bytes()].concat();
    let mask = vec![0; (drawn.div_ceil(32) * 4 * drawn) as usize];
    [
        &40_u32.to_le_bytes()[..],
        &size,
        b"\x01\0\x20\0",
        &[0; 24],
        &pixels,
        &mask,
    ]
    .concat()
}

/// The chunks of a PNG: where each starts, and how long its data is.
fn chunks(png: &[u8]) -> Vec<(usize, usize)> {
    let mut found = vec![];
    let mut at = 8;
    while let Some(length) = png.get(at..).and_then(|rest| rest.first_chunk()) {
        let length = u32::from_be_bytes(*length) as usize;
        if at + 12 + length > png.len() {
            break;
        }
        found.push((at, length));
        at += 12 + length;
    }
    found
}

/// Makes the checksums right again, or damage would be found before it does anything.
fn correct_checksums(png: &mut [u8]) {
    for (at, length) in chunks(png) {
        let end = at + 8 + length;
        let sum = png[at + 4..end].iter().fold(u32::MAX, |sum, byte| {
            (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
                (sum >> 1) ^ (0xedb8_8320 * (sum & 1))
            })
        });
        png[end..end + 4].copy_from_slice(&(!sum).to_be_bytes());
    }
}

/// The same files, which now say that they are this large.
fn claiming(width: u32, height: u32) -> Vec<(&'static str, Vec<u8>)> {
    let small = red(100, 100);
    let mut png = png(&small);
    png[16..20].copy_from_slice(&width.to_be_bytes());
    png[20..24].copy_from_slice(&height.to_be_bytes());
    correct_checksums(&mut png);
    let short = |side: u32| side as u16;
    let mut gif = gif(&[&small]);
    gif[6..8].copy_from_slice(&short(width).to_le_bytes());
    gif[8..10].copy_from_slice(&short(height).to_le_bytes());
    let mut jpeg = jpeg(&small);
    let frame = jpeg.windows(2).position(|two| two == [0xff, 0xc0]).unwrap();
    jpeg[frame + 5..frame + 7].copy_from_slice(&short(height).to_be_bytes());
    jpeg[frame + 7..frame + 9].copy_from_slice(&short(width).to_be_bytes());
    let mut webp = webp(&small);
    let size = (width - 1) | (height - 1) << 14 | 1 << 28;
    webp[21..25].copy_from_slice(&size.to_le_bytes());
    let mut lossy = LOSSY.to_vec();
    lossy[26..28].copy_from_slice(&short(width).to_le_bytes());
    lossy[28..30].copy_from_slice(&short(height).to_le_bytes());
    vec![
        ("png", png),
        ("gif", gif),
        ("jpeg", jpeg),
        ("webp", webp),
        ("lossy webp", lossy),
    ]
}

fn opened(small: Option<Small>, format: ImageFormat) -> RgbaImage {
    let small = small.expect("it is accepted");
    assert_eq!(small.file[..], Sha256::digest(&small.bytes)[..]);
    let picture = image::load_from_memory_with_format(&small.bytes, format).unwrap();
    picture.into_rgba8()
}

fn thumbnail_of(bytes: &[u8]) -> RgbaImage {
    opened(thumbnail(bytes), ImageFormat::Jpeg)
}

fn icon_of(bytes: &[u8]) -> RgbaImage {
    opened(icon(bytes), ImageFormat::Png)
}

/// JPEG changes colors a little.
#[track_caller]
fn assert_color(picture: &RgbaImage, (x, y): (u32, u32), color: [u8; 4]) {
    let found = picture.get_pixel(x, y).0;
    let is_close = found.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 12);
    assert!(is_close, "{found:?} at {x}, {y} and not {color:?}");
}

/// That neither function takes it, and that saying so costs nearly nothing. The time is that of the
/// processor, so a busy computer does not matter.
#[track_caller]
fn assert_refused(name: &str, bytes: &[u8]) {
    for (kind, small) in [("thumbnail", thumbnail as fn(&[u8]) -> _), ("icon", icon)] {
        let start = ThreadTime::now();
        let made = small(bytes);
        let took = start.elapsed();
        assert!(made.is_none(), "{name} gives a {kind}");
        assert!(took < Duration::from_millis(100), "{name} took {took:?}");
    }
}

#[test]
fn each_type_gives_a_thumbnail_and_an_icon() {
    let picture = halves(432, 288);
    let inside = png(&halves(256, 256));
    for (name, bytes) in [
        ("png", png(&picture)),
        ("jpeg", jpeg(&picture)),
        ("gif", gif(&[&picture])),
        ("webp", webp(&picture)),
        ("ico", ico(&[(0, &inside)])),
    ] {
        let small = thumbnail_of(&bytes);
        assert_eq!(small.dimensions(), (216, 144), "{name}");
        assert_color(&small, (20, 70), RED);
        assert_color(&small, (195, 70), BLUE);
        let small = icon_of(&bytes);
        assert_eq!(small.dimensions(), (64, 64), "{name}");
        assert_color(&small, (4, 32), RED);
        assert_color(&small, (59, 32), BLUE);
    }
    for (name, bytes) in [("lossy", LOSSY), ("progressive", PROGRESSIVE)] {
        let small = icon_of(bytes);
        assert_eq!(small.dimensions(), (32, 32), "{name}");
        let (left, right) = (small.get_pixel(4, 16), small.get_pixel(28, 16));
        assert!(left[0] > 150 && left[2] < 80, "{name}: {left:?}");
        assert!(right[0] < 80 && right[2] > 150, "{name}: {right:?}");
    }
}

#[test]
fn the_first_image_of_an_animation_counts() {
    let bytes = gif(&[&red(120, 100), &draw(120, 100, |_, _| BLUE)]);
    assert_color(&thumbnail_of(&bytes), (50, 50), RED);
    assert_color(&icon_of(&bytes), (32, 32), RED);
}

#[test]
fn transparency_becomes_white_in_a_thumbnail_and_stays_in_an_icon() {
    let half = [255, 0, 0, 128];
    let bytes = png(&draw(300, 200, |x, _| if x < 150 { CLEAR } else { half }));
    let small = thumbnail_of(&bytes);
    assert_color(&small, (40, 70), [255; 4]);
    assert_color(&small, (180, 70), [255, 127, 127, 255]);

    // The color of what is transparent must not get into the edge.
    for hidden in [CLEAR, [255, 255, 255, 0]] {
        let bytes = png(&draw(130, 130, |x, _| if x < 64 { hidden } else { RED }));
        let small = icon_of(&bytes);
        assert_eq!(small.get_pixel(5, 30).0[3], 0);
        assert_eq!(small.get_pixel(60, 30).0, RED);
        for pixel in small.pixels().filter(|pixel| pixel[3] > 0) {
            assert!(pixel[0] > 250 && pixel[1] < 5, "{pixel:?}");
        }
    }
}

#[test]
fn a_wide_picture_is_cut_in_its_middle_and_a_tall_one_a_third_from_the_top() {
    // 600 by 200 leaves the 300 in the middle.
    let wide = draw(
        600,
        200,
        |x, _| {
            if (150..450).contains(&x) { RED } else { BLUE }
        },
    );
    let small = thumbnail_of(&png(&wide));
    assert_eq!(small.dimensions(), (216, 144));
    for x in [3, 212] {
        assert_color(&small, (x, 70), RED);
    }
    // 300 by 500 leaves 200, with 100 above and 200 below.
    let tall = draw(
        300,
        500,
        |_, y| {
            if (100..300).contains(&y) { RED } else { BLUE }
        },
    );
    let small = thumbnail_of(&png(&tall));
    assert_eq!(small.dimensions(), (216, 144));
    for y in [3, 140] {
        assert_color(&small, (100, y), RED);
    }
}

#[test]
fn a_small_picture_is_not_made_larger() {
    assert_eq!(thumbnail_of(&png(&red(150, 100))).dimensions(), (150, 100));
    assert_eq!(thumbnail_of(&png(&red(96, 96))).dimensions(), (96, 64));
    assert_eq!(icon_of(&png(&red(16, 16))).dimensions(), (16, 16));
}

#[test]
fn an_icon_that_is_not_square_stands_in_the_middle_of_a_transparent_square() {
    let small = icon_of(&png(&red(200, 100)));
    assert_eq!(small.dimensions(), (64, 64));
    for (y, color) in [(14, CLEAR), (17, RED), (46, RED), (49, CLEAR)] {
        assert_eq!(small.get_pixel(32, y).0, color, "{y}");
    }
    let small = icon_of(&png(&red(20, 40)));
    assert_eq!(small.dimensions(), (40, 40));
    for (x, color) in [(9, CLEAR), (10, RED), (29, RED), (30, CLEAR)] {
        assert_eq!(small.get_pixel(x, 20).0, color, "{x}");
    }
    // However thin it is.
    assert_eq!(icon_of(&png(&red(16, 4_000))).dimensions(), (64, 64));
}

/// The tile of an icon is white in both themes.
#[test]
fn a_white_drawing_without_a_ground_gets_a_dark_one() {
    let on_the_left = |drawing, ground| move |x, _| if x < 32 { drawing } else { ground };
    for white in [[255; 4], [240, 240, 240, 255]] {
        for picture in [
            draw(64, 64, on_the_left(white, CLEAR)),
            // What is clear has a colour too.
            draw(64, 64, on_the_left(white, [0, 0, 0, 20])),
            draw(128, 128, |x, _| if x < 64 { white } else { CLEAR }),
        ] {
            let icon = icon_of(&png(&picture));
            assert_color(&icon, (10, 10), white);
            assert_eq!(icon.get_pixel(50, 10)[3], 255);
            assert!(icon.get_pixel(50, 10)[0] < 80);
        }
    }
    // Also above and below a wide one.
    let wide = draw(64, 20, on_the_left([255; 4], CLEAR));
    assert!(icon_of(&png(&wide)).get_pixel(10, 2)[0] < 80);
}

#[test]
fn a_drawing_that_can_be_seen_on_white_keeps_its_clear_ground() {
    let yellow = [255, 255, 0, 255];
    for color in [RED, yellow, [0, 0, 0, 255], [220, 220, 220, 255]] {
        // White with a little of that colour.
        let picture = draw(64, 64, |x, y| match (x, y) {
            (0..32, 0..4) => color,
            (0..32, _) => [255; 4],
            _ => CLEAR,
        });
        assert_color(&icon_of(&png(&picture)), (50, 50), CLEAR);
    }
}

/// A line of 32 pixels, which is fewer than one in 100.
#[test]
fn a_thin_drawing_keeps_the_ground_it_can_be_seen_on() {
    let black = [0, 0, 0, 255];
    let line = |ground: fn(u32, u32) -> [u8; 4]| {
        draw(64, 64, move |x, y| match (x, y) {
            (16..48, 30) => black,
            _ => ground(x, y),
        })
    };
    let on_clear = icon_of(&png(&line(|_, _| CLEAR)));
    assert_color(&on_clear, (2, 2), CLEAR);
    let on_white = icon_of(&png(&line(|_, _| [255; 4])));
    assert_color(&on_white, (2, 2), [255; 4]);
    // A white tile whose corners are clear.
    let on_tile = icon_of(&png(&line(|x, y| {
        let is_corner = !(8..56).contains(&x) && !(8..56).contains(&y);
        if is_corner { CLEAR } else { [255; 4] }
    })));
    assert_color(&on_tile, (2, 2), CLEAR);
    for icon in [on_clear, on_white, on_tile] {
        assert_color(&icon, (20, 30), black);
    }
}

/// As thin as a black one may be, also when it was made smaller.
#[test]
fn a_thin_white_drawing_gets_a_dark_ground() {
    for (side, thickness) in [(64, 1), (512, 4)] {
        let (middle, quarter) = (side / 2, side / 4);
        let line = draw(side, side, |x, y| {
            let is_long = (quarter..3 * quarter).contains(&x);
            match is_long && (middle..middle + thickness).contains(&y) {
                true => [255; 4],
                false => CLEAR,
            }
        });
        let made = icon_of(&png(&line));
        let ground = made.get_pixel(2, 2).0;
        assert_eq!(ground, DARK.0, "{side}");
        let brightest = made.pixels().map(|pixel| pixel[0]).max();
        assert!(brightest >= Some(DARK[0] + 40), "{side}: {brightest:?}");
    }
}

/// Most of it could not be seen otherwise.
#[test]
fn a_white_drawing_with_a_little_colour_gets_a_dark_ground() {
    let picture = draw(64, 64, |x, y| match (x, y) {
        (10..14, 10..14) => RED,
        (0..24, _) => [255; 4],
        _ => CLEAR,
    });
    assert!(icon_of(&png(&picture)).get_pixel(50, 10)[0] < 80);
}

#[test]
fn a_white_drawing_that_is_half_clear_gets_a_dark_ground() {
    let glass = [255, 255, 255, 115];
    let icon = icon_of(&png(&draw(
        64,
        64,
        |x, _| if x < 32 { glass } else { CLEAR },
    )));
    assert!(icon.get_pixel(50, 10)[0] < 80);
    assert!(icon.get_pixel(10, 10)[0] > 130);
}

/// It is hard to see, and that is no reason to take it away.
#[test]
fn a_pale_drawing_on_white_is_kept() {
    let pale = [232, 232, 232, 255];
    let picture = draw(64, 64, |x, _| if x < 32 { pale } else { [255; 4] });
    assert_color(&icon_of(&png(&picture)), (10, 10), pale);
}

/// Each limit is a share of the picture, and the square copy of a wide one has more pixels.
#[test]
fn what_was_accepted_is_never_blank() {
    let first = |count: u32, color| move |x, y| if y == 0 && x < count { color } else { CLEAR };
    let black = [0, 0, 0, 255];
    let white = [255; 4];
    for (width, height, count, color) in [
        (64, 16, 3, black),
        (16, 64, 3, black),
        (64, 16, 11, [238, 238, 238, 255]),
        (64, 16, 11, white),
        (64, 64, 41, white),
    ] {
        let made = icon(&png(&draw(width, height, first(count, color)))).unwrap();
        assert!(!is_blank(&made.bytes), "{width} by {height}, {color:?}");
    }
    assert!(is_blank(&png(&draw(64, 64, |_, _| white))));
    assert!(is_blank(&png(&draw(64, 64, |_, _| CLEAR))));
    assert!(!is_blank(b"damaged"));
}

/// Then the next one is tried, or there is a letter.
#[test]
fn an_icon_that_shows_nothing_is_refused() {
    for color in [CLEAR, [255; 4], [250, 250, 250, 255], [255, 255, 255, 10]] {
        assert!(
            icon(&png(&draw(64, 64, |_, _| color))).is_none(),
            "{color:?}"
        );
    }
    assert!(icon(&png(&draw(64, 20, |_, _| [255; 4]))).is_none(), "wide");
}

#[test]
fn each_limit_of_a_thumbnail_holds_on_both_sides() {
    let accepted = |width, height| thumbnail(&png(&red(width, height))).is_some();
    for (width, height) in [(96, 96), (288, 96), (96, 192)] {
        assert!(accepted(width, height), "{width} by {height}");
    }
    for (width, height) in [(95, 96), (96, 95), (289, 96), (96, 193)] {
        assert!(!accepted(width, height), "{width} by {height}");
    }
    // After its end a PNG may have anything.
    let mut bytes = png(&red(100, 100));
    bytes.resize(1_000_000, 0);
    assert!(thumbnail(&bytes).is_some());
    bytes.push(0);
    assert!(thumbnail(&bytes).is_none());
}

#[test]
fn each_limit_of_an_icon_holds_on_both_sides() {
    let accepted = |width, height| icon(&png(&red(width, height))).is_some();
    assert!(accepted(16, 16) && accepted(10_000, 16));
    assert!(!accepted(15, 16) && !accepted(16, 15) && !accepted(10_001, 16));
}

#[test]
fn at_most_12_million_pixels_are_unpacked() {
    let fits = |width, height| is_small_enough((width, height));
    assert!(fits(4_000, 3_000) && fits(3_000, 4_000));
    assert!(!fits(4_001, 3_000) && !fits(3_465, 3_464));
    assert!(!fits(u32::MAX, u32::MAX) && !fits(10_001, 1) && !fits(0, 100));
}

#[test]
fn the_largest_picture_of_an_icon_file_is_taken() {
    let (small, large) = (png(&red(32, 32)), png(&halves(256, 256)));
    let tiny = bmp(16, 16, RED);
    for pictures in [
        [(16, &tiny[..]), (32, &small), (0, &large)],
        [(0, &large), (32, &small), (16, &tiny)],
    ] {
        let small = icon_of(&ico(&pictures));
        assert_eq!(small.dimensions(), (64, 64));
        assert_color(&small, (60, 30), BLUE);
    }
    let small = icon_of(&ico(&[(16, &tiny), (48, &bmp(48, 48, BLUE))]));
    assert_eq!(small.dimensions(), (48, 48));
    assert_eq!(small.get_pixel(20, 20).0, BLUE);
}

/// `image` reads in icon files only PNG with four channels, but many have fewer.
#[test]
fn an_icon_file_may_hold_a_png_without_transparency() {
    let [png, ..] = photos(&halves(48, 48), 1);
    assert_eq!(icon_of(&ico(&[(48, &png)])).dimensions(), (48, 48));
}

#[test]
fn a_picture_with_a_turned_camera_stands_upright() {
    // Its right is up, so the blue half belongs to the bottom after a turn to the right.
    for (n, bytes) in photos(&halves(300, 200), 6).iter().enumerate() {
        let small = icon_of(bytes);
        assert_color(&small, (32, 6), RED);
        assert_color(&small, (32, 57), BLUE);
        assert_eq!(small.get_pixel(2, 32).0, CLEAR, "{n}: it is tall now");
        let small = thumbnail_of(bytes);
        assert_color(&small, (100, 5), RED);
    }
    // The shape counts as it is seen: 3 to 1 turned is 1 to 3.
    let [png, ..] = photos(&halves(300, 100), 6);
    assert!(thumbnail(&png).is_none());
    let [png, ..] = photos(&halves(100, 300), 6);
    assert!(thumbnail(&png).is_some());
}

/// The parts of a JPEG up to its pixels.
fn segments(jpeg: &[u8]) -> Vec<u8> {
    let (mut found, mut at) = (vec![], 2);
    while found.last() != Some(&0xda) {
        found.push(jpeg[at + 1]);
        at += 2 + usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
    }
    found
}

#[test]
fn neither_the_place_nor_the_profile_nor_any_text_is_in_a_copy() {
    let has_place = |bytes: &[u8]| bytes.windows(PLACE.len()).any(|part| part == PLACE);
    for bytes in photos(&halves(300, 200), 1) {
        assert!(has_place(&bytes));
        let small = thumbnail(&bytes).unwrap().bytes;
        assert!(!has_place(&small));
        // The usual start, tables, the frame and the pixels: nothing that holds words.
        let segments = segments(&small);
        let known = [0xe0, 0xdb, 0xc0, 0xc4, 0xda];
        assert!(segments.iter().all(|s| known.contains(s)), "{segments:x?}");
        let small = icon(&bytes).unwrap().bytes;
        assert!(!has_place(&small));
        for (at, _) in chunks(&small) {
            let kind = &small[at + 4..at + 8];
            assert!([b"IHDR", b"IDAT", b"IEND"].iter().any(|k| kind == *k));
        }
    }
}

#[test]
fn a_file_that_claims_too_many_pixels_is_refused_at_once() {
    for (name, bytes) in claiming(8_000, 8_000) {
        assert_refused(name, &bytes);
        let inside = ico(&[(16, &bytes), (0, &bytes)]);
        assert_refused(&format!("{name} in an icon"), &inside);
    }
    for (name, bytes) in claiming(16_383, 16) {
        assert_refused(name, &bytes);
    }
}

#[test]
fn an_icon_file_that_lies_is_refused() {
    let small = png(&red(16, 16));
    // 8,000 pixels in one direction only, so that the number of pixels alone would pass.
    let mut long = png(&red(16, 16));
    long[16..20].copy_from_slice(&8_000_u32.to_be_bytes());
    correct_checksums(&mut long);
    assert_refused("16 that is 8,000", &ico(&[(16, &long)]));
    assert_refused("16 that is 100", &ico(&[(16, &png(&red(100, 100)))]));
    assert_refused("a BMP of 60,000", &ico(&[(16, &bmp(60_000, 16, RED))]));
    assert_refused("a BMP of 60,000", &ico(&[(0, &bmp(60_000, 16, RED))]));
    assert_refused("a BMP below zero", &ico(&[(16, &bmp(-16, 16, RED))]));
    assert_refused("no picture", &ico(&[]));

    let many = vec![(16, &[][..]); 65_535];
    let mut many = ico(&many);
    let at = (many.len() as u32).to_le_bytes();
    for entry in many[6..].as_chunks_mut::<16>().0 {
        entry[8..12].copy_from_slice(&(small.len() as u32).to_le_bytes());
        entry[12..].copy_from_slice(&at);
    }
    many.extend(&small);
    assert_refused("65,535 entries", &many);
    let mut one = ico(&[(16, &small)]);
    one[4..6].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_refused("65,535 entries that are not there", &one);

    for (name, place) in [("length", 14..18), ("start", 18..22)] {
        for value in [1 << 20, u32::MAX] {
            let mut outside = ico(&[(16, &small)]);
            outside[place.clone()].copy_from_slice(&u32::to_le_bytes(value));
            assert_refused(name, &outside);
        }
    }
}

/// A part of a WebP.
fn part(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let length = (data.len() as u32).to_le_bytes();
    [kind, &length[..], data, &[0][..data.len() % 2]].concat()
}

/// A WebP of 32 by 24 with these parts.
fn webp_of(flags: u8, parts: &[&[u8]]) -> Vec<u8> {
    let canvas = part(b"VP8X", &[flags, 0, 0, 0, 31, 0, 0, 23, 0, 0]);
    let body = [b"WEBP", &canvas[..], &parts.concat()].concat();
    [b"RIFF", &(body.len() as u32).to_le_bytes()[..], &body].concat()
}

/// An animation of 32 by 24 whose only frame has these parts.
fn animation(flags: u8, parts: &[&[u8]]) -> Vec<u8> {
    animation_of(flags, &[parts])
}

fn animation_of(flags: u8, frames: &[&[&[u8]]]) -> Vec<u8> {
    let place = [0, 0, 0, 0, 0, 0, 31, 0, 0, 23, 0, 0, 0, 0, 0, 0];
    let frame = |parts: &&[&[u8]]| part(b"ANMF", &[&place[..], &parts.concat()].concat());
    let frames: Vec<u8> = frames.iter().flat_map(frame).collect();
    webp_of(flags | 2, &[&part(b"ANIM", &[0; 6]), &frames])
}

/// Transparency that is not packed, for 32 by 24.
fn alpha() -> Vec<u8> {
    part(b"ALPH", &[&[0][..], &[255; 32 * 24]].concat())
}

#[test]
fn a_webp_may_have_frames_and_transparency() {
    let (lossy, lossless) = (&LOSSY[12..], &webp(&red(32, 24))[12..]);
    for (name, bytes) in [
        ("lossy", webp_of(0, &[lossy])),
        ("lossless", webp_of(0, &[lossless])),
        ("transparent", webp_of(16, &[&alpha(), lossy])),
        ("lossy frame", animation(0, &[lossy])),
        ("lossless frame", animation(0, &[lossless])),
        ("transparent frame", animation(16, &[&alpha(), lossy])),
    ] {
        assert!(icon(&bytes).is_some(), "{name}");
    }
}

/// The decoder makes room for a frame, and reads it, before it compares the sizes.
#[test]
fn a_webp_whose_frame_is_larger_than_it_says_is_refused_at_once() {
    let mut huge = LOSSY[20..].to_vec();
    huge[6..10].copy_from_slice(&[0xff, 0x3f, 0xff, 0x3f]);
    huge.resize(100_000, 0x55);
    let huge = part(b"VP8 ", &huge);
    for (name, bytes) in [
        ("a still picture", webp_of(0, &[&huge])),
        ("an animation", animation(0, &[&huge])),
        ("a transparent one", animation(16, &[&alpha(), &huge])),
    ] {
        assert_refused(name, &bytes);
        // The decoder may fail early at such a file, so its time alone would show nothing.
        assert!(sound_webp(&bytes, (32, 24)).is_none(), "{name}");
    }
    assert!(sound_webp(&webp_of(0, &[&LOSSY[12..]]), (31, 24)).is_none());
    assert!(sound_webp(&webp_of(0, &[&LOSSY[12..]]), (32, 23)).is_none());
}

/// The decoder takes what follows the transparency of a frame for pixels, whatever it is called.
#[test]
fn a_webp_cannot_hide_a_frame_behind_another_name() {
    let mut hidden = LOSSY[12..].to_vec();
    hidden[..4].copy_from_slice(b"JUNK");
    assert_refused("a hidden frame", &animation(16, &[&alpha(), &hidden]));
    assert_refused("only transparency", &animation(16, &[&alpha()]));
    assert_refused("no frame", &animation(0, &[&hidden, &LOSSY[12..]]));
}

/// The decoder makes room for a part before it reads it, here for 4 GB.
#[test]
fn a_webp_whose_part_is_longer_than_the_file_is_refused() {
    let camera = [b"EXIF", &u32::MAX.to_le_bytes()[..], b"II*\0"].concat();
    let picture = &LOSSY[12..];
    for (name, bytes) in [
        ("beside the picture", webp_of(8, &[picture, &camera])),
        ("in a frame", animation(8, &[picture, &camera])),
        ("before a frame", animation(8, &[&camera, picture])),
    ] {
        // Before the decoder sees it, because without this check the test would ask for the 4 GB.
        assert!(sound_webp(&bytes, (32, 24)).is_none(), "{name}");
        assert_refused(name, &bytes);
    }
}

/// The tables of lossless pictures take up to 170 times the bytes that they have in the file.
#[test]
fn a_webp_holds_at_most_500_kb_of_lossless_data() {
    let lossless = |length| part(b"VP8L", &vec![0; length]);
    let is_sound = |bytes: Vec<u8>| sound_webp(&bytes, (32, 24)).is_some();
    assert!(is_sound(webp_of(0, &[&lossless(500_000)])));
    assert!(!is_sound(webp_of(0, &[&lossless(500_001)])));
    let transparency = part(b"ALPH", &vec![0; 500_001]);
    assert!(!is_sound(webp_of(16, &[&transparency, &LOSSY[12..]])));
    // All of the first frame together, and nothing of the others, which are not read.
    let (most, more) = (lossless(500_000), lossless(500_001));
    assert!(is_sound(animation_of(0, &[&[&most], &[&more], &[&most]])));
    assert!(!is_sound(animation_of(0, &[&[&more], &[&most]])));
    assert!(!is_sound(animation(
        0,
        &[&lossless(250_000), &lossless(250_001)]
    )));
}

/// Where the scans of a JPEG begin.
fn scans(jpeg: &[u8]) -> Vec<usize> {
    let is_scan = |at: &usize| jpeg[*at..].starts_with(&[0xff, 0xda]);
    (0..jpeg.len()).filter(is_scan).collect()
}

/// Our progressive picture, whose first scan is repeated until there are this many in all.
fn with_scans(count: usize) -> Vec<u8> {
    let scans = scans(PROGRESSIVE);
    let (before, rest) = PROGRESSIVE.split_at(scans[0]);
    // The tables of the second scan stand before it.
    let is_mark = |two: &[u8]| two[0] == 0xff && two[1] != 0;
    let length = 2 + rest[2..].windows(2).position(is_mark).unwrap();
    let (scan, after) = rest.split_at(length);
    [before, &scan.repeat(count + 1 - scans.len()), after].concat()
}

/// Each scan walks the whole picture, so that a small file could take seconds.
#[test]
fn a_jpeg_has_at_most_20_scans() {
    assert!(icon(&with_scans(20)).is_some());
    assert_refused("21 scans", &with_scans(21));
}

/// Otherwise a file could show us one part that hides scans, and the decoder another.
#[test]
fn before_its_pixels_a_jpeg_is_read_as_the_decoder_reads_it() {
    let bytes = with_scans(20);
    let (before, after) = bytes.split_at(scans(&bytes)[0]);
    let with = |gap: &[u8]| [before, gap, after].concat();
    for gap in [&[0][..], &[0xff, 0], &[0xff, 0, 0xe1, 0, 2]] {
        assert!(whole_jpeg(&with(gap)).is_none(), "{gap:x?}");
    }
    // Padding, and a part whose name would belong to the pixels later.
    for gap in [&[0xff][..], &[0xff, 0xd0, 0, 2]] {
        assert!(whole_jpeg(&with(gap)).is_some(), "{gap:x?}");
    }
}

/// Phones put a video behind a photo, which may contain any mark.
#[test]
fn what_follows_the_end_of_a_jpeg_does_not_matter() {
    let junk = [&[0xff, 0xda, 0, 8][..], &[0x55; 5_000]].concat();
    for whole in [&jpeg(&halves(32, 24))[..], PROGRESSIVE] {
        let bytes = [whole, &junk.repeat(30)].concat();
        assert_eq!(whole_jpeg(&bytes), Some(whole));
        assert_eq!(icon_of(&bytes), icon_of(whole));
        // But its own end must be there.
        let cut = &whole[..whole.len() - 2];
        assert_refused("no end", &[cut, &[0xff, 0xda, 0, 2, 0xff, 0xda]].concat());
    }
}

/// The list says 16 and the picture 32, so that our limits looked at the wrong one.
#[test]
fn a_file_with_two_sizes_is_refused_before_anything_else() {
    let bytes = ico(&[(16, &bmp(32, 32, RED))]);
    assert!(decode(&bytes, |_| panic!("too late")).is_none());
}

#[test]
fn of_the_profile_of_a_png_at_most_8_mb_are_unpacked() {
    let with_profile = |length| {
        let mut bytes = vec![];
        let mut encoder = PngEncoder::new(&mut bytes);
        encoder.set_icc_profile(vec![0; length]).unwrap();
        red(100, 100).write_with_encoder(encoder).unwrap();
        bytes
    };
    for (length, is_read) in [(7_000_000, true), (9_000_000, false)] {
        let bytes = with_profile(length);
        let profile = open(ImageFormat::Png, &bytes).unwrap().icc_profile();
        assert_eq!(profile.unwrap().is_some(), is_read, "{length}");
        assert!(icon(&bytes).is_some());
    }
}

/// The first frame of a GIF may be larger than the GIF says.
#[test]
fn a_gif_whose_frame_needs_too_much_memory_is_refused() {
    let with_frame = |side: u32| {
        let mut bytes = gif(&[&RgbaImage::new(side, side)]);
        // 3,400 by 3,400, which leaves 82 MB of the 128.
        bytes[6..10].copy_from_slice(&[0x48, 0x0d, 0x48, 0x0d]);
        bytes
    };
    assert!(decode(&with_frame(3_500), |_| true).is_some());
    assert!(decode(&with_frame(4_600), |_| true).is_none());
}

#[test]
fn what_is_no_picture_is_refused_whatever_its_name() {
    let avif = b"\0\0\0\x18ftypavif\0\0\0\0avifmif1\0\0\0\x14ispe\0\0\0\0\0\0\0\x64\0\0\0\x64";
    for (name, bytes) in [
        ("nothing", &b""[..]),
        ("SVG", b"<svg xmlns='http://www.w3.org/2000/svg'/>"),
        ("HTML", b"<!doctype html><title>Not found</title>"),
        ("AVIF", avif),
        ("BMP", b"BM\x46\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0"),
        ("TIFF", b"II*\0\x08\0\0\0"),
        ("a mouse pointer", b"\0\0\x02\0\x01\0\x10\x10\0\0"),
    ] {
        assert_refused(name, bytes);
        assert_refused(name, &ico(&[(16, bytes)]));
    }
}

#[test]
fn a_file_that_ends_in_the_middle_is_refused() {
    // Not one color, so that its pixels are most of the file.
    let picture = draw(100, 100, |x, y| {
        [(x * y) as u8, (x * 7) as u8, (y * 5) as u8, 255]
    });
    let [with_place, ..] = photos(&picture, 1);
    let small = png(&draw(48, 48, |x, y| [(x * y) as u8, x as u8, y as u8, 255]));
    for (name, bytes) in [
        ("png", png(&picture)),
        ("png with metadata", with_place),
        ("jpeg", jpeg(&picture)),
        ("gif", gif(&[&picture])),
        ("webp", webp(&picture)),
        ("lossy", LOSSY.to_vec()),
        ("progressive", PROGRESSIVE.to_vec()),
        ("ico", ico(&[(48, &small)])),
    ] {
        assert!(icon(&bytes).is_some(), "{name}");
        for tenths in 1..10 {
            let part = &bytes[..bytes.len() * tenths / 10];
            assert_refused(&format!("{tenths} tenths of a {name}"), part);
        }
    }
}

/// A cheap generator with a fixed start, so that every run is the same.
struct Dice(u64);

impl Dice {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

/// Calls what is inside of `alone`, because a panic there would only count as no picture.
#[test]
fn damaged_pictures_never_panic() {
    let picture = halves(24, 20);
    let [png_photo, jpeg, webp_photo] = photos(&picture, 6);
    let (inside, old) = (png(&halves(24, 24)), bmp(16, 16, RED));
    let files: [(&str, &[&[u8]]); 5] = [
        ("png", &[&png_photo, &png(&picture)]),
        ("jpeg", &[&jpeg, PROGRESSIVE]),
        ("gif", &[&gif(&[&picture, &picture])]),
        ("webp", &[&webp_photo, &webp(&picture), LOSSY]),
        ("ico", &[&ico(&[(24, &inside)]), &ico(&[(16, &old)])]),
    ];
    // Damage often makes a picture huge, and unpacking those would take minutes.
    let fits: Fits = |(width, height)| width * height < 100_000;
    thread::scope(|scope| {
        for (name, files) in files {
            scope.spawn(move || {
                let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
                let mut read = 0;
                for n in 0..20_000 {
                    let mut bytes = files[n % files.len()].to_vec();
                    for _ in 0..=dice.below(6) {
                        let at = dice.below(bytes.len());
                        bytes[at] = match dice.below(4) {
                            0 => 0,
                            1 => 0xff,
                            2 => bytes[at] ^ 1 << dice.below(8),
                            _ => dice.below(256) as u8,
                        };
                    }
                    if name == "png" {
                        correct_checksums(&mut bytes);
                    }
                    if let Some(picture) = decode(&bytes, fits) {
                        read += 1;
                        assert!(make_thumbnail(picture.clone()).is_some());
                        // One that lost its colours shows nothing, and gives none.
                        let _ = make_icon(picture, ICON);
                    }
                }
                // Damage that nothing gets past would show nothing.
                assert!((500..19_500).contains(&read), "{name}: {read}");
            });
        }
    });
}

#[test]
fn a_panic_gives_no_picture_and_the_next_one_works() {
    assert!(alone::<()>(|| panic!("a decoder is broken")).is_none());
    assert_eq!(alone(|| Some(1)), Some(1));
}

#[test]
fn one_picture_is_read_at_a_time() {
    let now = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                alone(|| {
                    assert_eq!(now.fetch_add(1, Ordering::SeqCst), 0);
                    thread::sleep(Duration::from_millis(2));
                    now.fetch_sub(1, Ordering::SeqCst);
                    Some(())
                })
                .expect("nothing else was read")
            });
        }
    });
}

/// The most that a copy of our size can weigh: the worker keeps none above 40 KB.
#[test]
fn a_copy_of_noise_is_small() {
    let mut dice = Dice(7);
    let noise = RgbImage::from_fn(432, 288, |_, _| Rgb([0; 3].map(|_| dice.below(256) as u8)));
    let mut bytes = vec![];
    noise
        .write_with_encoder(PngEncoder::new(&mut bytes))
        .unwrap();
    assert!(thumbnail(&bytes).unwrap().bytes.len() < 40_000);
}

#[test]
fn a_smaller_icon_is_made_like_any_other() {
    let photo = |picture: &RgbaImage| photos(picture, 1)[0].clone();
    for (from, side) in [(64, 40), (40, 40), (16, 16)] {
        let made = smaller_icon(&photo(&halves(from, from)), 40).unwrap();
        let read = image::load_from_memory_with_format(&made, ImageFormat::Png).unwrap();
        assert_eq!((read.width(), read.height()), (side, side), "{from}");
        // Nothing but pixels gets into it, and making it again changes nothing.
        assert!(!made.windows(PLACE.len()).any(|part| part == PLACE));
        assert_eq!(smaller_icon(&made, 40).unwrap(), made, "{from}");
    }
    // What the app refuses stays refused.
    assert_eq!(smaller_icon(&png(&red(15, 15)), 40), None);
    assert_eq!(smaller_icon(&png(&draw(64, 64, |_, _| CLEAR)), 40), None);
    assert_eq!(smaller_icon(b"<svg onload='alert(1)'/>", 40), None);
}
