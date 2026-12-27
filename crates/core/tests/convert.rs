//! Turning hostile HTML into blocks.

use std::time::{Duration, Instant};

use feedstone_core::blocks::{Block, BlockKind, Cell, Inline, VideoRef, plain_text};
use feedstone_core::extract::convert::{convert, convert_html};
use feedstone_core::extract::{ExtractError, parse_page};
use url::Url;

const MANY: usize = 50_000;

fn base() -> Url {
    Url::parse("https://example.com/blog/post").unwrap()
}

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

fn kinds(html: &str) -> Vec<BlockKind> {
    let blocks = convert_html(html, &base());
    blocks.into_iter().map(|block| block.kind).collect()
}

fn text(html: &str) -> String {
    plain_text(&convert_html(html, &base()))
}

fn t(text: &str) -> Inline {
    Inline::Text(text.into())
}

fn paragraph(text: &str) -> BlockKind {
    BlockKind::Paragraph {
        text: vec![t(text)],
    }
}

fn image(src: &str, alt: &str) -> BlockKind {
    BlockKind::Image {
        src: url(src),
        alt: alt.into(),
        caption: vec![],
    }
}

/// Runs `work` and fails when it is slow, even in a debug build.
fn quickly<T>(work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let took = start.elapsed();
    assert!(took < Duration::from_secs(5), "took {took:?}");
    result
}

fn assert_too_deep(html: &str) {
    let start: String = html.chars().take(60).collect();
    let result = quickly(|| parse_page(html).err());
    assert_eq!(result, Some(ExtractError::TooDeep), "{start}");
    quickly(|| convert_html(html, &base()));
}

// Blocks

#[test]
fn code_keeps_its_language_and_spacing() {
    assert_eq!(
        kinds("<pre><code class=\"language-rust\">a\n  b</code></pre>"),
        [BlockKind::Code {
            language: Some("rust".into()),
            text: "a\n  b".into()
        }]
    );
}

#[test]
fn code_lines_in_their_own_elements_stay_apart() {
    assert_eq!(
        kinds("<pre><div>a</div><div>b</div>c<br>d\n</pre>"),
        [BlockKind::Code {
            language: None,
            text: "a\nb\nc\nd".into()
        }]
    );
}

#[test]
fn picture_gives_one_image() {
    assert_eq!(
        kinds(r#"<picture><source srcset="/a.webp 1x"><img src="/a.jpg" alt="x"></picture>"#),
        [image("https://example.com/a.jpg", "x")]
    );
}

#[test]
fn picture_without_a_usable_image_falls_back_to_its_sources() {
    assert_eq!(
        kinds(
            r#"<picture><source srcset="/s,1.webp 100w, /l,2.webp 900w"><img src="data:x"></picture>"#
        ),
        [image("https://example.com/l,2.webp", "")]
    );
}

#[test]
fn lazy_image_uses_the_real_source() {
    assert_eq!(
        kinds(r#"<img src="data:image/gif;base64,R0lGOD" data-src="/real.jpg">"#),
        [image("https://example.com/real.jpg", "")]
    );
}

#[test]
fn image_splits_its_paragraph() {
    assert_eq!(
        kinds(r#"<p>before <a href="/big"><img src="/a.jpg"></a> after</p>"#),
        [
            paragraph("before"),
            image("https://example.com/a.jpg", ""),
            paragraph("after")
        ]
    );
}

#[test]
fn tracking_pixel_is_dropped() {
    assert_eq!(
        kinds(r#"<img src="/p.gif" width="1" height="1"><p>x</p>"#),
        [paragraph("x")]
    );
}

#[test]
fn figure_caption_goes_to_the_image() {
    assert_eq!(
        kinds("<figure><img src=/a.jpg><figcaption>A <b>cat</b></figcaption></figure>"),
        [BlockKind::Image {
            src: url("https://example.com/a.jpg"),
            alt: String::new(),
            caption: vec![t("A "), Inline::Strong(vec![t("cat")])],
        }]
    );
}

#[test]
fn figure_caption_without_an_image_is_a_paragraph() {
    assert_eq!(
        kinds("<figure><pre>x</pre><figcaption>Listing</figcaption></figure>"),
        [
            BlockKind::Code {
                language: None,
                text: "x".into()
            },
            paragraph("Listing")
        ]
    );
}

#[test]
fn details_becomes_collapsible() {
    let BlockKind::Collapsible { summary, blocks } =
        kinds("<details><summary>S</summary><p>T</p></details>").remove(0)
    else {
        panic!("not collapsible");
    };
    assert_eq!(summary, [t("S")]);
    assert_eq!(blocks[0].kind, paragraph("T"));
}

#[test]
fn underline_is_plain_text() {
    assert_eq!(kinds("<u>word</u>"), [paragraph("word")]);
}

#[test]
fn formula_is_kept_as_text() {
    assert_eq!(
        text("<math><mi>x</mi><annotation encoding=\"application/x-tex\">x^2</annotation></math>"),
        "x^2"
    );
    // KaTeX adds a second copy, only for display.
    assert_eq!(text("a <span class=katex-html>xx</span>b"), "a b");
}

#[test]
fn headings_lists_quotes_and_dividers() {
    let blocks = convert_html(
        "<h2>H</h2><ol><li>one<ul><li>two</li></ul></li></ol><blockquote><p>q</p></blockquote><hr>",
        &base(),
    );
    let block = |id, kind| Block { id, kind };
    assert_eq!(
        blocks,
        [
            block(
                0,
                BlockKind::Heading {
                    level: 2,
                    text: vec![t("H")]
                }
            ),
            block(
                1,
                BlockKind::List {
                    ordered: true,
                    items: vec![vec![
                        block(2, paragraph("one")),
                        block(
                            3,
                            BlockKind::List {
                                ordered: false,
                                items: vec![vec![block(4, paragraph("two"))]]
                            }
                        ),
                    ]]
                }
            ),
            block(
                5,
                BlockKind::Quote {
                    blocks: vec![block(6, paragraph("q"))]
                }
            ),
            block(7, BlockKind::Divider),
        ]
    );
}

#[test]
fn data_table_keeps_rows_and_headers() {
    let cell = |header, text: &str| Cell {
        header,
        text: vec![t(text)],
    };
    assert_eq!(
        kinds("<table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table>"),
        [BlockKind::Table {
            rows: vec![
                vec![cell(true, "a"), cell(true, "b")],
                vec![cell(false, "1"), cell(false, "2")]
            ]
        }]
    );
}

#[test]
fn layout_table_keeps_its_contents_as_blocks() {
    assert_eq!(
        kinds("<table><tr><td><p>a</p><img src=/a.jpg></td></tr></table>"),
        [paragraph("a"), image("https://example.com/a.jpg", "")]
    );
}

#[test]
fn inline_formatting() {
    assert_eq!(
        kinds(
            "<p>a <b><i>b</i></b><br><code>c</code> x<sup>2</sup><sub>i</sub> <a href=../d>d</a>"
        ),
        [BlockKind::Paragraph {
            text: vec![
                t("a "),
                Inline::Strong(vec![Inline::Emphasis(vec![t("b")])]),
                Inline::LineBreak,
                Inline::Code("c".into()),
                t(" x"),
                Inline::Sup(vec![t("2")]),
                Inline::Sub(vec![t("i")]),
                t(" "),
                Inline::Link {
                    url: url("https://example.com/d"),
                    text: vec![t("d")]
                },
            ]
        }]
    );
}

#[test]
fn audio_and_video_files() {
    assert_eq!(
        kinds("<video><source src=/v.mp4>no video</video><audio src=/a.mp3></audio>"),
        [
            BlockKind::Video {
                src: VideoRef::File {
                    src: url("https://example.com/v.mp4")
                }
            },
            BlockKind::Audio {
                src: url("https://example.com/a.mp3")
            }
        ]
    );
}

#[test]
fn youtube_frame_becomes_a_video() {
    for host in ["www.youtube.com", "youtube.com", "www.youtube-nocookie.com"] {
        assert_eq!(
            kinds(&format!(
                "<iframe src=\"https://{host}/embed/dQw4w9WgXcQ?x=1\"></iframe>"
            )),
            [BlockKind::Video {
                src: VideoRef::YouTube {
                    id: "dQw4w9WgXcQ".into()
                }
            }]
        );
    }
}

#[test]
fn keep_drops_a_part_with_everything_inside() {
    let doc = parse_page("<div id=a><p>junk</p></div><p>text</p>").unwrap();
    let junk = doc.select("#a").nodes()[0].id;
    let blocks = convert(&doc, &base(), &|id| id != junk);
    assert_eq!(plain_text(&blocks), "text");
}

#[test]
fn plain_text_separates_blocks_and_cells() {
    assert_eq!(
        text("<p>a<br>b</p><ul><li>c<li>d</ul><table><tr><td>1<td>2</table>"),
        "a\nb\nc\nd\n1\t2"
    );
}

#[test]
fn blocks_survive_being_stored() {
    let html = format!(
        "{}<table><tr><td><a href=/x><b><i><sub><sup><code>x</code></sup></sub></i></b></a><td>y",
        "<ul><li>".repeat(40)
    );
    let blocks = convert_html(&html, &base());
    assert_eq!(plain_text(&blocks), "x\ty");
    let json = serde_json::to_string(&blocks).unwrap();
    assert_eq!(serde_json::from_str::<Vec<Block>>(&json).unwrap(), blocks);
}

// Hostile content

#[test]
fn active_content_gives_nothing() {
    for html in [
        r#"<iframe src="https://evil.example/">x</iframe>"#,
        r#"<iframe src="https://www.youtube.com.evil.example/embed/dQw4w9WgXcQ"></iframe>"#,
        r#"<iframe src="https://www.youtube.com/embed/%22onload=x()"></iframe>"#,
        "<script>x</script>",
        "<style>x</style>",
        "<svg><text>x</text></svg>",
        "<svg><foreignObject><p>x</p></foreignObject></svg>",
        "<form><p>x</p><input value=x></form>",
        "<template><p>x</p></template>",
        "<object data=x>x</object>",
    ] {
        let html = format!("{html}<p>after</p>");
        assert_eq!(kinds(&html), [paragraph("after")], "{html}");
    }
}

#[test]
fn dangerous_links_become_text() {
    for href in [
        "javascript:alert(1)",
        "\tJaVaScRiPt:alert(1)",
        "java\nscript:alert(1)",
        "&#106;avascript:alert(1)",
        "data:text/html,x",
        "file:///etc/passwd",
        "vbscript:x",
        "feedstone://x",
    ] {
        let html = format!("<a href=\"{href}\">t</a>");
        assert_eq!(kinds(&html), [paragraph("t")], "{href}");
    }
}

#[test]
fn dangerous_images_give_nothing() {
    for src in [
        "file:///etc/passwd",
        "data:image/svg+xml,<svg onload='x'/>",
        "javascript:x",
        "",
    ] {
        let html = format!("<img src=\"{src}\"><video src=\"{src}\"></video><p>after</p>");
        assert_eq!(kinds(&html), [paragraph("after")], "{src}");
    }
}

#[test]
fn escaped_markup_stays_text() {
    assert_eq!(
        kinds(r#"<p onclick="x">&lt;script&gt;</p>"#),
        [paragraph("<script>")]
    );
}

#[test]
fn text_from_a_refused_page_stays_text() {
    let html = format!(
        "{}<script>bad()</script><p>&lt;b&gt; <<i>u>&amp;lt;</p><p>two</p>",
        "<div>".repeat(MANY)
    );
    assert_eq!(kinds(&html), [paragraph("<b> <u>&lt;"), paragraph("two")]);
}

#[test]
fn deep_nesting_is_refused_and_reduced_to_text() {
    let html = format!("{}<p>t</p>{}", "<div>".repeat(MANY), "</div>".repeat(MANY));
    assert_too_deep(&html);
    assert_eq!(quickly(|| text(&html)), "t");
}

#[test]
fn deep_nesting_of_other_tags_is_quick() {
    for unit in ["<b>", "<table><tr><td>", "<ul><li>", "<a><b></a>"] {
        let html = format!("{}t", unit.repeat(MANY));
        quickly(|| parse_page(&html).err());
        assert_eq!(quickly(|| text(&html)), "t", "{unit}");
    }
}

#[test]
fn nesting_that_only_looks_closed_is_refused() {
    for unit in [
        "<div></x>",
        "<div/>",
        "<div t='</div>'>",
        "<div><!--</div>-->",
        // Closing tags that HTML ignores, because a block is in the way.
        "<span><div></span>",
        "<div><object></div>",
        "<div><table><td></div>",
        // Closing tags inside text that is not markup.
        "<div><script></div></script>",
        "<div><script><!--<script></script></div>--></script>",
        "<div><textarea></div></textarea>",
        "<div><iframe></div></iframe>",
        "<div><?</div>",
        "<div></ </div>",
        "<div><!DOCTYPE </div>",
        // Tags that look as if they closed themselves.
        "<optgroup>",
        "<rt>",
        "<marquee><p>",
        // Foreign content has its own rules.
        "<svg>",
        "<svg><desc>",
        "<div><svg><![CDATA[</div>]]></svg>",
        "<math><mi>",
        "<math><annotation-xml encoding=text/html>",
        "<template>",
        "<template><tr></tr><tr><td>",
    ] {
        assert_too_deep(&unit.repeat(MANY));
    }
}

#[test]
fn nesting_hidden_from_a_simple_scan_is_refused() {
    let deep = "<div>".repeat(MANY);
    for start in [
        // Text-only tags that HTML ignores where they stand.
        "<template><col><xmp><template>",
        "<svg><style>",
        "<noscript><svg></noscript><title>",
        "<svg><title><p></title>",
        // In HTML this is a comment that ends at the first `>`.
        "<![CDATA[>",
        "<!-->",
        "<!--->",
        "<!----!>",
        "<script><!--></script>",
        "<a b='x'c=\">\">",
        "<a b=/>",
    ] {
        assert_too_deep(&format!("{start}{deep}"));
    }
    let framesets = "<frameset>".repeat(MANY);
    assert_too_deep(&framesets);
    assert_too_deep(&format!("<frameset><xmp>{framesets}"));
    assert_too_deep(&format!("<frameset><svg><![CDATA[>{framesets}"));
}

#[test]
fn formatting_tags_that_html_recreates_are_limited() {
    let tags: String = (0..500).map(|n| format!("<b c={n}>")).collect();
    assert_too_deep(&format!("<p>{tags}{}", "<p>x".repeat(8_000)));
    // Tags re-create them as well as text.
    assert_too_deep(&format!("<p>{tags}{}", "<p><br>".repeat(8_000)));
}

#[test]
fn recreated_attributes_are_limited() {
    let attributes: String = (0..1_000).map(|n| format!(" a{n}")).collect();
    assert_too_deep(&format!("<p><b{attributes}>{}", "<p>x".repeat(50_000)));
    let link = "x".repeat(1_000_000);
    assert_too_deep(&format!("<p><a href={link}>{}", "<p>x".repeat(50_000)));
}

#[test]
fn many_attributes_are_refused() {
    // The parser compares every attribute of a tag with all the others.
    let attributes: String = (0..500_000).map(|n| format!(" a{n}")).collect();
    assert_too_deep(&format!("<p{attributes}>"));
    assert_too_deep(&format!("</p{attributes}>"));
    // It also collects those of every `<html>` and `<body>` on the first one.
    for name in ["html", "body"] {
        let tags: String = (0..200_000).map(|n| format!("<{name} a{n}>")).collect();
        assert_too_deep(&format!("<body>{tags}"));
    }
}

#[test]
fn slow_searches_are_limited() {
    // The parser searches all open elements for each of these.
    let deep = "<span>".repeat(500);
    for unit in ["</x>", "<hr>"] {
        assert_too_deep(&format!("{deep}{}", unit.repeat(200_000)));
    }
    // It keeps every long name in one table, which gets slow when it is full.
    let names: String = (0..200_000).map(|n| format!("<p long-name-{n}>")).collect();
    assert_too_deep(&names);
}

#[test]
fn leftover_markers_are_limited() {
    // `</template>` leaves a marker for each `<object>`, and `</b>` searches all of them.
    let markers = format!("<template>{}</template>", "<object>".repeat(20)).repeat(5_000);
    assert_too_deep(&format!("{markers}{}", "<b></b>".repeat(MANY)));
}

#[test]
fn many_images_in_one_picture_are_quick() {
    let images = "<img>".repeat(100_000);
    let html = format!("<picture>{images}<source srcset=/a.webp></picture>");
    let blocks = quickly(|| convert_html(&html, &base()));
    assert_eq!(blocks.len(), 100_000);
    let html = format!("<picture>{images}</picture>");
    assert_eq!(quickly(|| convert_html(&html, &base())), []);
}

#[test]
fn one_link_around_many_paragraphs_stays_small() {
    let html = format!(
        "<a href=/{}><div>{}</div></a>",
        "x".repeat(20_000),
        "<p>x</p>".repeat(MANY)
    );
    let blocks = quickly(|| convert_html(&html, &base()));
    assert_eq!(blocks.len(), MANY);
    let json = serde_json::to_string(&blocks).unwrap();
    assert!(json.len() < 40_000_000, "{} bytes", json.len());
}

#[test]
fn ordinary_untidy_page_is_parsed() {
    let html = format!(
        "<!DOCTYPE html><html><head><title>x</title></head><body>{}<ul>{}</ul>{}</body></html>",
        "<p>text <b>bold <i>both</b> x</i><br><img src=/a.jpg>".repeat(5_000),
        "<li>item <a href=/x>link</a> <span>x".repeat(5_000),
        "<div><p>a<table><tr><td>b<td>c</table><input></div>".repeat(5_000)
    );
    quickly(|| parse_page(&html).map(|_| ())).unwrap();
}

#[test]
fn text_beyond_the_block_nesting_limit_is_kept() {
    let html = format!("{}<p>deep <a href=/x>link</a></p>", "<div>".repeat(200));
    parse_page(&html).map(|_| ()).unwrap();
    assert_eq!(kinds(&html), [paragraph("deep link")]);
}

// Random input

/// A small generator with a fixed seed, so a failure can be repeated.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }
}

const FRAGMENTS: &[&str] = &[
    "<p>",
    "</p>",
    "<div>",
    "</div>",
    "<b>",
    "</b>",
    "<i>",
    "</i>",
    "<a href=/x>",
    "</a>",
    "<a href='javascript:x'>",
    "<a href=mailto:a@b.c>",
    "<a href='data:x'>",
    "<a href=\"",
    "\">",
    "<table>",
    "</table>",
    "<tr>",
    "</tr>",
    "<td>",
    "</td>",
    "<th>",
    "<caption>",
    "<col>",
    "<ul>",
    "</ul>",
    "<ol>",
    "<li>",
    "</li>",
    "<pre>",
    "</pre>",
    "<code class=lang-x>",
    "</code>",
    "<img src=/a.png>",
    "<img src=file:///x>",
    "<img data-src=ftp://x/y>",
    "<picture>",
    "<source srcset='/a 1x, javascript:x 2x'>",
    "</picture>",
    "<figure>",
    "</figure>",
    "<figcaption>",
    "</figcaption>",
    "<details>",
    "<summary>",
    "</summary>",
    "</details>",
    "<blockquote>",
    "</blockquote>",
    "<h1>",
    "</h1>",
    "<hr>",
    "<br>",
    "<svg>",
    "</svg>",
    "<math>",
    "</math>",
    "<annotation encoding=application/x-tex>",
    "<foreignObject>",
    "<desc>",
    "<script>",
    "</script>",
    "<style>",
    "</style>",
    "<template>",
    "</template>",
    "<form>",
    "</form>",
    "<select>",
    "<option>",
    "<video src=//h/v>",
    "</video>",
    "<audio>",
    "<source src=x:y>",
    "<iframe src=//youtube.com/embed/aaaaaaaaaaa>",
    "</iframe>",
    "<!--",
    "-->",
    "<![CDATA[",
    "]]>",
    "text",
    " ",
    "\n",
    "&lt;",
    "&#0;",
    "\0",
    "é",
    "<",
    ">",
    "/",
    "=",
    "'",
];

fn check_links(value: &serde_json::Value) {
    match value {
        serde_json::Value::Object(fields) => {
            for (name, value) in fields {
                if let ("url" | "src", Some(link)) = (name.as_str(), value.as_str()) {
                    let scheme = url(link).scheme().to_owned();
                    let allowed = matches!(scheme.as_str(), "http" | "https")
                        || (name == "url" && scheme == "mailto");
                    assert!(allowed, "{link}");
                }
                check_links(value);
            }
        }
        serde_json::Value::Array(values) => values.iter().for_each(check_links),
        _ => {}
    }
}

#[test]
fn random_markup_never_panics_or_gives_other_links() {
    let mut random = Random(0x5eed);
    let mut links = 0;
    for _ in 0..20_000 {
        let length = random.below(60);
        let html: String = (0..length)
            .map(|_| FRAGMENTS[random.below(FRAGMENTS.len())])
            .collect();
        let json = serde_json::to_value(convert_html(&html, &base())).unwrap();
        links += usize::from(json.to_string().contains("http"));
        check_links(&json);
    }
    assert!(links > 1_000, "the input hardly gave any links");
}
