//! Finds the icon of a site, and the picture that a page names. Both take what a stranger wrote, so
//! the addresses may lead anywhere: only the public `Fetcher` may ask them.

use dom_smoothie::dom_query::NodeRef;
use url::Url;

use crate::extract::metadata::{feed_link, named_picture, without_login};
use crate::extract::{link_base, parse_page};

/// Large enough for a screen with small pixels.
const LARGE: u32 = 64;
/// What an `apple-touch-icon` has that does not say its size.
const TOUCH: u32 = 180;
/// More would only be tried when these cannot be read.
const MAX_LINKED: usize = 2;
const USUAL: [&str; 2] = ["/apple-touch-icon.png", "/favicon.ico"];

/// What to try on a site, the best first, at most 4: the icons that the page links, then the usual
/// addresses. The best is the smallest of those that are large enough, or else the largest. Of two with the
/// same size it is the one that browsers show. `url` is the page's address.
pub(crate) fn icon_links(html: &str, url: &Url) -> Vec<Url> {
    let mut icons = Vec::new();
    if let Ok(doc) = parse_page(html) {
        let base = link_base(&doc, url);
        let links = doc.select("link[rel][href]");
        let mut linked: Vec<_> = links
            .nodes()
            .iter()
            .filter_map(|link| Some((size(link)?, link)))
            .collect();
        linked.sort_by_key(|((side, is_touch), _)| match *side {
            large @ LARGE.. => (false, large, *is_touch),
            small => (true, u32::MAX - small, *is_touch),
        });
        let addresses = linked
            .iter()
            .filter_map(|(_, link)| feed_link(&base, &link.attr_or("href", "")))
            .filter(|link| !link.path().to_ascii_lowercase().ends_with(".svg"));
        for address in addresses {
            if !icons.contains(&address) {
                icons.push(address);
            }
            if icons.len() == MAX_LINKED {
                break;
            }
        }
    }
    for path in USUAL {
        let usual = feed_link(url, path);
        icons.extend(usual.filter(|usual| !icons.contains(usual)));
    }
    icons
}

/// The shorter side that a link to an icon declares, 0 if it does not say, and whether it is for telephones.
/// `None` for other links, and for SVG, which is never read.
fn size(link: &NodeRef) -> Option<(u32, bool)> {
    let rel = link.attr_or("rel", "").to_ascii_lowercase();
    let has = |name: &str| rel.split_ascii_whitespace().any(|word| word == name);
    let is_touch = has("apple-touch-icon") || has("apple-touch-icon-precomposed");
    let kind = link.attr_or("type", "").to_ascii_lowercase();
    if !(is_touch || has("icon")) || kind.contains("svg") {
        return None;
    }
    let sizes = link.attr_or("sizes", "").to_ascii_lowercase();
    let declared = sizes
        .split_ascii_whitespace()
        .filter_map(|size| {
            let (width, height) = size.split_once('x')?;
            Some(width.parse::<u32>().ok()?.min(height.parse().ok()?))
        })
        .max();
    let side = declared.unwrap_or(if is_touch { TOUCH } else { 0 });
    Some((side, is_touch))
}

/// The picture that a page names for links to it. The page may end after its head.
pub(crate) fn picture_in_head(html: &str, url: &Url) -> Option<Url> {
    named_picture(&parse_page(html).ok()?, url).map(without_login)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cpu_time::ThreadTime;

    use super::*;

    const USUAL: [&str; 2] = [
        "https://a.example/apple-touch-icon.png",
        "https://a.example/favicon.ico",
    ];

    fn page() -> Url {
        Url::parse("https://a.example/news/").unwrap()
    }

    /// The icons of a page with this head.
    fn icons(head: &str) -> Vec<String> {
        let html = format!("<!doctype html><html><head>{head}</head><body>Hello</body></html>");
        let links = icon_links(&html, &page());
        links.into_iter().map(String::from).collect()
    }

    /// Those that the page itself links.
    fn linked(head: &str) -> Vec<String> {
        let mut links = icons(head);
        links.retain(|link| !USUAL.contains(&link.as_str()));
        links
    }

    fn picture(head: &str) -> Option<String> {
        picture_in_head(&format!("<head>{head}</head>"), &page()).map(String::from)
    }

    #[test]
    fn a_page_without_icons_gives_the_two_usual_addresses() {
        assert_eq!(icons(""), USUAL);
        assert_eq!(icons("<link rel=stylesheet href=/a.css>"), USUAL);
        // Nested too deeply to be parsed.
        assert_eq!(icons(&"<b>".repeat(100_000)), USUAL);
    }

    #[test]
    fn the_smallest_icon_that_is_large_enough_comes_first() {
        let head = "<link rel=icon sizes=32x32 href=/32.png>
            <link rel=icon sizes=512x512 href=/512.png>
            <link rel=icon sizes=96x96 href=/96.png>
            <link rel=icon sizes=64x64 href=/64.png>";
        let expected = ["https://a.example/64.png", "https://a.example/96.png"];
        assert_eq!(icons(head), [&expected[..], &USUAL].concat());
    }

    #[test]
    fn without_a_large_one_the_largest_comes_first() {
        let head = "<link rel=icon href=/unknown.png>
            <link rel=icon sizes=16x16 href=/16.png>
            <link rel=icon sizes=48x48 href=/48.png>";
        let expected = ["https://a.example/48.png", "https://a.example/16.png"];
        assert_eq!(linked(head), expected);
    }

    /// Few say their size, and nearly all have 180 pixels.
    #[test]
    fn an_icon_for_telephones_counts_as_large() {
        for rel in ["apple-touch-icon", "Apple-Touch-Icon-Precomposed"] {
            let head = format!(
                "<link rel='shortcut icon' sizes=32x32 href=/32.png><link rel={rel} href=/t.png>"
            );
            assert_eq!(linked(&head)[0], "https://a.example/t.png");
        }
        let head = "<link rel=apple-touch-icon sizes=57x57 href=/57.png>
            <link rel=icon sizes=192x192 href=/192.png>";
        assert_eq!(linked(head)[0], "https://a.example/192.png");
    }

    /// Some sites keep the example of a program for telephones, which nobody sees in a browser.
    #[test]
    fn of_two_with_the_same_size_the_one_for_browsers_comes_first() {
        let head = "<link rel=apple-touch-icon sizes=192x192 href=/touch.png>
            <link rel=icon sizes=192x192 href=/browser.png>";
        let expected = [
            "https://a.example/browser.png",
            "https://a.example/touch.png",
        ];
        assert_eq!(linked(head), expected);
    }

    #[test]
    fn sizes_may_have_several_values_or_nonsense() {
        let first = |sizes: &str| {
            let head = format!(
                "<link rel=icon sizes=40x40 href=/40.png><link rel=icon sizes='{sizes}' href=/a.png>"
            );
            linked(&head)[0] == "https://a.example/a.png"
        };
        for larger in [
            "16x16 48x48",
            "48X48",
            " 48x48\n",
            "nonsense 48x48",
            "200x100",
        ] {
            assert!(first(larger), "{larger}");
        }
        for unknown in [
            "",
            "any",
            "x",
            "48",
            "48x",
            "-48x-48",
            "0x0",
            "99999999999x99999999999",
            "48x48x48",
            "200x20",
            "4８x48",
        ] {
            assert!(!first(unknown), "{unknown}");
        }
    }

    #[test]
    fn links_may_be_relative_and_follow_the_base_of_the_page() {
        assert_eq!(
            linked("<link rel=icon href=i.png>")[0],
            "https://a.example/news/i.png"
        );
        let head = "<base href='https://cdn.example/x/'><link rel=icon href=i.png>";
        assert_eq!(
            icons(head),
            ["https://cdn.example/x/i.png", USUAL[0], USUAL[1]]
        );
        for base in ["file:///etc/", "javascript:alert(1)", "data:text/html,x"] {
            let head = format!("<base href='{base}'><link rel=icon href=i.png>");
            assert_eq!(linked(&head)[0], "https://a.example/news/i.png", "{base}");
        }
    }

    #[test]
    fn what_cannot_be_shown_is_left_out() {
        for link in [
            "rel=mask-icon href=/a.png",
            "rel=icon type=image/svg+xml href=/a",
            "rel=icon type='Image/SVG+XML; charset=utf-8' href=/a",
            "rel=icon href=/a.svg",
            "rel=icon href='/a.SVG?v=2'",
            "rel=icon href='data:image/png;base64,AAAA'",
            "rel=icon href='javascript:alert(1)'",
            "rel=icon href='file:///etc/passwd'",
            "rel=icon href=''",
            "rel=icon",
            "rel=iconic href=/a.png",
        ] {
            assert_eq!(icons(&format!("<link {link}>")), USUAL, "{link}");
        }
        // They take no place from others.
        let many = "<link rel=icon sizes=64x64 href=/a.svg>".repeat(10);
        let head = format!("{many}<link rel=icon sizes=16x16 href=/16.png>");
        assert_eq!(linked(&head), ["https://a.example/16.png"]);
    }

    #[test]
    fn no_address_is_tried_twice_and_never_more_than_four() {
        let head = "<link rel=icon href=/favicon.ico><link rel=icon href=/favicon.ico>";
        assert_eq!(icons(head), [USUAL[1], USUAL[0]]);
        let same = "<link rel=icon sizes=64x64 href=/a.png>".repeat(3);
        let head = format!("{same}<link rel=icon sizes=32x32 href=/b.png>");
        assert_eq!(
            linked(&head),
            ["https://a.example/a.png", "https://a.example/b.png"]
        );
        let many: String = (0..100)
            .map(|n| format!("<link rel=icon sizes=64x64 href=https://{n}.example/a.png>"))
            .collect();
        assert_eq!(icons(&many).len(), 4);
    }

    /// Neither that of the user, from a private feed, nor one that a page made up.
    #[test]
    fn no_address_has_a_login() {
        let own = Url::parse("https://bob:hunter2@a.example/").unwrap();
        let html = "<link rel=icon href=/a.png><link rel=icon href=https://x:y@b.example/b.png>
            <meta property=og:image content=/c.png>";
        let picture = picture_in_head(html, &own);
        let links = icon_links(html, &own);
        assert_eq!(links.len(), 4);
        for link in links.iter().chain(&picture) {
            assert!(
                link.username().is_empty() && link.password().is_none(),
                "{link}"
            );
        }
        assert_eq!(picture.unwrap().as_str(), "https://a.example/c.png");
    }

    #[test]
    fn many_links_cost_no_time() {
        let links: String = (0..40_000)
            .map(|n| format!("<link rel=icon sizes={n}x{n} href=https://{n}.example/a.png>"))
            .collect();
        let html = format!("<head>{links}</head>");
        let parsed = ThreadTime::now();
        parse_page(&html).unwrap();
        let parsed = parsed.elapsed();
        let start = ThreadTime::now();
        assert_eq!(icon_links(&html, &page())[0].host_str(), Some("64.example"));
        let took = start.elapsed();
        // It parses too, and a busy computer can take twice as long for the same. Comparing each link with
        // all others would take ten times as long.
        assert!(
            took < parsed * 4 + Duration::from_millis(500),
            "{took:?}, {parsed:?} to parse"
        );
    }

    #[test]
    fn a_picture_is_named_in_several_ways() {
        for (head, expected) in [
            (
                "<meta property=og:image content=https://b.example/p.jpg>",
                "https://b.example/p.jpg",
            ),
            (
                "<meta property=og:image:url content=/p.jpg>",
                "https://a.example/p.jpg",
            ),
            (
                "<meta name=twitter:image content=p.jpg>",
                "https://a.example/news/p.jpg",
            ),
            (
                "<meta property=twitter:image content=//b.example/p.jpg>",
                "https://b.example/p.jpg",
            ),
            // What is meant for all comes before what is meant for one network.
            (
                "<meta name=twitter:image content=/t.jpg><meta property=og:image content=/o.jpg>",
                "https://a.example/o.jpg",
            ),
            // Empty ones, and those that are no address of a file, are passed over.
            (
                "<meta property=og:image content=''><meta property=og:image content=' '>
                <meta property=og:image content='data:image/png;base64,AAAA'>
                <meta property=og:image content='javascript:alert(1)'>
                <meta name=twitter:image content=/t.jpg>",
                "https://a.example/t.jpg",
            ),
        ] {
            assert_eq!(picture(head).as_deref(), Some(expected), "{head}");
        }
    }

    #[test]
    fn a_page_without_a_picture_gives_none() {
        for head in [
            "",
            "<meta property=og:title content=/p.jpg>",
            "<meta property=og:image>",
            "<!-- <meta property=og:image content=/p.jpg> -->",
            "<script>'<meta property=og:image content=/p.jpg>'</script>",
        ] {
            assert_eq!(picture(head), None, "{head}");
        }
        assert_eq!(picture(&"<b>".repeat(100_000)), None);
    }

    #[test]
    fn a_head_that_was_cut_off_still_gives_its_picture() {
        let html = "<html><head><meta property=og:image content=/p.jpg><script>var a = '";
        assert!(picture_in_head(html, &page()).is_some());
        let html = "<html><head><meta property=og:image content=/p.jpg><meta property='og:im";
        assert!(picture_in_head(html, &page()).is_some());
    }
}
