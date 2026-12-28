//! The sources that are made from a link: Bluesky, Mastodon, GitHub, Substack and Medium.

use feedstone_core::blocks::{BlockKind, plain_text};
use feedstone_core::fetch::Response;
use feedstone_core::sources::{
    ApplePodcasts, Bluesky, GitHub, Mastodon, Medium, ParsedFeed, Resolution, Source, Sources,
    Substack,
};
use url::Url;

fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

/// The address of the feed that a source makes from a link.
fn feed_of(source: &dyn Source, link: &str) -> Option<String> {
    source
        .resolve(&url(link))
        .map(|resolution| match resolution {
            Resolution::Feed(feed) => feed.into(),
            Resolution::Ask(_) => panic!("{link} asks"),
        })
}

fn resolves(source: &dyn Source, cases: &[(&str, &str)]) {
    for (link, feed) in cases {
        assert_eq!(feed_of(source, link).as_deref(), Some(*feed), "{link}");
    }
}

fn ignores(source: &dyn Source, links: &[&str]) {
    for link in links {
        assert_eq!(feed_of(source, link), None, "{link}");
    }
}

fn answer(from: &str, body: &str) -> Response {
    Response {
        final_url: url(from),
        status: 200,
        content_type: None,
        body: body.to_string(),
        etag: None,
        last_modified: None,
        retry_after: None,
    }
}

fn parse_from(source: &dyn Source, from: &str, body: &str) -> ParsedFeed {
    source.parse(&answer(from, body)).unwrap()
}

fn rss(channel: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"
            xmlns:content="http://purl.org/rss/1.0/modules/content/"
            ><channel><title>T</title>{channel}</channel></rss>"#
    )
}

fn title(feed: &ParsedFeed, item: usize) -> &str {
    let title = feed.items[item].metadata.title.as_ref();
    title.map_or("", |title| &title.value)
}

fn text(feed: &ParsedFeed, item: usize) -> String {
    plain_text(&feed.items[item].blocks)
}

// Links

#[test]
fn a_bluesky_profile_has_a_feed() {
    let feed = "https://bsky.app/profile/bsky.app/rss";
    resolves(
        &Bluesky,
        &[
            ("https://bsky.app/profile/bsky.app", feed),
            ("http://bsky.app/profile/bsky.app/?a=1#top", feed),
            ("https://bsky.app/profile/bsky.app/post/3n4xmoj7k2c26", feed),
            (
                "https://bsky.app/profile/did:plc:z72i7hdynmk6r22z27h6tvur",
                "https://bsky.app/profile/did:plc:z72i7hdynmk6r22z27h6tvur/rss",
            ),
        ],
    );
    ignores(
        &Bluesky,
        &[
            feed,
            "https://bsky.app/",
            "https://bsky.app/profile",
            "https://bsky.app/settings",
            // Made by this person, but not what they post.
            "https://bsky.app/profile/bsky.app/feed/whats-hot",
            "https://bsky.app/profile/bsky.app/lists/3k",
            "https://bsky.app.evil.example/profile/a",
            "https://evilbsky.app/profile/a",
        ],
    );
}

#[test]
fn a_mastodon_profile_or_tag_has_a_feed() {
    resolves(
        &Mastodon,
        &[
            ("https://any.example/@name", "https://any.example/@name.rss"),
            (
                "https://any.example/@name/?a=1#top",
                "https://any.example/@name.rss",
            ),
            (
                "https://any.example/@first.last-1",
                "https://any.example/@first.last-1.rss",
            ),
            // Whoever runs a server at home gives its scheme and port.
            (
                "http://any.example:3000/@name",
                "http://any.example:3000/@name.rss",
            ),
            (
                "https://any.example/tags/rust",
                "https://any.example/tags/rust.rss",
            ),
            // Only digits, but no post.
            (
                "https://any.example/tags/2024",
                "https://any.example/tags/2024.rss",
            ),
            (
                "https://any.example/tags/caf%C3%A9",
                "https://any.example/tags/caf%C3%A9.rss",
            ),
            // The feed of somebody from another server is there.
            (
                "https://any.example/@name@other.example",
                "https://other.example/@name.rss",
            ),
        ],
    );
    ignores(
        &Mastodon,
        &[
            "https://any.example/@name.rss",
            "https://any.example/tags/x.rss",
            "https://any.example/",
            "https://any.example/@",
            "https://any.example/@name/more",
            "https://any.example/@name/with_replies",
            "https://any.example/@name/1a",
            "https://any.example/@name/113/more",
            "https://any.example/users/name",
            "https://any.example/tags",
            "https://any.example/tags/rust/more",
            "https://any.example/about",
        ],
    );
}

#[test]
fn sites_with_other_profiles_are_not_mastodon() {
    ignores(
        &Mastodon,
        &[
            "https://youtube.com/@name",
            "https://www.youtube.com/@name",
            "https://m.youtube.com/@name",
            "https://substack.com/@name",
            "https://www.substack.com/@name",
            "https://medium.com/@name",
            "https://any.example/@name@www.youtube.com",
            "https://any.example/@name@www.youtube.com/113",
            "https://www.youtube.com./@name",
            "https://www.threads.com/@name",
            "https://www.threads.net/@name",
            "https://www.tiktok.com/@name",
        ],
    );
    // Only the whole name counts.
    resolves(
        &Mastodon,
        &[(
            "https://notyoutube.com/@name",
            "https://notyoutube.com/@name.rss",
        )],
    );
}

#[test]
fn a_hostile_profile_link_names_only_a_plain_host() {
    // The login is for the server in the link, and must not reach another.
    resolves(
        &Mastodon,
        &[(
            "https://u:p@any.example/@name@other.example",
            "https://other.example/@name.rss",
        )],
    );
    ignores(
        &Mastodon,
        &[
            "https://any.example/@name@",
            "https://any.example/@@other.example",
            "https://any.example/@@",
            "https://any.example/@name@localhost",
            "https://any.example/@name@127.0.0.1",
            "https://any.example/@name@2130706433",
            "https://any.example/@name@[::1]",
            "https://any.example/@name@other.example:8080",
            "https://any.example/@name@u:p@other.example",
            "https://any.example/@name@other.example%2Fpath",
            "https://any.example/@name@other.example%3Fa",
            "https://any.example/@name%2F..%2Fadmin",
            "https://any.example/@name%0D%0A",
            "https://any.example/@..",
            "https://any.example/@name@localhost.",
            "https://any.example/@name@other.example.",
            "https://any.example/@name@evil..example",
            "https://any.example/@name@.evil.example",
            "https://any.example/@name@127.0.0.1/113",
            "https://any.example/@name@u:p@other.example/113",
        ],
    );
}

#[test]
fn a_github_repository_has_a_feed_of_its_releases() {
    let feed = "https://github.com/rust-lang/rust/releases.atom";
    resolves(
        &GitHub,
        &[
            ("https://github.com/rust-lang/rust", feed),
            ("http://www.github.com/rust-lang/rust/?tab=readme#top", feed),
            ("https://github.com/rust-lang/rust.git", feed),
            ("https://github.com/rust-lang/rust/releases/tag/1", feed),
            ("https://github.com/rust-lang/rust/issues", feed),
            ("https://github.com/rust-lang/rust/releases", feed),
            ("https://github.com/rust-lang/rust/pull/1/files", feed),
            (
                "https://github.com/rust-lang/rust/blob/main/README.md",
                feed,
            ),
            (
                "https://github.com/vercel/next.js",
                "https://github.com/vercel/next.js/releases.atom",
            ),
        ],
    );
    ignores(
        &GitHub,
        &[
            feed,
            "https://github.com/o/r/commits/main.atom",
            "https://github.com/o/r/tags.atom",
            "https://github.com/",
            "https://github.com/rust-lang",
            "https://github.com/rust-lang.atom",
            "https://github.com/topics/rust",
            "https://github.com/settings/x",
            "https://github.com/orgs/rust-lang/repositories",
            "https://github.com/o/%3Cscript%3E",
            "https://github.com/%3Cscript%3E/r",
            "https://github.com/o/..git",
            "https://github.com/o/...git",
            "https://github.com.evil.example/a/b",
            "https://evilgithub.com/a/b",
            "https://gist.github.com/a/b",
        ],
    );
}

#[test]
fn a_substack_publication_has_a_feed() {
    let feed = "https://name.substack.com/feed";
    resolves(
        &Substack,
        &[
            ("https://name.substack.com", feed),
            ("http://name.substack.com/?utm_source=x", feed),
            ("https://name.substack.com/p/post", feed),
            // Only the path says that a link is a feed: anything else is a page, which is not asked.
            ("https://name.substack.com/p/post?format=amp", feed),
        ],
    );
    ignores(
        &Substack,
        &[
            feed,
            "https://name.substack.com/feed/",
            "https://api.substack.com/feed/podcast/1/private/a1b2c3.rss",
            "https://api.substack.com/x",
            "https://www.substack.com/",
            "https://support.substack.com/hc",
            "https://open.substack.com/",
            "https://open.substack.com/pub",
            "https://open.substack.com/x/name",
            "https://substack.com/@name",
            "https://evilsubstack.com",
            "https://name.substack.com.evil.example/",
            "https://a.b.substack.com/",
        ],
    );
}

#[test]
fn medium_has_feeds_for_people_tags_and_publications() {
    resolves(
        &Medium,
        &[
            ("https://medium.com/@ev", "https://medium.com/feed/@ev"),
            (
                "https://medium.com/@ev?format=json",
                "https://medium.com/feed/@ev",
            ),
            (
                "https://www.medium.com/@ev?source=x",
                "https://medium.com/feed/@ev",
            ),
            (
                "https://medium.com/@ev/post-1a2b",
                "https://medium.com/feed/@ev",
            ),
            (
                "https://medium.com/tag/rust",
                "https://medium.com/feed/tag/rust",
            ),
            (
                "https://medium.com/tag/rust/latest",
                "https://medium.com/feed/tag/rust",
            ),
            (
                "https://medium.com/some-publication/post-1a2b",
                "https://medium.com/feed/some-publication",
            ),
            ("https://ev.medium.com", "https://ev.medium.com/feed"),
            (
                "https://ev.medium.com/post-1a2b",
                "https://ev.medium.com/feed",
            ),
        ],
    );
    ignores(
        &Medium,
        &[
            "https://medium.com/feed/@ev",
            "https://medium.com/feed",
            // What a feed of Medium gives as its own address.
            "https://medium.com/@ev/feed",
            "https://ev.medium.com/feed",
            "https://medium.com/",
            "https://medium.com/tag",
            // A story by its number, and pages of the site itself.
            "https://medium.com/p/0126fa5c6ce8",
            "https://medium.com/m/signin",
            "https://medium.com/me/lists",
            "https://medium.com/search",
            "https://medium.com/plans",
            "https://medium.com/about/x",
            "https://medium.com/membership/x",
            "https://medium.com/new-story/x",
            "https://medium.com/tags/rust",
            "https://medium.com/u/1a2b",
            "https://help.medium.com/hc/en-us",
            "https://link.medium.com/a1b2c3",
            "https://evilmedium.com/@ev",
            "https://medium.com.evil.example/@ev",
        ],
    );
}

#[test]
fn a_mastodon_post_leads_to_the_profile() {
    let feed = "https://any.example/@name.rss";
    let other = "https://other.example/@name.rss";
    resolves(
        &Mastodon,
        &[
            ("https://any.example/@name/117824890129817707", feed),
            (
                "https://any.example/@name/117824890129817707/?a=1#top",
                feed,
            ),
            ("https://any.example/@name@other.example/113", other),
        ],
    );
}

#[test]
fn a_shared_substack_link_names_the_publication() {
    let feed = "https://name.substack.com/feed";
    resolves(
        &Substack,
        &[
            ("https://open.substack.com/pub/name", feed),
            // `r` tells who shared the link.
            (
                "https://open.substack.com/pub/name/p/post?r=1a2b&utm_source=x",
                feed,
            ),
            (
                "https://open.substack.com/pub/Name-1/",
                "https://name-1.substack.com/feed",
            ),
        ],
    );
    // The name becomes part of a host.
    ignores(
        &Substack,
        &[
            "https://open.substack.com/pub/evil.example%2F",
            "https://open.substack.com/pub/evil.example%23/p/a",
            "https://open.substack.com/pub/a.b/p/a",
            "https://open.substack.com/pub/a:1/p/a",
            "https://open.substack.com/pub/u@a/p/a",
            "https://open.substack.com/pub/u:p@evil.example/p/a",
            "https://open.substack.com/pub/%61/p/a",
            "https://open.substack.com/pub/caf%C3%A9/p/a",
            "https://open.substack.com/pub/api/p/a",
            "https://open.substack.com/pub/WWW/p/a",
            "https://open.substack.com/pub/open/p/a",
        ],
    );
}

#[test]
fn an_address_that_may_be_a_file_or_a_feed_stays() {
    ignores(
        &GitHub,
        &[
            "https://github.com/p0deje/Maccy/raw/master/appcast.xml",
            "https://github.com/o/r/raw/main/feed",
            "https://github.com/o/r/releases/download/v1/latest.rss",
            "https://github.com/o/r/releases/download/v1/feed",
            "https://github.com/o/r/releases/latest/download/appcast.xml",
            "https://github.com/o/r/releases/latest/download/feed",
            "https://github.com/o/r/archive/refs/tags/v1.zip",
            "https://github.com/o/r/zipball/v1",
            "https://github.com/o/r/tarball/v1",
            "https://github.com/o/r/files/1/a.txt",
            "https://github.com/o/r/assets/1/a",
            "https://github.com/o/r/blob/main/feed?raw=true",
            "https://github.com/o/r/commit/1a2b.patch",
            "https://github.com/o/r/pull/1.diff",
            "https://github.com/o/r/actions/runs/1/artifacts/2",
            // Whatever GitHub adds later.
            "https://github.com/o/r/unknown/feed",
            "https://github.com/o/r/releases/unknown/feed",
            "https://github.com/o/r/blob/main/feed.JSON",
        ],
    );
    // The name of a project may look like that of a file.
    resolves(
        &GitHub,
        &[
            (
                "https://github.com/o/data.json",
                "https://github.com/o/data.json/releases.atom",
            ),
            (
                "https://github.com/o/r/releases/latest",
                "https://github.com/o/r/releases.atom",
            ),
        ],
    );
    ignores(
        &Mastodon,
        &[
            "https://any.example/@name.atom",
            "https://any.example/@name.json",
            "https://any.example/@name.RSS",
            "https://any.example/@name?format=rss",
            "https://any.example/tags/rust.atom",
            "https://any.example/tags/rust.json",
            "https://any.example/tags/rust.xml",
            "https://any.example/tags/rust?format=rss",
            "https://any.example/tags/rust/?feed=rss2",
        ],
    );
    ignores(&Substack, &["https://name.substack.com/sitemap.xml"]);
    ignores(&Medium, &["https://ev.medium.com/feed.xml"]);
}

/// A login, a port or a token is for the address in the link, and must not get into another.
#[test]
fn a_known_site_gets_no_login_port_or_query() {
    resolves(
        &Bluesky,
        &[(
            "https://u:p@bsky.app:444/profile/a.example?token=S",
            "https://bsky.app/profile/a.example/rss",
        )],
    );
    resolves(
        &GitHub,
        &[(
            "https://u:p@github.com:444/o/r?token=S",
            "https://github.com/o/r/releases.atom",
        )],
    );
    resolves(
        &Substack,
        &[
            (
                "https://u:p@name.substack.com:444/p/a?token=S",
                "https://name.substack.com/feed",
            ),
            (
                "https://u:p@open.substack.com:444/pub/name?token=S",
                "https://name.substack.com/feed",
            ),
        ],
    );
    resolves(
        &Medium,
        &[
            (
                "https://u:p@medium.com:444/@ev?token=S",
                "https://medium.com/feed/@ev",
            ),
            (
                "https://u:p@ev.medium.com:444/?token=S",
                "https://ev.medium.com/feed",
            ),
        ],
    );
    // Its own server may ask for the login.
    resolves(
        &Mastodon,
        &[(
            "https://u:p@any.example/@name?token=S",
            "https://u:p@any.example/@name.rss",
        )],
    );
}

#[test]
fn pages_of_github_itself_stay() {
    for page in [
        "about",
        "apps",
        "collections",
        "customer-stories",
        "enterprise",
        "features",
        "login",
        "marketplace",
        "notifications",
        "organizations",
        "orgs",
        "resources",
        "search",
        "settings",
        "solutions",
        "sponsors",
        "topics",
        "trending",
        "users",
    ] {
        ignores(&GitHub, &[&format!("https://github.com/{page}/x")]);
    }
}

#[test]
fn each_built_in_source_gets_its_links() {
    let sources = Sources::built_in();
    for (link, id) in [
        ("https://bsky.app/profile/bsky.app", "bluesky"),
        ("https://any.example/@name", "mastodon"),
        ("https://mastodon.social/tags/rust", "mastodon"),
        ("https://github.com/rust-lang/rust", "github"),
        ("https://name.substack.com/p/post", "substack"),
        ("https://medium.com/@ev", "medium"),
        ("https://ev.medium.com/", "medium"),
        ("https://open.substack.com/pub/name/p/post", "substack"),
        ("https://any.example/@name/113", "mastodon"),
    ] {
        let (source, resolution) = sources.resolve(&url(link)).unwrap();
        assert_eq!(source.id(), id, "{link}");
        let Resolution::Feed(feed) = resolution else {
            panic!("{link} asks");
        };
        assert_eq!(sources.of(&feed).id(), id, "{feed}");
        // It is a feed now, so pasting it again changes nothing.
        let (source, resolution) = sources.resolve(&feed).unwrap();
        assert_eq!(source.id(), "feed", "{feed}");
        assert!(matches!(resolution, Resolution::Feed(same) if same == feed));
    }
}

#[test]
fn other_links_stay_ordinary() {
    let sources = Sources::built_in();
    for link in [
        "https://substack.com/@name",
        "https://youtube.com/@name",
        "https://www.youtube.com/@name",
        "https://m.youtube.com/@name",
        "https://github.com/rust-lang",
        "https://github.com.evil.example/a/b",
        "https://evilsubstack.com/",
        "https://api.substack.com/feed/podcast/1/private/a1b2c3.rss",
        "https://github.com/o/r/commits/main.atom",
        "https://medium.com/feed/@ev",
    ] {
        let (source, resolution) = sources.resolve(&url(link)).unwrap();
        assert_eq!(source.id(), "feed", "{link}");
        assert!(matches!(resolution, Resolution::Feed(feed) if feed == url(link)));
    }
}

// Answers

#[test]
fn a_bluesky_post_is_plain_text() {
    let body = rss(r#"<item>
        <link>https://bsky.app/profile/a.example/post/1</link>
        <description>One &lt;b&gt;line&lt;/b&gt;&#xA;Tom &amp; R&amp;amp;D &lt;3&#xA;&#xA;&lt;script&gt;alert(1)&lt;/script&gt;&lt;img src=x onerror=alert(1)&gt;</description>
        <pubDate>18 Dec 2026 18:27 +0000</pubDate>
        <guid isPermaLink="false">at://did:plc:x/app.bsky.feed.post/1</guid>
        </item>"#);
    let feed = parse_from(&Bluesky, "https://bsky.app/profile/did:plc:x/rss", &body);
    let item = &feed.items[0];
    assert_eq!(
        text(&feed, 0),
        "One <b>line</b>\nTom & R&amp;D <3\n<script>alert(1)</script><img src=x onerror=alert(1)>"
    );
    let is_paragraph = |block: &_| matches!(block, BlockKind::Paragraph { .. });
    assert_eq!(item.blocks.len(), 2);
    assert!(item.blocks.iter().all(|block| is_paragraph(&block.kind)));
    assert_eq!(item.key, "at://did:plc:x/app.bsky.feed.post/1");
    assert_eq!(
        item.link,
        Some(url("https://bsky.app/profile/a.example/post/1"))
    );
    assert_eq!(item.metadata.title, None);
    assert!(!item.is_excerpt);
    let published = item.metadata.published.as_ref().unwrap().value;
    assert_eq!(published.at, "2026-12-18T18:27:00Z".parse().unwrap());
    assert!(published.exact);
}

#[test]
fn a_bluesky_post_is_whole_whatever_its_end() {
    let ends = ["Wait for it…", "Wait for it...", "Read more", "[…]", ""];
    let post = |text| format!("<item><description>{text}</description><guid>{text}1</guid></item>");
    let body = rss(&ends.map(post).concat());
    let feed = parse_from(&Bluesky, "https://bsky.app/profile/x/rss", &body);
    assert!(feed.no_pages);
    for (n, end) in ends.iter().enumerate() {
        assert!(!feed.items[n].is_excerpt, "{end}");
        // It is the post itself.
        assert_eq!(feed.items[n].metadata.description, None, "{end}");
        assert_eq!(text(&feed, n), *end);
    }
}

#[test]
fn a_bluesky_feed_in_another_shape_is_still_safe() {
    let hostile = "<script>alert(1)</script>Hi";
    for description in [
        format!("<description><![CDATA[{hostile}]]></description>"),
        r#"<description lang="en">&#60;script>alert(1)&#60;/script>Hi</description>"#.to_string(),
    ] {
        let body = rss(&format!("<item>{description}<guid>1</guid></item>"));
        let feed = parse_from(&Bluesky, "https://bsky.app/profile/x/rss", &body);
        assert!(text(&feed, 0).contains("Hi"), "{description}");
    }
    // Cut in the middle of a post.
    let body = rss("<item><description>a &lt;b").replace("</channel></rss>", "");
    let _ = Bluesky.parse(&answer("https://bsky.app/profile/x/rss", &body));
}

#[test]
fn a_mastodon_post_keeps_its_text_and_tags() {
    let body = rss(r#"<item>
        <guid isPermaLink="true">https://any.example/@name/1</guid>
        <link>https://any.example/@name/1</link>
        <pubDate>Mon, 21 Dec 2026 14:59:04 +0000</pubDate>
        <description>&lt;p&gt;Hi &lt;a href="https://any.example/tags/Rust"&gt;#Rust&lt;/a&gt;&lt;img src=x onerror=alert(1)&gt;&lt;/p&gt;&lt;p&gt;Two&lt;/p&gt;</description>
        <category>rust</category>
        </item>"#);
    let feed = parse_from(&Mastodon, "https://any.example/@name.rss", &body);
    assert_eq!(title(&feed, 0), "");
    assert!(text(&feed, 0).starts_with("Hi #Rust"));
    assert!(text(&feed, 0).ends_with("Two"));
    assert!(!text(&feed, 0).contains("onerror"));
    assert_eq!(feed.items[0].raw_tags, ["rust"]);
    assert!(!feed.no_pages);
}

/// The releases of a repository, with these titles.
fn releases(titles: &[&str]) -> String {
    let entries = titles.iter().enumerate().map(|(n, title)| {
        format!(
            r#"<entry><id>tag:github.com,2008:Repository/1/{n}</id>
            <updated>2026-12-25T00:44:14Z</updated>
            <link rel="alternate" type="text/html" href="https://github.com/rust-lang/rust/releases/tag/{n}"/>
            <title>{title}</title>
            <content type="html">&lt;h2&gt;Language&lt;/h2&gt;&lt;p&gt;New.&lt;/p&gt;</content>
            <author><name>rustbot</name></author></entry>"#
        )
    });
    let entries: String = entries.collect();
    format!(
        r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>Release notes from rust</title>{entries}</feed>"#
    )
}

#[test]
fn a_github_release_names_its_project() {
    let from = "https://github.com/rust-lang/rust/releases.atom";
    let cases = [
        ("1.101.0", "rust 1.101.0"),
        ("Rust 1.101.0", "Rust 1.101.0"),
        ("rust-v1.101.0", "rust-v1.101.0"),
        // Part of another word is not the name.
        ("Trust 1.0", "rust Trust 1.0"),
        ("Trust and rust 1.0", "Trust and rust 1.0"),
        ("Rusté 1.0", "rust Rusté 1.0"),
        (
            "&lt;script&gt;alert(1)&lt;/script&gt;",
            "rust <script>alert(1)</script>",
        ),
        ("", ""),
    ];
    let feed = parse_from(&GitHub, from, &releases(&cases.map(|(title, _)| title)));
    assert_eq!(feed.title, "Release notes from rust");
    for (n, (_, expected)) in cases.iter().enumerate() {
        assert_eq!(title(&feed, n), *expected);
    }
}

#[test]
fn a_long_release_title_stays_within_the_limit() {
    let long = "é".repeat(2_000);
    let from = "https://github.com/rust-lang/rust/releases.atom";
    let feed = parse_from(&GitHub, from, &releases(&[&long]));
    assert!(title(&feed, 0).starts_with("rust é"));
    assert_eq!(title(&feed, 0).chars().count(), 500);
}

#[test]
fn only_the_address_that_answered_names_the_project() {
    // The repository has another name now.
    let new = "https://github.com/rust-lang/new/releases.atom";
    let feed = parse_from(&GitHub, new, &releases(&["1.0"]));
    assert_eq!(title(&feed, 0), "new 1.0");
    let other = "https://other.example/rust-lang/rust/releases.atom";
    let feed = parse_from(&GitHub, other, &releases(&["1.0"]));
    assert_eq!(title(&feed, 0), "1.0");
}

#[test]
fn substack_and_medium_pages_are_never_fetched() {
    // Whatever the feed says about who made it.
    let body = rss("<item><guid>1</guid><title>A</title></item>");
    let sources = Sources::built_in();
    for link in [
        "https://name.substack.com/feed",
        "https://api.substack.com/feed/podcast/1/private/a1b2c3.rss",
        "https://medium.com/feed/@ev",
        "https://ev.medium.com/feed",
        "https://medium.com/@ev/feed",
    ] {
        let feed = parse_from(sources.of(&url(link)), link, &body);
        assert!(feed.no_pages, "{link}");
    }
    for link in [
        "https://evilsubstack.com/feed",
        "https://medium.com.evil.example/feed",
        "https://github.com/o/r/releases.atom",
        "https://any.example/@name.rss",
    ] {
        let feed = parse_from(sources.of(&url(link)), link, &body);
        assert!(!feed.no_pages, "{link}");
    }
}

#[test]
fn a_cut_substack_post_is_an_excerpt() {
    let words = "A sentence of the post with some words. ".repeat(40);
    let post = |end: &str| {
        format!(
            "<item><title><![CDATA[A <script>alert(1)</script>]]></title>
            <description><![CDATA[About it]]></description>
            <content:encoded><![CDATA[<p>{words}</p>{end}]]></content:encoded></item>"
        )
    };
    let more = r#"<p><a href="https://name.substack.com/p/a">Read more</a></p>"#;
    let body = rss(&(post(more) + &post("")));
    let feed = parse_from(&Substack, "https://name.substack.com/feed", &body);
    assert!(feed.items[0].is_excerpt);
    assert!(!feed.items[1].is_excerpt);
    assert_eq!(title(&feed, 0), "A <script>alert(1)</script>");
}

#[test]
fn a_medium_story_for_members_is_an_excerpt() {
    let body = rss(r#"<item><title><![CDATA[A]]></title><description><![CDATA[
        <div class="medium-feed-item"><p class="medium-feed-snippet">The start of it</p>
        <p class="medium-feed-link"><a href="https://medium.com/@ev/a-1a2b">Continue reading on Medium »</a></p>
        </div>]]></description><guid isPermaLink="false">https://medium.com/p/1a2b</guid></item>"#);
    let feed = parse_from(&Medium, "https://medium.com/feed/tag/rust", &body);
    assert!(feed.items[0].is_excerpt);
}

/// On these the icon of the site is that of the service, and not that of who writes there.
#[test]
fn many_people_share_the_hosts_of_a_service() {
    let sources = Sources::built_in();
    for (feed, is_shared) in [
        ("https://ana.substack.com/feed", true),
        ("https://medium.com/feed/@ana", true),
        ("https://ana.medium.com/feed", true),
        ("https://social.example/@ana.rss", true),
        ("https://bsky.app/profile/ana.example/rss", true),
        ("https://github.com/ana/tool/releases.atom", false),
        ("https://rss.arxiv.org/rss/cs.AI", false),
        ("https://news.ycombinator.com/rss", false),
        ("https://hnrss.org/frontpage", false),
        ("https://site.example/feed", false),
    ] {
        assert_eq!(sources.of(&url(feed)).is_shared(), is_shared, "{feed}");
    }
    assert!(!ApplePodcasts.is_shared());
}
