//! Turning hostile HTML into blocks.

use std::time::{Duration, Instant};

use feedstone_core::blocks::{Block, BlockKind, Cell, Inline, VideoRef, plain_text};
use feedstone_core::extract::convert::{convert, convert_html};
use feedstone_core::extract::{ExtractError, parse_page};
use url::Url;

const MANY: usize = 50_000;
/// Repeats of something with four tags, which stay within the limit for a page.
const FEWER: usize = 37_000;
/// The most blocks one article may have.
const MAX_BLOCKS: usize = 50_000;
/// The most parts one article may have, counting blocks, list items, rows, cells and pieces of text.
const MAX_PARTS: usize = 200_000;
/// The most tags one page may have.
const MAX_TAGS: usize = 150_000;
/// The most attributes one page may have.
const MAX_ATTRIBUTES: usize = 150_000;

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

/// Runs `work` and fails when it hangs. The limit is high because the computer may be busy, so
/// sizes are chosen to take far longer than this without the protection being tested.
fn quickly<T>(work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let took = start.elapsed();
    assert!(took < Duration::from_secs(30), "took {took:?}");
    result
}

/// Converts a page that parses, timing only the conversion.
fn convert_quickly(html: &str, base: &Url) -> Vec<Block> {
    let doc = parse_page(html).unwrap();
    quickly(|| convert(&doc, base, &|_| true))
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
fn lazy_image_wins_over_a_placeholder() {
    for lazy in [
        "data-src=/real.jpg",
        "data-srcset='/small.jpg 300w, /real.jpg 800w'",
        "data-lazy-srcset='/real.jpg 800w'",
    ] {
        assert_eq!(
            kinds(&format!("<img src=/placeholder.gif {lazy}>")),
            [image("https://example.com/real.jpg", "")],
            "{lazy}"
        );
    }
    // One that cannot be used does not hide the others.
    assert_eq!(
        kinds("<img data-src=data:x data-srcset='data:x 1x' src=/real.jpg>"),
        [image("https://example.com/real.jpg", "")]
    );
}

#[test]
fn noscript_copy_of_an_image_is_dropped() {
    let real = image("https://example.com/a.jpg", "");
    for html in [
        "<img data-src=/a.jpg><noscript><img src=/a.jpg></noscript>",
        "<p><a href=/x><img data-src=/a.jpg></a> <noscript><img src=/a.jpg></noscript></p>",
        // The copy often starts with a smaller size.
        "<img data-srcset='/a.jpg 800w'><noscript><img src=/s.jpg srcset='/a.jpg 800w'></noscript>",
    ] {
        assert_eq!(kinds(html), std::slice::from_ref(&real), "{html}");
    }
    let captioned = BlockKind::Image {
        src: url("https://example.com/a.jpg"),
        alt: String::new(),
        caption: vec![t("Pie")],
    };
    for images in [
        "<img data-src=/a.jpg><noscript><img src=/a.jpg></noscript>",
        "<img data-src=/a.jpg><p></p><noscript><img src=/a.jpg></noscript>",
        "<noscript><img src=/a.jpg></noscript><img data-src=/a.jpg>",
        // The only one.
        "<noscript><img src=/a.jpg></noscript>",
        "<img src=data:x><noscript><img src=/a.jpg></noscript>",
    ] {
        let html = format!("<figure>{images}<figcaption>Pie</figcaption></figure>");
        assert_eq!(kinds(&html), std::slice::from_ref(&captioned), "{html}");
    }
}

#[test]
fn other_noscript_images_are_kept() {
    let a = image("https://example.com/a.jpg", "");
    let b = image("https://example.com/b.jpg", "");
    assert_eq!(
        kinds("<img src=/a.jpg><noscript><img src=/b.jpg></noscript>"),
        [a.clone(), b]
    );
    assert_eq!(
        kinds("<img src=/a.jpg>text<noscript><img src=/a.jpg></noscript>"),
        [a.clone(), paragraph("text"), a.clone()]
    );
    // Only copies in `<noscript>` are dropped.
    assert_eq!(kinds("<img src=/a.jpg><img src=/a.jpg>"), [a.clone(), a]);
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
fn formula_in_a_script_is_kept_as_code() {
    for kind in ["math/tex", "math/tex; mode=display", "Math/TeX"] {
        assert_eq!(
            kinds(&format!("<p>x <script type='{kind}'>a<b>c</b></script> y")),
            [BlockKind::Paragraph {
                text: vec![t("x "), Inline::Code("a<b>c</b>".into()), t(" y")],
            }],
            "{kind}"
        );
    }
    assert_eq!(text("a<script type=math/text>x</script>"), "a");
}

#[test]
fn object_gives_what_is_inside_it() {
    assert_eq!(
        text("<p>is <object data=x.svg type=image/svg+xml>\\forall</object> x"),
        "is \\forall x"
    );
    assert_eq!(
        kinds("<object data=/x.swf><param name=a><embed src=/x><p>a</p><img src=/a.jpg></object>"),
        [paragraph("a"), image("https://example.com/a.jpg", "")]
    );
}

#[test]
fn page_inside_a_form_is_kept() {
    let html = "<body><form action=/x method=post><input type=hidden value=x>\
        <h1>Title</h1><p>one</p><select><option>x</select><textarea>x</textarea>\
        <button>x</button><p>two</p></form></body>";
    assert_eq!(text(html), "Title\none\ntwo");
    assert_eq!(text("a<form>b</form>c"), "a\nb\nc");
}

#[test]
fn button_in_a_heading_keeps_its_text() {
    assert_eq!(
        text("<h3><button>Why?</button></h3><p>So.<button>Share</button></p>"),
        "Why?\nSo."
    );
    assert_eq!(
        text("<details><summary><h3><button>Why?</button></h3></summary>So.</details>"),
        "Why?\nSo."
    );
}

#[test]
fn deleted_text_is_left_out() {
    for tag in ["del", "s", "strike"] {
        let html = format!("<p>Now <{tag}>10 €</{tag}> 5 €</p>");
        assert_eq!(text(&html), "Now 5 €", "{tag}");
    }
}

#[test]
fn text_after_an_unclosed_deletion_is_kept() {
    for tag in ["del", "s", "strike"] {
        // HTML opens some of these again in every later paragraph.
        let html = format!("<p>one <{tag}>two<p>three<p>four");
        assert_eq!(text(&html), "one two\nthree\nfour", "{tag}");
        // One is missing, so none can be trusted.
        let html = format!("<p>a <{tag}>b</{tag}> <{tag}>c<p>d");
        assert_eq!(text(&html), "a b c\nd", "{tag}");
        let html = format!("</{tag}><p>a <{tag}>b<p>c");
        assert_eq!(text(&html), "a b\nc", "{tag}");
    }
    assert_eq!(text("<p>a <s>b</del> c <del>d</s> e"), "a b c d e");
    // Only real tags count.
    assert_eq!(text("<p>a <s>b<!--</s>--> c<p>d"), "a b c\nd");
    assert_eq!(text("<p>a <s>b</s> c<script>'<s>'</script>"), "a c");
}

#[test]
fn text_after_a_closing_tag_without_effect_is_kept() {
    // HTML ignores this `</del>`, so the rest is inside it too.
    assert_eq!(
        text("<div><del><p>old</del><p>new<p>more</div><p>after"),
        "old\nnew\nmore\nafter"
    );
    assert_eq!(text("<s><table><tr><td>old</s></table><p>new"), "old\nnew");
    assert_eq!(text("<p>a <button>b<p>c</p><p>d"), "a b\nc\nd");
    assert_eq!(text("<pre>a <button>b<p>c</pre>d"), "a b\nc\nd");
    for block in [
        "p",
        "h1",
        "h6",
        "ul",
        "ol",
        "dl",
        "menu",
        "dir",
        "blockquote",
        "table",
        "pre",
    ] {
        for tag in ["del", "s", "strike", "button"] {
            let html = format!("<{tag}><div>kept<{block}></{block}></div></{tag}><p>x");
            assert_eq!(text(&html), "kept\nx", "{tag} {block}");
        }
    }
    for tag in ["del", "button"] {
        let html = format!("<{tag}><div>a <span>b</span></div></{tag}><p>x");
        assert_eq!(text(&html), "x", "{tag}");
    }
}

#[test]
fn deleted_text_is_kept_inside_code() {
    assert_eq!(
        text("<pre><del>- old</del>\n<ins>+ new</ins></pre><p>a<s>b</s>"),
        "- old\n+ new\na"
    );
    // Where only text is collected, code is not a block of its own.
    assert_eq!(
        text("<details><summary><pre><s>old</s> new</pre></summary>x <s>y</s></details>"),
        "old new\nx"
    );
}

#[test]
fn custom_tags_keep_their_texts_apart() {
    assert_eq!(text("<x-p>one.</x-p><x-p>two.</x-p>"), "one. two.");
    assert_eq!(
        text("<x-r><x-c>a</x-c></x-r><x-r><x-c>b</x-c></x-r>"),
        "a b"
    );
    // Not next to other text, where a space could split a word.
    assert_eq!(text("<p>wo<x-b>rd</x-b>s, <x-b>a</x-b>."), "words, a.");
    assert_eq!(text("<pre><x-a>f</x-a><x-a>()</x-a></pre>"), "f()");
}

#[test]
fn quotation_marks_are_added() {
    assert_eq!(
        text("<p>She said <q>hello <b>you</b></q>."),
        "She said “hello you”."
    );
}

#[test]
fn neighbouring_links_to_one_address_become_one() {
    assert_eq!(
        kinds("<a href=/x>a</a><a href=../x>b</a>"),
        [BlockKind::Paragraph {
            text: vec![Inline::Link {
                url: url("https://example.com/x"),
                text: vec![t("ab")]
            }]
        }]
    );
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
fn keep_and_dropped_tags_also_apply_inside_code() {
    let html = "<pre><code>a<i id=n>1</i><script>x</script><button>Copy</button>b</code></pre>";
    let doc = parse_page(html).unwrap();
    let number = doc.select("#n").nodes()[0].id;
    let blocks = convert(&doc, &base(), &|id| id != number);
    assert_eq!(plain_text(&blocks), "ab");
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
        "<button>x</button><select><option>x</select><textarea>x</textarea><input value=x>",
        "<iframe src='https://www.youtube.com/embed/videoseries?list=x'></iframe>",
        "<template><p>x</p></template>",
        "<object data=x type=text/html></object>",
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
        "mailto:a@b.c",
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
fn refused_page_follows_the_same_rules_for_dropped_text() {
    let deep = "<div>".repeat(5_000);
    for (html, expected) in [
        ("<p>Now <s>10</s> <del>9</del> 5</p>", "Now 5"),
        ("<p>one <s>two<p>three", "one two\nthree"),
        ("<pre><del>- old</del> + new</pre>", "- old + new"),
        ("<p>a <del>b<pre>c</del></pre>d", "a\nd"),
        (
            "<h3><button>Why?</button></h3>So.<button>Share</button>",
            "Why?\nSo.",
        ),
        ("a <button>b<p>c", "a b\nc"),
        ("<x-p>one.</x-p><x-p>two.</x-p>", "one. two."),
        ("wo<x-b>rd</x-b>s", "words"),
    ] {
        let html = format!("{deep}{html}");
        assert_too_deep(&html);
        assert_eq!(text(&html), expected, "{}", &html[deep.len()..]);
    }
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
        assert_too_deep(&unit.repeat(5_000));
    }
}

#[test]
fn old_tags_that_stop_closing_tags_are_counted() {
    // Each `<dd>` closes the one before, except across an `<isindex>`.
    assert_too_deep(&"<isindex><dd>".repeat(MANY));
}

#[test]
fn nesting_hidden_from_a_simple_scan_is_refused() {
    let deep = "<div>".repeat(5_000);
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
    let framesets = "<frameset>".repeat(5_000);
    assert_too_deep(&framesets);
    assert_too_deep(&format!("<frameset><xmp>{framesets}"));
    assert_too_deep(&format!("<frameset><svg><![CDATA[>{framesets}"));
}

#[test]
fn frames_inside_a_formula_are_refused() {
    // The parser leaves the formula here, so that `<![CDATA[` hides nothing.
    for start in [
        "<math><annotation-xml encoding=text/html>",
        "<svg><desc>",
        "<svg><desc><i>",
    ] {
        for hidden in ["<frame a b c d>".repeat(60_000), "<frameset>".repeat(3_000)] {
            assert_too_deep(&format!("{start}<frameset></i><![CDATA[>{hidden}"));
        }
    }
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
fn heavy_many_attributes_are_refused() {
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
fn heavy_slow_searches_are_limited() {
    // The parser searches all open elements for each of these.
    let deep = "<span>".repeat(500);
    for unit in ["</x>", "<hr>"] {
        assert_too_deep(&format!("{deep}{}", unit.repeat(60_000)));
    }
    // It keeps every long name in one table, which gets slow when it is full.
    let names: String = (0..30_000).map(|n| format!("<p long-name-{n}>")).collect();
    assert_too_deep(&names);
}

#[test]
fn leftover_markers_are_limited() {
    // `</template>` leaves a marker for each `<object>`, and `</b>` searches all of them.
    let markers = format!("<template>{}</template>", "<object>".repeat(20)).repeat(5_000);
    assert_too_deep(&format!("{markers}{}", "<b></b>".repeat(MANY)));
}

/// Whether a link after `html` is still a link, so the work limit was not reached.
fn link_survives_after(html: &str, base: &Url) -> bool {
    let html = format!("{html}<p><a href=/end>end</a></p>");
    let blocks = convert_quickly(&html, base);
    let last = blocks.last().unwrap();
    assert_eq!(plain_text(std::slice::from_ref(last)), "end");
    matches!(&last.kind, BlockKind::Paragraph { text } if matches!(text[0], Inline::Link { .. }))
}

#[test]
fn many_images_in_one_picture_are_quick() {
    let images = "<img>".repeat(100_000);
    let html = format!("<picture>{images}<source srcset=/a.webp></picture>");
    let blocks = convert_quickly(&html, &base());
    assert_eq!(blocks.len(), MAX_BLOCKS);
    let html = format!("<picture>{images}</picture>");
    assert_eq!(convert_quickly(&html, &base()), []);
}

#[test]
fn nested_pictures_are_searched_once() {
    let images = "<img><picture><img></picture>".repeat(FEWER);
    let html = format!("<picture>{images}<source srcset=/a.webp></picture>");
    assert_eq!(convert_quickly(&html, &base()).len(), FEWER);
}

#[test]
fn searches_share_one_limit() {
    let images = |count| -> String { (0..count).map(|n| format!("<img src=/{n}>")).collect() };
    let copies = |count| -> String {
        let copy = |n| format!("<noscript><img src=/x{n}></noscript>");
        (0..count).map(copy).collect()
    };
    let figure = |count| format!("<figure>{}{}</figure>", images(count), copies(count));
    assert!(link_survives_after(&figure(100), &base()));
    // Every copy is compared with all the images before it.
    assert!(!link_survives_after(&figure(5_000), &base()));
}

#[test]
fn heavy_nested_dropped_tags_are_searched_within_the_limit() {
    // Each looks through everything up to the paragraph. When the work runs out, text is kept.
    let html = format!("{}{}<p>end", "<del>".repeat(450), "<br>".repeat(45_000));
    let html = format!("{html}{}", "</del>".repeat(450));
    assert_eq!(plain_text(&convert_quickly(&html, &base())), "end");
    let html = format!("{}<p>end", "<del><button>x</button>x</del>".repeat(FEWER));
    assert_eq!(plain_text(&convert_quickly(&html, &base())), "end");
}

#[test]
fn stored_links_are_limited() {
    let folder = "f".repeat(8_000);
    let base = Url::parse(&format!("https://example.com/{folder}/x")).unwrap();
    let links = |count| -> String { (0..count).map(|n| format!("<a href={n}></a>")).collect() };
    assert!(link_survives_after(&links(100), &base));
    assert!(!link_survives_after(&links(10_000), &base));
}

#[test]
fn heavy_long_international_host_names_are_limited() {
    let links = |host: &str| {
        let link = |n| format!("<a href=//{host}/{n}>x</a>");
        let html: String = (0..300).map(link).collect();
        let kind = quickly(|| kinds(&html)).remove(0);
        let BlockKind::Paragraph { text } = kind else {
            panic!("not a paragraph");
        };
        let is_link = |inline: &&Inline| matches!(inline, Inline::Link { .. });
        text.iter().filter(is_link).count()
    };
    assert_eq!(links("münchen.example"), 300);
    // Turning one into ASCII compares its letters with each other.
    let letters = ('\u{4e00}'..'\u{9fff}').step_by(7).take(950);
    let host: String = letters.collect();
    assert!(links(&host) < 150);
    assert!(links(&format!("\t/{host}")) < 150);
}

#[test]
fn a_long_link_is_not_copied_after_the_limit() {
    let long = "x".repeat(4_000_000);
    let html = format!(
        "<picture><source srcset=/{long}>{}",
        "<img>".repeat(MAX_TAGS - 10)
    );
    let blocks = convert_quickly(&html, &base());
    assert!((1..10).contains(&blocks.len()), "{}", blocks.len());
}

#[test]
fn a_long_link_around_paragraphs_is_not_copied_after_the_limit() {
    let long = "x".repeat(2_000_000);
    let html = format!("<a href=/{long}><div>{}", "<p>x".repeat(MAX_TAGS - 10));
    assert_eq!(convert_quickly(&html, &base()).len(), MAX_BLOCKS);
}

#[test]
fn heavy_an_article_has_a_limited_number_of_blocks() {
    let last = |blocks: &[Block]| blocks.last().unwrap().id as usize;
    let html = format!("{}<h2>end</h2>", "<p>x".repeat(MAX_BLOCKS - 1));
    let blocks = convert_html(&html, &base());
    assert_eq!(blocks.len(), MAX_BLOCKS);
    assert_eq!(last(&blocks), MAX_BLOCKS - 1);
    // What comes after is left out, even where it could still fit.
    let html = format!("<p>first<ul>{}</ul><p>end", "<li>x<hr>".repeat(MAX_BLOCKS));
    let blocks = convert_html(&html, &base());
    assert_eq!(blocks.len(), 2);
    let BlockKind::List { items, .. } = &blocks[1].kind else {
        panic!("not a list");
    };
    let inside = items.iter().map(Vec::len).sum::<usize>();
    assert!(
        (MAX_BLOCKS - 5..=MAX_BLOCKS - 2).contains(&inside),
        "{inside}"
    );
    // Containers that hold nothing do not count.
    let html = format!("{}<p>x", "<blockquote></blockquote>".repeat(MAX_BLOCKS + 1));
    assert_eq!(convert_html(&html, &base()).len(), 1);
}

/// Everything an article is made of: blocks, list items, rows, cells and pieces of text. Fails where
/// a list of them holds memory for more than it has.
fn parts(blocks: &Vec<Block>) -> usize {
    let inside = |block: &Block| match &block.kind {
        BlockKind::Paragraph { text }
        | BlockKind::Heading { text, .. }
        | BlockKind::Image { caption: text, .. } => inline_parts(text),
        BlockKind::List { items, .. } => count(items) + items.iter().map(parts).sum::<usize>(),
        BlockKind::Quote { blocks } => parts(blocks),
        BlockKind::Collapsible { summary, blocks } => inline_parts(summary) + parts(blocks),
        BlockKind::Table { rows } => {
            let cells = rows.iter().flatten().map(|cell| inline_parts(&cell.text));
            count(rows) + rows.iter().map(count).sum::<usize>() + cells.sum::<usize>()
        }
        _ => 0,
    };
    count(blocks) + blocks.iter().map(inside).sum::<usize>()
}

fn inline_parts(text: &Vec<Inline>) -> usize {
    let inside = |inline: &Inline| match inline {
        Inline::Strong(text)
        | Inline::Emphasis(text)
        | Inline::Sub(text)
        | Inline::Sup(text)
        | Inline::Link { text, .. } => inline_parts(text),
        Inline::Text(_) | Inline::Code(_) | Inline::LineBreak => 0,
    };
    count(text) + text.iter().map(inside).sum::<usize>()
}

fn count<T>(list: &Vec<T>) -> usize {
    assert_eq!(list.capacity(), list.len(), "spare room");
    list.len()
}

#[test]
fn heavy_an_article_has_a_limited_number_of_parts() {
    for (start, unit) in [
        ("", "<br>a"),
        ("", "<b>a</b>c"),
        ("", "<a href=x>a</a>b"),
        ("<sup><i>", "<b>a</b>c"),
        ("<h1>", "<br>a"),
        ("<details><summary>", "<br>a"),
        ("<figure><img src=x><figcaption>", "<br>a"),
        ("<figure><img src=x><b>", "<figcaption>a</figcaption>"),
        ("<table><tr>", "<td>a"),
        ("<table>", "<tr><td>a"),
    ] {
        let tags = unit.matches('<').count();
        let html = format!("{start}{}", unit.repeat((MAX_TAGS - 5) / tags));
        let blocks = convert_quickly(&html, &base());
        let parts = parts(&blocks);
        // What was read until then is kept, with the blocks around it.
        let expected = MAX_PARTS / 2..=MAX_PARTS + 5;
        assert!(expected.contains(&parts), "{start}{unit}: {parts}");
    }
}

#[test]
fn lists_hold_no_spare_room() {
    // Growing again after the item ended, joined captions, and code with nothing at its end.
    let grown = "<ul><li>a</li><p>b</p><p>c</p></ul><ul><p>d<p>e<p>f</ul>\
        <figure><img src=/x><figcaption>g</figcaption><figcaption>h</figcaption></figure>";
    assert!(parts(&convert_html(grown, &base())) > 15);
    let code = kinds(&format!("<pre>x{}</pre>", "\n".repeat(10_000))).remove(0);
    let BlockKind::Code { text, .. } = code else {
        panic!("not code");
    };
    assert_eq!(text.capacity(), 1);

    let html = "<ul><li>a<li>b<p>c</ul><blockquote><p>d<p>e<p>f</blockquote>\
        <table><tr><td>g<td>h<td>i<tr><td>j<tr><td>k</table>\
        <p>l <b>m <i>n</i></b> <a href=/x>o</a><details><summary>p <b>q</b></summary>r</details>";
    assert!(parts(&convert_html(html, &base())) > 30);
}

#[test]
fn a_very_long_article_is_kept_whole() {
    // Several times the parts of the longest real page found.
    let html = "<p>text <b>bold</b><br>and <a href=/x>link</a></p>".repeat(20_000) + "<p>end";
    let blocks = convert_quickly(&html, &base());
    assert!(parts(&blocks) > 100_000);
    assert_eq!(blocks.last().unwrap().kind, paragraph("end"));
}

#[test]
fn heavy_a_page_with_too_many_tags_is_refused_and_reduced_to_text() {
    for unit in ["<br>a", "<td>a", "<p>a", "<b>a</b> ", "</b>a<!---->"] {
        let html = unit.repeat(MAX_TAGS + 1);
        assert_eq!(parse_page(&html).err(), Some(ExtractError::TooLarge));
        let blocks = quickly(|| convert_html(&html, &base()));
        assert!(blocks.len() <= MAX_BLOCKS && parts(&blocks) <= MAX_PARTS);
        // Nothing is lost, and what stood apart still does.
        let text = plain_text(&blocks);
        assert_eq!(text.matches('a').count(), MAX_TAGS + 1, "{unit}");
        assert_eq!(text.contains("aa"), unit.starts_with("</b>"), "{unit}");
    }
    assert!(parse_page(&"<br>a".repeat(MAX_TAGS)).is_ok());
}

#[test]
fn a_page_with_too_many_attributes_is_refused_and_reduced_to_text() {
    let tags = |count: usize| "<br a b c d e f g h i=1 j='>'>x ".repeat(count / 10);
    for start in [
        "",
        // These hide what follows from a scan that does not know where it is.
        "<script><!--</script>",
        "<style><b a=\"</style>",
        "<title><!--</title>",
        "<svg><style></svg>",
        "<svg><![CDATA[<!--]]></svg>",
    ] {
        let html = format!("{start}{}end", tags(MAX_ATTRIBUTES + 10));
        assert_eq!(parse_page(&html).err(), Some(ExtractError::TooLarge));
        if start == "<svg><style></svg>" {
            // The way to plain text does not know SVG and looks for the end of the style.
            continue;
        }
        let text = quickly(|| text(&html));
        assert_eq!(text.matches('x').count(), MAX_ATTRIBUTES / 10 + 1);
        assert!(text.ends_with("end"), "{start}");
    }
    // HTML opens the `<b>` again in each paragraph, with its attributes.
    let html = format!("<p><b a b c d e f g>{}", "<p>x".repeat(MAX_ATTRIBUTES / 7));
    assert_eq!(parse_page(&html).err(), Some(ExtractError::TooLarge));

    assert!(parse_page(&tags(MAX_ATTRIBUTES)).is_ok());
    // The parser drops those of closing tags.
    let html = "</p a b c d e f g h i j>".repeat(MAX_ATTRIBUTES / 10 + 1);
    assert!(parse_page(&html).is_ok());
}

#[test]
fn one_link_around_many_paragraphs_stays_small() {
    let html = format!(
        "<a href=/{}><div>{}</div></a>",
        "x".repeat(20_000),
        "<p>x</p>".repeat(MANY)
    );
    let blocks = convert_quickly(&html, &base());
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
    quickly(|| parse_page(&html)).unwrap();
}

#[test]
fn text_beyond_the_block_nesting_limit_is_kept() {
    let html = format!("{}<p>deep <a href=/x>link</a></p>", "<div>".repeat(200));
    parse_page(&html).unwrap();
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
    "<noscript>",
    "</noscript>",
    "<object data=x>",
    "</object>",
    "<q>",
    "<s>",
    "</s>",
    "<x-p>",
    "</x-p>",
    "</q>",
    "<script type=math/tex>",
    "<button>",
    "</button>",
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
fn heavy_random_markup_never_panics_or_gives_other_links() {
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
