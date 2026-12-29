//! The source contract and the feed source, with friendly and hostile feeds.

use std::time::{Duration, Instant};

use cpu_time::ThreadTime;
use feedstone_core::blocks::{Block, BlockKind, Inline, plain_text};
use feedstone_core::extract::metadata::{ArticleDate, Origin, Sourced};
use feedstone_core::extract::tags::clean_tags;
use feedstone_core::fetch::Response;
use feedstone_core::sources::{
    CONTRACT_VERSION, FeedSource, ParsedFeed, ParsedItem, Resolution, Source, SourceError, discover,
};
use url::Url;

const FEED: &str = "https://site.example/blog/feed";

fn url(link: &str) -> Url {
    Url::parse(link).unwrap()
}

fn response(body: &str) -> Response {
    Response {
        final_url: url(FEED),
        status: 200,
        content_type: None,
        body: body.to_string(),
        etag: None,
        last_modified: None,
        retry_after: None,
    }
}

fn parse(body: &str) -> Result<ParsedFeed, SourceError> {
    FeedSource.parse(&response(body))
}

/// An RSS feed with this inside its channel.
fn rss(inside: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><rss version="2.0"
            xmlns:content="http://purl.org/rss/1.0/modules/content/"
            xmlns:itunes="http://www.itunes.com/dtds/podcast-1.0.dtd"
            xmlns:media="http://search.yahoo.com/mrss/"
            ><channel><title>T</title>{inside}</channel></rss>"#
    )
}

fn atom(inside: &str) -> String {
    format!(r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>T</title>{inside}</feed>"#)
}

fn json(items: &str) -> String {
    format!(r#"{{"version": "https://jsonfeed.org/version/1", "title": "T", "items": [{items}]}}"#)
}

fn only(body: &str) -> ParsedItem {
    let mut items = parse(body).unwrap().items;
    assert_eq!(items.len(), 1);
    items.remove(0)
}

fn rss_item(inside: &str) -> ParsedItem {
    only(&rss(&format!("<item>{inside}</item>")))
}

/// The address of the image that an item starts with.
fn first_image(item: &ParsedItem) -> &Url {
    let BlockKind::Image { src, .. } = &item.blocks[0].kind else {
        panic!("{:?}", item.blocks);
    };
    src
}

fn from_feed<T>(value: T) -> Option<Sourced<T>> {
    let origin = Origin::Feed;
    Some(Sourced { value, origin })
}

fn text(value: &str) -> Option<Sourced<String>> {
    from_feed(value.to_string())
}

fn names(list: &[&str]) -> Option<Sourced<Vec<String>>> {
    from_feed(list.iter().map(|name| name.to_string()).collect())
}

fn date(at: &str, exact: bool) -> Option<Sourced<ArticleDate>> {
    let at = at.parse().unwrap();
    from_feed(ArticleDate { at, exact })
}

fn paragraph(id: u32, text: &str) -> Block {
    let text = vec![Inline::Text(text.to_string())];
    let kind = BlockKind::Paragraph { text };
    Block { id, kind }
}

/// Runs work that a hostile feed must not make slow. The limit is one of processor time, because other
/// programs may keep the computer busy.
fn quickly<T>(work: impl FnOnce() -> T) -> T {
    let start = ThreadTime::now();
    let result = work();
    let taken = start.elapsed();
    assert!(taken < Duration::from_secs(5), "{taken:?}");
    result
}

// The contract

#[test]
fn the_feed_source_plans_one_limited_request() {
    let source: &dyn Source = &FeedSource;
    assert_eq!(CONTRACT_VERSION, 3);
    assert_eq!(source.id(), "feed");
    for link in ["http://site.example/", FEED] {
        let resolution = source.resolve(&url(link));
        assert!(matches!(resolution, Some(Resolution::Feed(feed)) if feed == url(link)));
    }
    assert!(source.resolve(&url("file:///etc/passwd")).is_none());
    assert!(source.resolve(&url("mailto:a@site.example")).is_none());

    let plan = source.plan(&url(FEED));
    assert_eq!(plan.url, url(FEED));
    assert_eq!(plan.max_bytes, 30_000_000);
}

// The three formats

#[test]
fn reads_rss() {
    let feed = parse(include_str!("feeds/rss.xml")).unwrap();
    assert_eq!(feed.title, "Faro & Mar");
    assert_eq!(feed.site, Some(url("https://faro.example/")));
    assert_eq!(feed.items.len(), 2);

    let item = &feed.items[0];
    let data = &item.metadata;
    assert_eq!(item.key, "faro-1");
    let link = url("https://faro.example/2026/faro?utm_source=rss");
    assert_eq!(item.link, Some(link));
    assert_eq!(data.title, text("El faro vuelve a encenderse"));
    assert_eq!(data.authors, names(&["Lucía Gómez", "Iván Paz"]));
    assert_eq!(data.published, date("2026-12-27T13:00:00Z", true));
    // `feed-rs` copies the first date into the second. The feed never said it.
    assert_eq!(data.updated, None);
    assert_eq!(data.description, text("Después de diez años."));
    // `feed-rs` writes it in lower case, which means the same.
    assert_eq!(data.language, text("es-ar"));
    assert_eq!(data.site_name, text("Faro & Mar"));
    assert_eq!(data.image, from_feed(url("https://faro.example/faro.jpg")));
    assert_eq!(data.canonical, None);
    assert_eq!(data.word_count, 6);
    assert_eq!(item.raw_tags, ["Puerto", "Historia"]);
    assert!(!item.is_excerpt);

    assert_eq!(item.blocks.len(), 2);
    let heading = BlockKind::Heading {
        level: 2,
        text: vec![Inline::Text("La noche".into())],
    };
    assert_eq!(item.blocks[0].kind, heading);
    let BlockKind::Paragraph { text } = &item.blocks[1].kind else {
        panic!("{:?}", item.blocks[1]);
    };
    assert!(text.contains(&Inline::Strong(vec![Inline::Text("brilla".into())])));
    assert!(text.contains(&Inline::Link {
        url: url("https://faro.example/mapa"),
        text: vec![Inline::Text("Mapa".into())],
    }));
}

#[test]
fn a_short_description_alone_is_an_excerpt() {
    let feed = parse(include_str!("feeds/rss.xml")).unwrap();
    let item = &feed.items[1];
    assert!(item.is_excerpt);
    assert_eq!(item.blocks, [paragraph(0, "Un resumen corto.")]);
    assert_eq!(item.metadata.description, text("Un resumen corto."));
}

#[test]
fn a_long_description_alone_is_the_article() {
    let long = "palabra ".repeat(300);
    let item = rss_item(&format!("<description>{long}</description>"));
    assert!(!item.is_excerpt);
    assert_eq!(item.metadata.description, None);

    for ending in ["…", "...", "[…]", "[...]"] {
        let item = rss_item(&format!("<description>{long}{ending}</description>"));
        assert!(item.is_excerpt, "{ending}");
    }
}

fn content(html: &str) -> String {
    format!("<content:encoded><![CDATA[{html}]]></content:encoded>")
}

/// Whether each item is an excerpt. All have a title.
fn excerpts(items: &[&str]) -> Vec<bool> {
    let items = items
        .iter()
        .map(|item| format!("<item><title>A</title>{item}</item>"));
    let items = parse(&rss(&items.collect::<String>())).unwrap().items;
    items.iter().map(|item| item.is_excerpt).collect()
}

fn description(html: &str) -> String {
    format!("<description><![CDATA[{html}]]></description>")
}

#[test]
fn a_short_post_with_links_in_its_sentences_is_complete() {
    let post =
        "<p>Lovely work by Alex, who moved <a href='/a'>their projects</a> to static hosting.</p>";
    let item = rss_item(&format!("<title>A</title>{}", description(post)));
    assert!(!item.is_excerpt);
    // It is the article itself.
    assert_eq!(item.metadata.description, None);
}

#[test]
fn a_short_post_without_a_title_is_complete() {
    let item = rss_item(&description("<p>Merry Christmas!</p>"));
    assert!(!item.is_excerpt);
    assert!(rss_item(&description("<p>Merry Christmas and…</p>")).is_excerpt);
    assert!(rss_item(&description("<img src='/a.png'>")).is_excerpt);
}

#[test]
fn a_teaser_of_whole_sentences_is_an_excerpt() {
    let teaser = "The minister resigned. It is the third time this year.";
    assert_eq!(excerpts(&[&description(teaser)]), [true]);
    // Links alone, or around a sentence, say nothing.
    for links in [
        "<a href='/c'>Comments</a>",
        "<p>The minister resigned.</p><p>The post <a href='/a'>A</a> appeared first on <a href='/'>T</a>.</p>",
        "<ol><li><a href='/a'>The minister resigned</a> The New York Times</li></ol>",
    ] {
        assert_eq!(excerpts(&[&description(links)]), [true], "{links}");
    }
}

#[test]
fn content_that_repeats_a_teaser_is_an_excerpt() {
    let teaser = "The minister resigned. It is the third time this year.";
    let repeated = |html: &str| description(teaser) + &content(html);
    let credit = format!("<img src='/a.png'><p>{teaser}</p><p>(Image credit: Ana Paz)</p>");
    assert_eq!(excerpts(&[&repeated(teaser)]), [true]);
    assert_eq!(excerpts(&[&repeated(&credit)]), [true]);
    assert_eq!(
        excerpts(&[&repeated("<p>Another short text.</p>")]),
        [false]
    );
    // Teasers have no links.
    let post = "<p>A puzzle <a href='/a'>by Tom</a></p>";
    let post = description(post) + &content(post);
    assert_eq!(excerpts(&[&post]), [false]);
    // Here the others show that the feed has whole texts.
    let own = repeated("<p>Another short text.</p>");
    assert_eq!(excerpts(&[&own, &own, &repeated(teaser)]), [false; 3]);
}

#[test]
fn a_link_to_the_rest_makes_an_excerpt() {
    let long = "palabra ".repeat(300);
    for link in [
        "Read more",
        "Read full article",
        "Read the full story at The Site.",
        "Continue reading...",
        "Seguir leyendo",
        "Leer",
        "Leia mais »",
        "Lire la suite",
    ] {
        let html =
            format!("<p>{long}</p><p><a href='/a'>{link}</a></p><p><a href='/c'>Comments</a></p>");
        assert_eq!(excerpts(&[&description(&html)]), [true], "{link}");
    }
    let images = "<img src='/a.png'>".repeat(4);
    let html = format!("<p>{long}</p><p><a href='/a'>Seguir leyendo</a></p>{images}");
    assert_eq!(excerpts(&[&description(&html)]), [true]);
    // Without a link, and with nothing else in the line.
    let plain = |end: &str| description(&format!("<p>{long}</p><p>{end}</p>"));
    assert_eq!(excerpts(&[&plain("Read more »")]), [true]);
    assert_eq!(excerpts(&[&plain("Read more books")]), [false]);
    // These lead elsewhere.
    for link in [
        "Read more of this story at T",
        "Leer más: otra noticia",
        "Leer es vivir",
    ] {
        let html = format!("<p>{long}</p><p><a href='/a'>{link}</a></p>");
        assert_eq!(excerpts(&[&description(&html)]), [false], "{link}");
    }
    let early = format!(
        "<p><a href='/a'>Read more</a></p>{}",
        format!("<p>{long}</p>").repeat(3)
    );
    assert_eq!(excerpts(&[&description(&early)]), [false]);
}

#[test]
fn an_ellipsis_counts_before_the_name_of_the_site_but_not_in_an_address() {
    let long = "palabra ".repeat(300);
    let footer = "<p>The post <a href='/a'>A</a> appeared first on <a href='/'>T</a>.</p>";
    assert_eq!(
        excerpts(&[&description(&format!("<p>{long} […]</p>{footer}"))]),
        [true]
    );
    let address = "<p>Link: <a href='/a'>site.example/news/2026/12/a-long-na…</a></p>";
    assert_eq!(
        excerpts(&[&description(&format!("<p>{long}</p>{address}"))]),
        [false]
    );
}

#[test]
fn plain_text_is_complete_when_that_of_most_others_is() {
    let long = description(&"palabra ".repeat(300));
    let short = description("Ein kurzer Text.");
    assert_eq!(excerpts(&[&long, &long, &short]), [false; 3]);
    assert_eq!(excerpts(&[&long, &short, &short]), [false, true, true]);
    let tagged = description("<p>Release: A 1.0</p><p>Tags: <a href='/t'>sqlite</a></p>");
    assert_eq!(excerpts(&[&long, &long, &tagged]), [false; 3]);
    // It stops in the middle.
    assert_eq!(
        excerpts(&[&long, &long, &description("Ein kurzer")]),
        [false, false, true]
    );
    // The others have their text elsewhere, and this one has none there.
    let own = "<content:encoded>Another short text.</content:encoded>";
    assert_eq!(excerpts(&[own, own, &short]), [false, false, true]);
}

#[test]
fn a_feed_can_say_that_it_left_out_pictures() {
    let long = "palabra ".repeat(300);
    let lacks = |html: &str| {
        let item = rss_item(&format!("<title>A</title>{}", content(html)));
        assert!(!item.is_excerpt);
        item.lacks_pictures
    };
    let marked = format!("<p>{long}</p><p></p><!-- unsupported block: image --><p>{long}</p>");
    assert!(lacks(&marked));
    for comment in [
        "<!--Unsupported Picture-->",
        "<!-- unsupported block: figure -->",
        "<!-- unsupported block type: gallery -->",
    ] {
        assert!(lacks(&format!("<p>{long}</p>{comment}")), "{comment}");
    }
    // Most texts without pictures have none on their page either.
    for other in [
        "",
        "<p>The figure below shows an unsupported image.</p>",
        "<!-- wp:image --><img src='/a.png'><!-- /wp:image -->",
        "<!-- unsupported block: html --><p>image</p>",
        "<!-- unsupported <p>image</p>",
        "<!-- unsupported browser: see imagery policy -->",
        "<!-- unsupported browser: no image -->",
        "<!-- this image is unsupported -->",
    ] {
        assert!(
            !lacks(&format!("<p>{long}</p>{other}<p>{long}</p>")),
            "{other}"
        );
    }
    let item = rss_item(&description(&marked));
    assert!(item.lacks_pictures);
    // Many comments that never end stay cheap.
    let open = format!("<p>{long}</p>{}", "<!-- ".repeat(1_000_000));
    assert!(!quickly(|| lacks(&open)));
}

/// The text of an article by Ana, titled "Two boats", in the feed "T", with this at the end.
fn text_with_end(end: &str) -> String {
    let html = description(&format!("<p>They sailed.</p>{end}"));
    let tags = [
        "sea",
        "old boats",
        "海",
        "ทะเล",
        "linux",
        "windows",
        "Node.js",
    ];
    let tags: String = tags
        .iter()
        .map(|tag| format!("<category>{tag}</category>"))
        .collect();
    let item = rss_item(&format!(
        "<title>Two boats</title><link>https://site.example/boats</link>
         <dc:creator xmlns:dc='http://purl.org/dc/elements/1.1/'>Ana</dc:creator>{tags}{html}"
    ));
    let text = plain_text(&item.blocks);
    let words = text
        .split_whitespace()
        .filter(|word| word.contains(char::is_alphanumeric));
    // Japanese and Chinese count in another way: see `count_words`.
    if !text.contains(|c| c >= '\u{3040}') {
        assert_eq!(item.metadata.word_count as usize, words.count());
    }
    text
}

#[test]
fn a_last_line_that_repeats_the_tags_or_the_title_is_left_out() {
    let title = "<a href='/boats?utm_source=feed'><em>Two boats</em></a>";
    let site = "<a href='https://www.site.example/?utm_source=feed'>T</a>";
    let tags = "<p><b>Tags:</b> <a href='/tag/sea'>sea</a>, <a href='/tag/old'>Old Boats</a></p>";
    let origin = "<p>-<br>La noticia\n <a href='/boats'><em> Two boats </em> </a> fue publicada \
        originalmente en <a href='/'> T </a> por <a href='/ana'> Ana </a> . </p>";
    for end in [
        tags,
        origin,
        &format!("{tags}{origin}"),
        &format!("{origin}{tags}"),
        &format!("<p>The post {title} appeared first on {site}.</p>"),
        &format!("<p>La entrada {title} se publicó primero en {site}.</p>"),
        &format!("<p>O post {title} apareceu primeiro em {site}.</p>"),
        &format!("<p>Seguir leyendo: {title}</p>"),
        &format!("<p>{title}</p>"),
        "<p><a href='/tags/sea'>#sea</a> <a href='/tags/linux'>#linux</a></p>",
        "<p><a href='/tag/node.js?utm_source=feed'>Node.js</a></p>",
        "<p><a href='/blog/etiquetas/sea/'>sea</a> · <a href='/category/linux'>Linux</a></p>",
    ] {
        assert_eq!(text_with_end(end), "They sailed.", "{end}");
    }
}

/// Losing a real sentence is worse than leaving junk.
#[test]
fn a_last_line_that_says_more_stays() {
    let title = "<a href='/boats'>Two boats</a>";
    let site = "<a href='/'>T</a>";
    let sea = "<a href='/tag/sea'>sea</a>";
    for end in [
        // Corrections.
        &format!("An earlier version of {title} said she resigned. She was dismissed."),
        &format!("Una versión anterior de {title} decía que renunció. Fue despedida."),
        &format!("Uma versão anterior de {title} dizia que ela saiu. Foi demitida."),
        &format!("更正：{title}的早期版本有误，她是被解雇的。"),
        &format!("Not {title}"),
        // A sentence before a known line, or after it.
        &format!("Two people died.<br>The post {title} appeared first on {site}"),
        &format!("The post {title} appeared first on {site}.<br>Two people died."),
        &format!("Two people died.<br>{title}"),
        &format!("They won.<br>Tags: {sea}"),
        &format!("The post {title} appeared first on {site} ❤"),
        // Known lines with something else in their links.
        &format!("The post {title} appeared first on <a href='/'>She was dismissed</a>."),
        &format!("The post {title} appeared first on <a href='https://other.example/'>T</a>."),
        &format!("The post <a href='/one'>Two boats</a> appeared first on {site}."),
        &format!("The post <a href='/boats'>Three boats</a> appeared first on {site}."),
        &format!(
            "La noticia {title} fue publicada originalmente en {site} por <a href='/eva'>Eva</a>."
        ),
        // Parts of a series, and downloads.
        &format!("Series: <a href='/one'>Part one</a>, {title}, <a href='/three'>Part three</a>"),
        &format!("<a href='/one'>Part one</a>, {title}"),
        "Download: <a href='/dl/linux'>Linux</a>, <a href='/dl/win'>Windows</a>",
        "<a href='/dl/linux'>Linux</a>, <a href='/dl/win'>Windows</a>",
        "Download: <a href='/tag/linux'>Linux</a>",
        // What stands for a link in the known lines, as ordinary text.
        "{title}",
        "The post {title} appeared first on {site}.",
        &format!("The post {title} appeared first on {{site}}"),
        // A file or a story below a tag.
        "<a href='/tags/v2/linux.zip'>Linux</a>",
        "<a href='/tags/linux.zip'>Linux</a>",
        "<a href='/topics/sea/2026/12/minister-quits'>Sea</a>",
        "<a href='/topics/sea?story=5'>Sea</a>",
        // Sentences in languages without spaces.
        "彼らは昨日<a href='/tag/海'>海</a>で亡くなった。",
        "他们昨天在<a href='/tag/海'>海</a>上遇难。",
        "พวกเขาเสียชีวิตใน<a href='/tag/ทะเล'>ทะเล</a>เมื่อวาน",
        // Not only tags of the article, or not at the address of a tag.
        &format!("Tags: {sea}, <a href='/tag/sun'>sun</a>"),
        &format!("We went to {sea} again"),
        &format!("{sea}?"),
        "<a href='https://other.example/tag/sea'>sea</a>",
        "<a href='/tag/'>sea</a>",
        "<a href='/boats/sea'>sea</a>",
        "<a href='https://other.example/boats'>Two boats</a>",
        "<a href='/boats'>Another title</a>",
        "sea, old boats",
    ] {
        let kept = text_with_end(&format!("<p>{end}</p>"));
        let whole = rss_item(&description(&format!("<p>They sailed.</p><p>{end}</p>")));
        assert_eq!(kept, plain_text(&whole.blocks), "{end}");
    }
    // It is all there is.
    let item = rss_item(&format!(
        "<title>Two boats</title><link>https://site.example/boats</link>{}",
        description("<p><a href='/boats'>Two boats</a></p>")
    ));
    assert_eq!(plain_text(&item.blocks), "Two boats");
}

/// Compares times, because the computer may be slow. If each link looked at the whole tag, both
/// together would take many times as long as each alone.
#[test]
fn many_links_in_a_last_line_do_not_multiply_a_long_tag() {
    let link = "<a href='/tag/sea'>sea</a> ";
    let line = |links: usize| format!("<p>{}</p>", link.repeat(links));
    let lines = |links: usize| format!("<p>{link}</p>").repeat(links);
    let time = |tag_length: usize, end: &str| {
        let feed = rss(&format!(
            "<item><title>Two boats</title><link>https://site.example/boats</link>
             <category>{}</category><category>sea</category>{}</item>",
            "a".repeat(tag_length),
            description(&format!("<p>They sailed.</p>{end}"))
        ));
        let times = (0..3).map(|_| {
            let start = Instant::now();
            assert_eq!(only(&feed).blocks.len(), 1);
            start.elapsed()
        });
        times.min().unwrap()
    };
    const LONG: usize = 50_000;
    const MANY: usize = 3_000;
    for (one, many) in [(line(1), line(MANY)), (lines(1), lines(MANY))] {
        let apart = time(LONG, &one) + time(1, &many);
        let together = time(LONG, &many);
        assert!(together < apart * 10, "{together:?}, apart {apart:?}");
    }
}

#[test]
fn a_last_line_that_is_left_out_still_tells_items_apart() {
    let item = |tag: &str| {
        let text = format!("<p>They sailed.</p><p><a href='/tag/{tag}'>{tag}</a></p>");
        format!(
            "<item><guid>https://site.example/1</guid><category>{tag}</category>{}</item>",
            description(&text)
        )
    };
    let items = parse(&rss(&(item("sea") + &item("sun")))).unwrap().items;
    assert_eq!(items[0].blocks, items[1].blocks);
    assert_ne!(items[0].key, items[1].key);
}

#[test]
fn an_item_without_text_is_an_excerpt() {
    let item = rss_item("<title>Hi</title>");
    assert!(item.is_excerpt);
    assert!(item.blocks.is_empty());
}

#[test]
fn reads_atom() {
    let feed = parse(include_str!("feeds/atom.xml")).unwrap();
    assert_eq!(feed.title, "Workshop Notes");
    assert_eq!(feed.site, Some(url("https://workshop.example/")));
    assert_eq!(feed.items.len(), 2);

    let item = &feed.items[0];
    let data = &item.metadata;
    assert_eq!(item.key, "tag:workshop.example,2026:chisels");
    // Resolved against the feed's address, and not the link to the comments.
    assert_eq!(item.link, Some(url("https://site.example/chisels")));
    assert_eq!(data.title, text("Sharpening chisels"));
    assert_eq!(data.authors, names(&["Mara Lind"]));
    assert_eq!(data.published, date("2026-12-25T08:30:00Z", true));
    assert_eq!(data.updated, date("2026-12-26T08:00:00Z", true));
    assert_eq!(data.description, text("A flat stone is enough."));
    assert_eq!(data.language, text("en"));
    assert_eq!(item.raw_tags, ["hand-tools", "steel"]);
    assert!(!item.is_excerpt);
    let code = BlockKind::Code {
        language: None,
        text: "grit = 1000".into(),
    };
    assert_eq!(item.blocks[0], paragraph(0, "Start with the back."));
    assert_eq!(item.blocks[1].kind, code);

    let guest = &feed.items[1];
    assert_eq!(guest.metadata.authors, names(&["Theo Brandt"]));
    assert_eq!(guest.metadata.published, None);
    assert_eq!(plain_text(&guest.blocks), "Glue slowly.");
}

#[test]
fn reads_json_feed() {
    let feed = parse(include_str!("feeds/feed.json")).unwrap();
    assert_eq!(feed.title, "Pão & Forno");
    assert_eq!(feed.site, Some(url("https://pao.example/")));
    assert_eq!(feed.items.len(), 2);

    let item = &feed.items[0];
    let data = &item.metadata;
    assert_eq!(item.key, "7");
    assert_eq!(item.link, Some(url("https://pao.example/fermento")));
    assert_eq!(data.title, text("Fermento natural"));
    assert_eq!(data.authors, names(&["Caio Melo", "Bia Reis"]));
    assert_eq!(data.published, date("2026-12-20T15:00:00Z", true));
    assert_eq!(data.updated, date("2026-12-21T15:00:00Z", true));
    assert_eq!(data.description, text("Só dois ingredientes."));
    assert_eq!(data.language, text("pt-BR"));
    let image = url("https://pao.example/fermento.jpg");
    assert_eq!(data.image, from_feed(image));
    assert_eq!(item.raw_tags, ["Pão", "receitas"]);
    assert_eq!(item.blocks, [paragraph(0, "Farinha e água.")]);

    let note = &feed.items[1];
    assert_eq!(note.metadata.title, None);
    assert_eq!(note.metadata.authors, names(&["Rita Lopes"]));
    let blocks = [
        paragraph(0, "Se a < b, espere."),
        paragraph(1, "Depois asse."),
    ];
    assert_eq!(note.blocks, blocks);
}

#[test]
fn the_address_of_a_json_feed_is_not_its_site() {
    let feed = parse(
        r#"{"version": "https://jsonfeed.org/version/1", "title": "T", "items": [],
            "feed_url": "https://other.example/feed.json"}"#,
    );
    assert_eq!(feed.unwrap().site, None);
}

#[test]
fn json_attachments_are_not_the_items_link() {
    let item = only(&json(
        r#"{"id": "1",
            "attachments": [{"url": "https://a.example/a.mp3", "mime_type": "audio/mpeg"}]}"#,
    ));
    assert_eq!(item.link, None);
}

#[test]
fn feed_tags_can_be_cleaned() {
    let item = rss_item("<category>IA</category><category>ia</category>");
    assert_eq!(item.raw_tags, ["IA", "ia"]);
    assert_eq!(clean_tags(item.raw_tags).len(), 1);
}

#[test]
fn plain_titles_keep_their_angle_brackets() {
    let item = rss_item("<title>Why Vec&lt;T&gt; &amp;amp; Box</title>");
    assert_eq!(item.metadata.title, text("Why Vec<T> & Box"));
    let item = only(&atom("<entry><title>Why Vec&lt;T&gt;</title></entry>"));
    assert_eq!(item.metadata.title, text("Why Vec<T>"));
}

#[test]
fn relative_links_in_content_use_the_items_address() {
    let item = rss_item(
        r#"<link>https://a.example/post/</link>
        <description>&lt;img src="x.png"&gt;</description>"#,
    );
    assert_eq!(*first_image(&item), url("https://a.example/post/x.png"));
}

/// Each relative link in the content repeats this address, so 10 MB of them became 1.7 GB.
#[test]
fn a_very_long_address_is_not_repeated_in_every_link() {
    let long = "p".repeat(1_000);
    let item = rss_item(&format!(
        r#"<link>https://a.example/{long}/</link>
        <description>&lt;img src="x.png"&gt;</description>"#
    ));
    assert_eq!(item.link.as_ref().unwrap().path().len(), 1_002);
    assert_eq!(*first_image(&item), url("https://a.example/x.png"));
}

#[test]
fn relative_links_in_content_use_its_own_base() {
    let item = only(&atom(
        r#"<entry><link href="https://a.example/post"/><content type="html"
        xml:base="https://b.example/files/">&lt;img src="x.png"&gt;</content></entry>"#,
    ));
    assert_eq!(*first_image(&item), url("https://b.example/files/x.png"));
}

#[test]
fn other_data_in_content_is_not_text() {
    let item = only(&atom(
        r#"<entry><content type="image/png">aGVsbG8=</content></entry>"#,
    ));
    assert!(item.blocks.is_empty());
}

#[test]
fn an_excerpt_has_fewer_than_150_words() {
    for (words, is_excerpt) in [(149, true), (150, false)] {
        let text = "palabra ".repeat(words);
        let item = rss_item(&format!(
            "<title>A</title><description>{text}</description>"
        ));
        assert_eq!(item.is_excerpt, is_excerpt, "{words}");
    }
}

#[test]
fn a_link_to_comments_is_not_the_items_link() {
    let item = rss_item("<guid>1</guid><comments>https://a.example/1/comments</comments>");
    assert_eq!(item.link, None);
}

#[test]
fn an_address_as_guid_is_the_link_unless_the_feed_says_no() {
    let link = |inside: &str| rss_item(inside).link;
    let page = Some(url("https://a.example/1"));
    assert_eq!(link("<guid>https://a.example/1</guid>"), page);
    assert_eq!(
        link(r#"<guid isPermaLink="true">https://a.example/1</guid>"#),
        page
    );
    assert_eq!(
        link("<link>https://a.example/1</link><guid>https://a.example/x</guid>"),
        page
    );
    for guid in [
        r#"<guid isPermaLink="false">https://a.example/1</guid>"#,
        r#"<guid isPermaLink = 'False'>https://a.example/1</guid>"#,
        "<guid>1234</guid>",
        "<guid>javascript:alert(1)</guid>",
    ] {
        assert_eq!(link(guid), None, "{guid}");
    }
    let item = rss_item(r#"<guid isPermaLink="false">https://a.example/1</guid>"#);
    assert_eq!(item.key, "https://a.example/1");
}

#[test]
fn only_media_elements_of_a_group_are_read() {
    let item = rss_item(
        "<title>Own</title><media:group><title>Other</title><dc:title>Other</dc:title>
        <itunes:author>Other</itunes:author><media:title>Other</media:title>
        <media:thumbnail url='https://a.example/a.png'/></media:group>",
    );
    assert_eq!(item.metadata.title, text("Own"));
    assert_eq!(item.metadata.authors, None);
    assert_eq!(
        item.metadata.image,
        from_feed(url("https://a.example/a.png"))
    );
}

#[test]
fn media_and_podcast_descriptions_stand_in_for_missing_text() {
    let youtube = atom(
        r#"<entry><title>Video</title><media:group>
        <media:content url="https://v.example/1" type="application/x-shockwave-flash"/>
        <media:description>First &lt;line&gt;

Second</media:description></media:group></entry>"#,
    )
    .replace(
        "<feed ",
        r#"<feed xmlns:media="http://search.yahoo.com/mrss/" "#,
    );
    let item = only(&youtube);
    assert_eq!(
        item.blocks,
        [paragraph(0, "First <line>"), paragraph(1, "Second")]
    );
    assert!(item.is_excerpt);

    let item = rss_item("<itunes:summary><![CDATA[<p>An <b>episode</b></p>]]></itunes:summary>");
    assert_eq!(plain_text(&item.blocks), "An episode");

    let item = rss_item(
        "<description>Own text</description><media:description>Other</media:description>
        <media:thumbnail url='https://a.example/a.png'/>",
    );
    assert_eq!(plain_text(&item.blocks), "Own text");
}

// Mistakes that are common in feeds

#[test]
fn a_bare_ampersand_loses_nothing() {
    let inside = r#"<item><title>Tom & Ana &amp; Bo &#38; &lt;3 R&D;</title>
        <link>https://s.example/p?a=1&b=2&amp;c=3</link>
        <enclosure url="https://s.example/i?a=1&b=2&amp;c=3" type="image/png"/>
        <description>one & two&nbsp;<![CDATA[a & b]]></description></item>
        <link>https://s.example/?x=1&y=2</link>"#;
    let feed = parse(&rss(inside)).unwrap();
    let item = &feed.items[0];
    assert_eq!(item.metadata.title, text("Tom & Ana & Bo & <3 R&D;"));
    assert_eq!(item.link, Some(url("https://s.example/p?a=1&b=2&c=3")));
    let image = url("https://s.example/i?a=1&b=2&c=3");
    assert_eq!(item.metadata.image, from_feed(image));
    assert_eq!(plain_text(&item.blocks), "one & two\u{a0}a & b");
    assert_eq!(feed.site, Some(url("https://s.example/?x=1&y=2")));

    let item = only(&atom(
        r#"<entry><title>Tom & Ana</title><link href="https://s.example/p?a=1&b=2"/>
        <category term="R&D"/><content type="html">one & two</content></entry>"#,
    ));
    assert_eq!(item.metadata.title, text("Tom & Ana"));
    assert_eq!(item.link, Some(url("https://s.example/p?a=1&b=2")));
    assert_eq!(item.raw_tags, ["R&D"]);
    assert_eq!(plain_text(&item.blocks), "one & two");
}

#[test]
fn character_references_that_xml_forbids_are_repaired() {
    let cases = [
        ("a &#55357;&#56832; b", "a \u{1f600} b"),
        ("a &#xD83D;&#xde00; b", "a \u{1f600} b"),
        ("a &#55357; b", "a b"),
        ("a &#56832;&#55357; b", "a b"),
        ("a &#0; b", "a b"),
        ("a &#99999999999; b", "a b"),
        ("a &#x1F600; b", "a \u{1f600} b"),
        ("a &#; b", "a &#; b"),
    ];
    for (written, shown) in cases {
        let item = rss_item(&format!(
            "<title>{written}</title><category>x</category><description>{written}</description>"
        ));
        assert_eq!(item.metadata.title, text(shown), "{written}");
        assert!(!item.blocks.is_empty(), "{written}");
    }
    // Inside HTML, where the XML does not show them.
    let html = "<p>&#55357;&#56832;</p>";
    for body in [
        format!("<![CDATA[{html}]]>"),
        html.replace('&', "&amp;").replace('<', "&lt;"),
    ] {
        let item = rss_item(&format!("<description>{body}</description>"));
        assert_eq!(plain_text(&item.blocks), "\u{1f600}");
    }
}

#[test]
fn unusual_types_do_not_refuse_the_feed() {
    for kind in [
        "text",
        "TEXT",
        "text/plain",
        "",
        "html",
        "HTML",
        "text/html",
        "nonsense",
        "a/b/c",
    ] {
        let item = only(&atom(&format!(
            r#"<entry><title type="{kind}">Title</title><summary type='{kind}'>Sum</summary>
            <content type = "{kind}">Text</content></entry>"#
        )));
        assert_eq!(item.metadata.title, text("Title"), "{kind}");
        assert_eq!(item.metadata.description, text("Sum"), "{kind}");
        assert_eq!(plain_text(&item.blocks), "Text", "{kind}");
        let item = rss_item(&format!(
            r#"<title>Title</title><media:title type="{kind}">Media</media:title>
            <media:thumbnail url="https://a.example/a.png"/>
            <media:description type="{kind}">Text</media:description>"#
        ));
        assert_eq!(item.metadata.title, text("Title"), "{kind}");
        assert_eq!(plain_text(&item.blocks), "Text", "{kind}");
    }
    let item = only(&atom(
        r#"<entry><content type="HTML">&lt;b&gt;x&lt;/b&gt;</content></entry>"#,
    ));
    assert_eq!(plain_text(&item.blocks), "x");
}

#[test]
fn elements_with_an_undeclared_prefix_are_ignored() {
    let body = rss("<item><title>Own</title><media:title>Other</media:title></item>")
        .replace(r#"xmlns:media="http://search.yahoo.com/mrss/""#, "");
    assert_eq!(only(&body).metadata.title, text("Own"));
    // Inside an article they still have text, and so do those named like media elements.
    let item = only(&atom(
        r#"<entry><content type="xhtml" xmlns:svg="http://www.w3.org/2000/svg">
        <div><p>a <svg:text>b</svg:text></p></div></content></entry>"#,
    ));
    assert_eq!(plain_text(&item.blocks), "a b");
    let item = only(&atom(
        r#"<entry><content type="xhtml"><div><p>a <o:span>b</o:span></p></div></content></entry>"#,
    ));
    assert_eq!(plain_text(&item.blocks), "a b");
}

#[test]
fn an_author_written_as_elements_is_a_name() {
    let item = rss_item(
        r#"<author xmlns:author="http://www.w3.org/2005/Atom"><name>Ana Souza</name>
        <title>Editor</title><company/></author>"#,
    );
    assert_eq!(item.metadata.authors, names(&["Ana Souza"]));
    let item = rss_item(
        "<author><name id='1'>Ana Souza</name><email>ana@a.example</email>\
        <uri>https://a.example/</uri></author>",
    );
    assert_eq!(item.metadata.authors, names(&["Ana Souza"]));
    let item = rss_item("<author><b>Ana</b> Souza</author><title>One</title>");
    assert_eq!(item.metadata.authors, names(&["Ana Souza"]));
    assert_eq!(item.metadata.title, text("One"));
    let item = rss_item("<author>&lt;b&gt;Ana&lt;/b&gt; Souza</author>");
    assert_eq!(item.metadata.authors, names(&["Ana Souza"]));
}

#[test]
fn a_document_type_may_have_comments() {
    for inside in ["<!-- don't > -->", "<?x it's > ?>"] {
        let body = rss("<item><title>One</title></item>")
            .replace("<rss ", &format!("<!DOCTYPE rss [{inside}]><rss "));
        assert_eq!(only(&body).metadata.title, text("One"));
    }
}

#[test]
fn old_formats_that_cannot_be_read_are_errors() {
    for items in ["", "<entry><title>x</title></entry>"] {
        let body = format!(
            r#"<feed version="0.3" xmlns="http://purl.org/atom/ns#"><title>T</title>{items}</feed>"#
        );
        assert_eq!(parse(&body), Err(SourceError::Malformed));
    }
    let body = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
        xmlns="http://my.netscape.com/rdf/simple/0.9/"><channel><title>T</title></channel>
        <item><title>x</title><link>https://a.example/</link></item></rdf:RDF>"#;
    assert_eq!(parse(body), Err(SourceError::Malformed));
    // A feed may be empty for a day.
    assert_eq!(parse(&rss("")).unwrap().items, []);
}

#[test]
fn many_authors_and_long_numbers_in_json_stay_cheap() {
    let item = only(&json(r#"{"id": 1e308, "tags": [1e-308]}"#));
    assert!(item.key.len() < 30 && item.raw_tags[0].len() < 30);

    let authors: Vec<_> = (0..500).map(|n| format!(r#""<b{n}>""#)).collect();
    let authors = authors.join(",");
    let item = format!(r#"{{"id": "1", "author": [{authors}], "authors": [{authors}]}}"#);
    let items = json(&vec![item; 100].join(","));
    assert_eq!(quickly(|| parse(&items)).unwrap().items.len(), 100);
}

#[test]
fn json_feeds_may_have_values_of_the_wrong_type() {
    let feed = parse(
        r#"{"version": "https://jsonfeed.org/version/1", "title": 5, "language": {}, "items": [
        {"id": "1", "title": 2026, "tags": "a, b", "author": "Ana", "url": ["x"]},
        {"id": 2, "tags": ["a", null, 3], "authors": ["Bo", null, {"name": "Cy"}, {"name": 1}]},
        {"id": "3", "tags": {"x": 1}, "authors": {"name": "Di"}, "summary": true},
        {"id": "4", "tags": 5, "authors": [true, 7, ["x"], "Ed"], "author": false}]}"#,
    )
    .unwrap();
    assert_eq!(feed.title, "5");
    let [one, two, three, four] = &feed.items[..] else {
        panic!("{feed:?}");
    };
    assert_eq!(one.metadata.title, text("2026"));
    assert_eq!(one.raw_tags, ["a", "b"]);
    assert_eq!(one.metadata.authors, names(&["Ana"]));
    assert_eq!(one.link, None);
    assert_eq!(two.key, "2");
    assert_eq!(two.raw_tags, ["a", "3"]);
    assert_eq!(two.metadata.authors, names(&["Bo", "Cy", "1"]));
    assert_eq!(three.metadata.authors, names(&["Di"]));
    assert!(three.raw_tags.is_empty());
    assert_eq!(four.raw_tags, ["5"]);
    assert_eq!(four.metadata.authors, names(&["7", "Ed"]));
}

// Dates

#[test]
fn only_a_time_with_an_offset_is_exact() {
    let cases = [
        (
            "Sun, 27 Dec 2026 10:00:00 GMT",
            "2026-12-27T10:00:00Z",
            true,
        ),
        (
            "Sun, 27 Dec 2026 10:00:00 UTC",
            "2026-12-27T10:00:00Z",
            true,
        ),
        ("Sun, 27 Dec 2026 10:00:00 Z", "2026-12-27T10:00:00Z", true),
        ("2026-12-27T10:00:00-03:00", "2026-12-27T13:00:00Z", true),
        ("2026-12-27T10:00:00Z", "2026-12-27T10:00:00Z", true),
        // The wrong day of the week, and one with a long name.
        (
            "Mon, 27 Dec 2026 10:00:00 +0000",
            "2026-12-27T10:00:00Z",
            true,
        ),
        (
            "Sunday, 27 Dec 2026 10:00:00 +0000",
            "2026-12-27T10:00:00Z",
            true,
        ),
        ("2026-12-27", "2026-12-27T00:00:00Z", false),
        ("2026-12-27T10:00:00", "2026-12-27T10:00:00Z", false),
        ("2026-12-27 10:00:00", "2026-12-27T10:00:00Z", false),
        ("Sun, 27 Dec 2026 10:00:00", "2026-12-27T10:00:00Z", false),
        (
            "Sun, 27 Dec 2026 10:00:00 +00:00",
            "2026-12-27T10:00:00Z",
            true,
        ),
        ("2026-12-27 10:00:00 -0300", "2026-12-27T13:00:00Z", true),
        ("2026-12-27 10:00:00 UTC", "2026-12-27T10:00:00Z", true),
        (
            "Sun, 27 December 2026 10:00:00 GMT",
            "2026-12-27T10:00:00Z",
            true,
        ),
        (
            "Sun, 27 Dec 2026 10:00:00 EST",
            "2026-12-27T15:00:00Z",
            true,
        ),
        // Only some names of time zones are certain.
        (
            "Sun, 27 Dec 2026 10:00:00 CET",
            "2026-12-27T10:00:00Z",
            false,
        ),
        (
            "Sun, 27 Dec 2026 10:00:00 BRT",
            "2026-12-27T10:00:00Z",
            false,
        ),
        ("27 Dec 2026", "2026-12-27T00:00:00Z", false),
        ("27 December 2026", "2026-12-27T00:00:00Z", false),
    ];
    for (written, at, exact) in cases {
        let item = rss_item(&format!("<pubDate>{written}</pubDate>"));
        assert_eq!(item.metadata.published, date(at, exact), "{written}");
    }
}

#[test]
fn impossible_dates_are_dropped_as_in_a_page() {
    for written in [
        "",
        "yesterday",
        "1970-01-01T00:00:00Z",
        "0001-01-01T00:00:00Z",
        "2026-02-31",
        "Thu, 01 Jan 1970 00:00:00 GMT",
    ] {
        let item = rss_item(&format!("<pubDate>{written}</pubDate>"));
        assert_eq!(item.metadata.published, None, "{written}");
    }
    let item = only(&atom(
        "<entry><published>2026-12-27T10:00:00Z</published>
        <updated>2026-12-20T10:00:00Z</updated></entry>",
    ));
    assert_eq!(item.metadata.updated, None);
}

// Hostile text, links and markup

#[test]
fn hidden_characters_are_removed_as_in_a_page() {
    let item = rss_item(
        "<title>Safe\u{202e}\u{200b}\u{e0041} title</title>
        <author>Ana\u{2066} Souza</author>
        <category>a</category>",
    );
    assert_eq!(item.metadata.title, text("Safe title"));
    assert_eq!(item.metadata.authors, names(&["Ana Souza"]));
    let feed = parse(&atom("").replace(">T<", ">T\u{202e}\u{200b}<")).unwrap();
    assert_eq!(feed.title, "T");
}

#[test]
fn a_link_or_an_email_address_is_not_an_author() {
    for author in ["https://a.example/ana", "www.a.example", "ana@a.example"] {
        let item = rss_item(&format!("<author>{author}</author>"));
        assert_eq!(item.metadata.authors, None, "{author}");
    }
    let item = rss_item("<author>ana@a.example (Ana Souza)</author>");
    assert_eq!(item.metadata.authors, names(&["Ana Souza"]));
}

#[test]
fn long_values_are_cut_as_in_a_page() {
    let item = rss_item(&format!("<title>{}</title>", "a".repeat(10_000)));
    assert_eq!(item.metadata.title.unwrap().value.len(), 500);
}

#[test]
fn unsafe_links_are_dropped() {
    for link in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,x",
        "mailto:a@a.example",
    ] {
        let body = rss(&format!(
            r#"<link>{link}</link><item><guid>1</guid><link>{link}</link>
            <enclosure url="{link}" type="image/png"/><media:thumbnail url="{link}"/>
            <description>&lt;img src="{link}"&gt;</description></item>"#
        ));
        let feed = parse(&body).unwrap();
        assert_eq!(feed.site, None, "{link}");
        assert_eq!(feed.items[0].link, None, "{link}");
        assert_eq!(feed.items[0].metadata.image, None, "{link}");
        assert!(feed.items[0].blocks.is_empty(), "{link}");
    }
}

/// The address of an episode and how long it is.
fn audio(item: ParsedItem) -> Option<(String, Option<u32>)> {
    let audio = item.audio?;
    Some((audio.url.into(), audio.seconds))
}

/// An episode in an Atom entry.
fn atom_audio(attributes: &str) -> Option<(String, Option<u32>)> {
    let link = format!(r#"<link rel="enclosure" {attributes}/>"#);
    audio(only(&atom(&format!("<entry><id>1</id>{link}</entry>"))))
}

fn json_audio(attachment: &str) -> Option<(String, Option<u32>)> {
    let item = format!(r#"{{"id": "1", "attachments": [{attachment}]}}"#);
    audio(only(&json(&item)))
}

const EPISODE: &str = "https://a.example/1?token=x";

#[test]
fn an_enclosure_becomes_the_audio_of_an_item() {
    let enclosure = format!(r#"<enclosure url="{EPISODE}" type="audio/mpeg" length="9"/>"#);
    let time = "<itunes:duration>1:02:03</itunes:duration>";
    let found = Some((EPISODE.to_string(), Some(3_723)));
    assert_eq!(audio(rss_item(&format!("{enclosure}{time}"))), found);
    // Its prefix may be known only there. The title is still that of the item.
    let own =
        r#"<p:duration xmlns:p="http://www.itunes.com/dtds/podcast-1.0.dtd">62:03</p:duration>"#;
    for title in ["", "<title>One</title>"] {
        let item = rss_item(&format!("{title}{enclosure}{own}"));
        assert_eq!(item.metadata.title.is_some(), !title.is_empty());
        assert_ne!(item.metadata.title, text("-"));
        assert_eq!(audio(item), found);
    }
    // Beside a picture and files of Media RSS, which `feed-rs` puts together in other ways.
    for other in [
        r#"<media:thumbnail url="https://a.example/a.png"/>"#,
        r#"<media:content url="https://a.example/a.png" type="image/png"/>"#,
        "<itunes:episode>3</itunes:episode>",
    ] {
        let item = rss_item(&format!("{other}{time}{enclosure}"));
        assert_eq!(audio(item), found, "{other}");
    }
    let media = format!(r#"<media:content url="{EPISODE}" type="audio/mpeg" duration="3723"/>"#);
    assert_eq!(audio(rss_item(&media)), found);

    let unknown = Some((EPISODE.to_string(), None));
    assert_eq!(audio(rss_item(&enclosure)), unknown);
    let link = format!(r#"href="{EPISODE}" type="audio/mpeg""#);
    assert_eq!(atom_audio(&link), unknown);
    let file = format!(r#""url": "{EPISODE}", "mime_type": "audio/mpeg""#);
    assert_eq!(json_audio(&format!("{{{file}}}")), unknown);
    let timed = json_audio(&format!(r#"{{{file}, "duration_in_seconds": 3723.4}}"#));
    assert_eq!(timed, found);

    let relative = r#"<enclosure url="/1.mp3" type="audio/mpeg"/>"#;
    let at_home = Some(("https://site.example/1.mp3".to_string(), None));
    assert_eq!(audio(rss_item(relative)), at_home);
    assert_eq!(atom_audio(r#"href="/1.mp3""#), at_home);
    assert_eq!(json_audio(r#"{"url": "/1.mp3"}"#), at_home);
}

/// As Omny writes it, which hosts many podcasts. The player is a web page, and `feed-rs` would take its
/// address for that of the file around it.
#[test]
fn the_player_of_a_file_does_not_take_its_place() {
    let player = r#"<media:player url="https://a.example/embed"/>"#;
    let nested = r#"<media:player url="https://a.example/embed"><b/></media:player>"#;
    let found = Some((EPISODE.to_string(), None));
    for player in [player, nested] {
        let file =
            format!(r#"<media:content url="{EPISODE}" type="audio/mpeg">{player}</media:content>"#);
        for item in [
            file.clone(),
            format!("<media:group>{file}</media:group>"),
            format!(r#"{file}<enclosure url="{EPISODE}" type="audio/mpeg"/>"#),
        ] {
            assert_eq!(audio(rss_item(&item)), found, "{item}");
        }
        let alone = format!(r#"<media:content type="audio/mpeg">{player}</media:content>"#);
        assert_eq!(audio(rss_item(&alone)), None);
        let picture = format!(
            r#"<media:content url="https://a.example/a.png" type="image/png">{player}</media:content>"#
        );
        let image = rss_item(&picture).metadata.image.unwrap().value;
        assert_eq!(image, url("https://a.example/a.png"));
    }
}

#[test]
fn only_audio_is_taken() {
    let taken = |files: &[(&str, &str)]| {
        let written = |start: &str| -> String {
            let elements = files.iter().map(|(link, kind)| match *kind {
                "" => format!(r#"<{start}="{link}"/>"#),
                kind => format!(r#"<{start}="{link}" type="{kind}"/>"#),
            });
            elements.collect()
        };
        let of_rss = audio(rss_item(&written("enclosure url"))).map(|audio| audio.0);
        let links = written(r#"link rel="enclosure" href"#);
        let of_atom = audio(only(&atom(&format!("<entry><id>1</id>{links}</entry>"))));
        assert_eq!(of_rss, of_atom.map(|audio| audio.0), "{files:?}");
        let files = files
            .iter()
            .map(|(link, kind)| serde_json::json!({ "url": link, "mime_type": kind }).to_string());
        let files = files.collect::<Vec<_>>().join(",");
        assert_eq!(of_rss, json_audio(&files).map(|audio| audio.0), "{files}");
        of_rss
    };
    let (one, two) = ("https://a.example/one", "https://a.example/two");
    let (named, picture) = ("https://a.example/a.MP3?x=1", "https://a.example/a.png");
    let long: &str = &format!("https://a.example/{}", "a".repeat(8_192));
    for (files, expected) in [
        (vec![(long, "audio/mpeg"), (two, "audio/mpeg")], Some(two)),
        (vec![(one, "audio/mpeg"), (two, "audio/mpeg")], Some(one)),
        (
            vec![(picture, "image/png"), (two, "Audio/x-m4a")],
            Some(two),
        ),
        // One that says what it is counts before one that only looks like it.
        (vec![(named, ""), (two, "audio/mpeg")], Some(two)),
        (vec![(one, ""), (named, "")], Some(named)),
        (vec![(named, "application/octet-stream")], Some(named)),
        (vec![(named, "nonsense")], Some(named)),
        (vec![(one, ""), (picture, "")], None),
        (vec![(named, "image/png")], None),
        (vec![(named, "application/pdf")], None),
        (vec![(named, "video/mp4")], None),
        (vec![(named, "text/html")], None),
        (vec![("file:///etc/a.mp3", "audio/mpeg")], None),
        (vec![("data:audio/mpeg,x", "audio/mpeg")], None),
        (vec![("javascript:a.mp3", "audio/mpeg")], None),
        (
            vec![("file:///a.mp3", "audio/mpeg"), (two, "audio/mpeg")],
            Some(two),
        ),
        // The feed itself, whose address may be a secret.
        (vec![(FEED, "audio/mpeg")], None),
        (vec![], None),
    ] {
        assert_eq!(taken(&files).as_deref(), expected, "{files:?}");
    }
    for ending in ["mp3", "m4a", "aac", "ogg", "opus", "wav", "flac"] {
        let link = format!("https://a.example/a.{ending}");
        assert_eq!(taken(&[(&link, "")]), Some(link.clone()));
    }
    for name in ["mp3", "a.mp3.exe", "a.mp4", "a.mp3/", "?a.mp3", "#a.mp3"] {
        let link = format!("https://a.example/{name}");
        assert_eq!(taken(&[(&link, "")]), None, "{name}");
    }
    let login = r#"<enclosure url="https://ana:secret@a.example/1.mp3" type="audio/mpeg"/>"#;
    let without = Some(("https://a.example/1.mp3".to_string(), None));
    assert_eq!(audio(rss_item(login)), without);
    // Nothing that it could be relative to.
    let lost = r#"<enclosure xml:base="data:,x" url="1.mp3" type="audio/mpeg"/>"#;
    assert_eq!(audio(rss_item(lost)), None);
    // A page among the files of a JSON Feed is not the article.
    let page =
        r#"{"id": "1", "attachments": [{"url": "https://a.example/", "mime_type": "text/html"}]}"#;
    assert_eq!(only(&json(page)).link, None);
    // The usual links of an entry are no files.
    let item = only(&atom(
        r#"<entry><id>1</id><link href="https://a.example/a.mp3"/></entry>"#,
    ));
    assert_eq!(audio(item), None);
}

#[test]
fn a_false_duration_is_dropped() {
    let week = 7 * 24 * 3_600;
    for (written, expected) in [
        ("3723", Some(3_723)),
        (" 62:03 ", Some(3_723)),
        ("01:02:03.9", Some(3_723)),
        ("59.5", Some(59)),
        ("<![CDATA[1:02:03]]>", Some(3_723)),
        ("168:00:00", Some(week)),
        ("168:00:01", None),
        ("604801", None),
        ("99999999999999999999999", None),
        ("99999999999999999999999:00:00", None),
        ("0", None),
        ("-5", None),
        ("-1:02:03", None),
        ("&#45;5", None),
        ("", None),
        ("NaN", None),
        ("inf", None),
        ("1e3", None),
        ("about 12 minutes", None),
        ("1:2:3", None),
        ("1:02:03:04", None),
        ("12:34.5", None),
        (":30", None),
        ("5<b>9</b>", None),
        ("59:59", Some(3_599)),
        ("12:60", None),
        ("1:60:00", None),
        ("99:99:99", None),
    ] {
        let item = rss_item(&format!(
            r#"<enclosure url="{EPISODE}" type="audio/mpeg"/>
            <itunes:duration>{written}</itunes:duration>"#
        ));
        let expected = Some((EPISODE.to_string(), expected));
        assert_eq!(audio(item), expected, "{written}");
    }
    for (written, expected) in [
        ("604800", Some(week)),
        ("604801", None),
        ("-5", None),
        ("1e300", None),
        ("0", None),
        (r#""NaN""#, None),
        (r#""long""#, None),
        ("[5]", None),
        ("null", None),
    ] {
        let file = format!(
            r#"{{"url": "{EPISODE}", "mime_type": "audio/mpeg", "duration_in_seconds": {written}}}"#
        );
        let expected = Some((EPISODE.to_string(), expected));
        assert_eq!(json_audio(&file), expected, "{written}");
    }
    let media = |duration: &str| {
        let kind = r#"type="audio/mpeg""#;
        audio(rss_item(&format!(
            r#"<media:content url="{EPISODE}" {kind} duration="{duration}"/>"#
        )))
    };
    for duration in ["604801", "-5", "x", "18446744073709551615"] {
        assert_eq!(media(duration), Some((EPISODE.to_string(), None)));
    }
}

/// `feed-rs` leaves out the picture beside a duration of iTunes when there is nothing else of iTunes. The
/// title that keeps the duration also keeps the picture, and stands only where it is needed.
#[test]
fn an_episode_with_a_duration_keeps_its_cover() {
    let cover = r#"<itunes:image href="https://a.example/cover.png"/>"#;
    let image = |time: &str| {
        let item = rss_item(&format!("{cover}{time}"));
        item.metadata.image.map(|image| image.value.to_string())
    };
    let time = "<itunes:duration>62:03</itunes:duration>";
    let expected = Some("https://a.example/cover.png".to_string());
    assert_eq!(image(time), expected);
    let without = image("");
    for time in [
        "<duration>62:03</duration>",
        "<media:duration>62:03</media:duration>",
        r#"<itunes:duration xmlns:itunes="https://other.example/">62:03</itunes:duration>"#,
    ] {
        assert_eq!(image(time), without, "{time}");
    }
}

/// The last one counts, and the feed is read as if it had only that.
#[test]
fn an_item_with_two_lists_of_files_stays() {
    let file = |n: u8| {
        format!(
            r#""attachments": [{{"url": "https://a.example/{n}.mp3", "mime_type": "audio/mpeg"}}]"#
        )
    };
    let twice = format!(r#"{{"id": "1", {}, "title": "One", {}}}"#, file(1), file(2));
    let feed = parse(&json(&format!(r#"{twice}, {{"id": "2", {}}}"#, file(3)))).unwrap();
    assert_eq!(feed.items[0].metadata.title, text("One"));
    let found: Vec<_> = feed.items.into_iter().map(audio).collect();
    let expected = [2, 3].map(|n| Some((format!("https://a.example/{n}.mp3"), None)));
    assert_eq!(found, expected);
}

#[test]
fn thousands_of_files_do_not_make_a_feed_slow() {
    let file = r#"<enclosure url="https://a.example/a.png" type="image/png"/>"#.repeat(200);
    let last = format!(r#"<enclosure url="{EPISODE}" type="audio/mpeg"/>"#);
    let items = format!("<item>{file}{last}</item>").repeat(500);
    let feed = quickly(|| parse(&rss(&items))).unwrap();
    assert_eq!(feed.items.len(), 500);
    // Beyond the first hundred nothing is read.
    assert!(feed.items.iter().all(|item| item.audio.is_none()));
    let file = r#"{"url": "https://a.example/a.png", "mime_type": "image/png"},"#.repeat(200);
    let last = format!(r#"{{"url": "{EPISODE}", "mime_type": "audio/mpeg"}}"#);
    let items = vec![format!(r#"{{"attachments": [{file}{last}]}}"#); 500].join(",");
    let feed = quickly(|| parse(&json(&items))).unwrap();
    assert_eq!(feed.items.len(), 500);
    assert!(feed.items.iter().all(|item| item.audio.is_none()));
}

#[test]
fn the_address_of_an_episode_is_in_no_log() {
    let item = rss_item(&format!(
        r#"<enclosure url="{EPISODE}" type="audio/mpeg"/>"#
    ));
    assert_eq!(item.audio.as_ref().unwrap().url, url(EPISODE));
    let shown = format!("{item:?}");
    assert!(
        shown.contains("Audio") && !shown.contains("token"),
        "{shown}"
    );
}

#[test]
fn scripts_never_reach_blocks() {
    let script = "<p>Before</p><script>alert(1)</script><img src=x onerror=alert(2)>";
    let escaped = script.replace('<', "&lt;");
    let bodies = [
        rss(&format!(
            "<item><content:encoded><![CDATA[{script}]]></content:encoded></item>"
        )),
        rss(&format!(
            "<item><description>{escaped}</description></item>"
        )),
        atom(&format!(
            r#"<entry><content type="html">{escaped}</content></entry>"#
        )),
        atom(
            r#"<entry><content type="xhtml"><div><p>Before</p><script>alert(1)</script></div></content></entry>"#,
        ),
        json(&format!(r#"{{"id": "1", "content_html": "{script}"}}"#)),
    ];
    for body in bodies {
        let item = only(&body);
        assert_eq!(plain_text(&item.blocks), "Before", "{body}");
        assert!(!format!("{:?}", item.blocks).contains("alert"), "{body}");
    }
}

#[test]
fn external_entities_are_not_read() {
    let body = format!(
        r#"<?xml version="1.0"?><!DOCTYPE rss [<!ENTITY xxe SYSTEM "file:///etc/passwd">]>{}"#,
        rss("<item><title>a &xxe; b</title><description>c &xxe; d</description></item>")
            .replace(r#"<?xml version="1.0"?>"#, "")
    );
    let feed = format!("{:?}", parse(&body).unwrap());
    assert!(!feed.contains("root:") && !feed.contains("/bin/"), "{feed}");
}

#[test]
fn nested_entities_are_not_expanded() {
    let mut entities = String::from(r#"<!ENTITY a0 "lol">"#);
    for n in 1..30 {
        let previous = format!("&a{};", n - 1).repeat(10);
        entities += &format!(r#"<!ENTITY a{n} "{previous}">"#);
    }
    let body = format!(
        "<!DOCTYPE rss [{entities}]><rss version=\"2.0\"><channel><title>T</title>\
        <item><description>&a29;</description></item></channel></rss>"
    );
    let feed = quickly(|| parse(&body)).unwrap();
    assert!(plain_text(&feed.items[0].blocks).len() < 100);
}

// Encoding

#[test]
fn a_declared_encoding_is_not_applied_twice() {
    for start in ["", "\u{feff}", "\n  ", "<!-- x -->\n"] {
        for encoding in ["ISO-8859-1", "utf-16", "windows-1252"] {
            let body = format!(
                r#"{start}<?xml version="1.0" encoding="{encoding}"?><rss version="2.0"><channel>
                <title>Año</title><item><title>Mañana</title></item></channel></rss>"#
            );
            let feed = parse(&body).unwrap();
            assert_eq!(feed.title, "Año", "{encoding}");
            assert_eq!(feed.items[0].metadata.title, text("Mañana"));
        }
    }
}

// Limits

#[test]
fn only_the_first_500_items_are_read() {
    let many = |write: fn(usize) -> String| (0..600).map(write).collect::<String>();
    let items = many(|n| format!(r#"{{"id": "{n}"}},"#));
    let bodies = [
        rss(&many(|n| format!("<item><guid>{n}</guid></item>"))),
        atom(&many(|n| format!("<entry><id>{n}</id></entry>"))),
        json(items.trim_end_matches(',')),
    ];
    for body in bodies {
        let feed = parse(&body).unwrap();
        assert_eq!(feed.items.len(), 500);
        assert_eq!(feed.items[499].key, "499");
    }
}

#[test]
fn what_follows_too_many_items_is_still_read() {
    let items = "<item><guid>1</guid></item><item/>".repeat(300);
    let feed = parse(&rss(&format!("{items}<link>https://a.example/</link>"))).unwrap();
    assert_eq!(feed.items.len(), 500);
    assert_eq!(feed.site, Some(url("https://a.example/")));
}

#[test]
fn very_many_empty_items_are_cheap() {
    let body = rss(&"<item/>".repeat(200_000));
    assert_eq!(quickly(|| parse(&body)).unwrap().items.len(), 500);
}

/// `feed-rs` reads these with recursion: 5,000 levels end the whole process.
#[test]
fn nested_podcast_categories_are_refused() {
    const ITUNES: &str = "http://www.itunes.com/dtds/podcast-1.0.dtd";
    let levels = 60_000;
    let nest = |open: &str, close: &str| rss(&(open.repeat(levels) + &close.repeat(levels)));
    let named = "<itunes:category text='a'>";
    let itunes = |open: &str| nest(open, "</itunes:category>");
    let bodies = [
        itunes(named),
        // Closing tags that do not count.
        itunes(&format!("{named}<!--</itunes:category>-->")),
        itunes(&format!("{named}<![CDATA[</itunes:category>]]>")),
        itunes("<itunes:category text='</itunes:category>'>"),
        itunes(&format!("{named}<?x </itunes:category>?>")),
        nest(
            &format!("<category xmlns='{ITUNES}' text='a'>"),
            "</category>",
        ),
        rss(&named.repeat(levels)),
    ];
    for body in bodies {
        assert_eq!(quickly(|| parse(&body)), Err(SourceError::Malformed));
    }
    let normal = "<itunes:category text='Arts'><itunes:category text='Books'/></itunes:category>";
    assert!(parse(&rss(normal)).is_ok());
}

/// `feed-rs` copies the feed's authors into every item: 37 KB became 531 MB.
#[test]
fn many_authors_and_items_stay_cheap() {
    let authors = |n| {
        (0..n)
            .map(|n| format!(r#"{{"name": "Name {n}"}}"#))
            .collect::<Vec<_>>()
            .join(",")
    };
    let items = vec!["{}"; 20_000].join(",");
    let json = format!(
        r#"{{"version": "https://jsonfeed.org/version/1.1", "title": "T",
        "authors": [{}], "items": [{{"authors": [{}]}}, {items}]}}"#,
        authors(20_000),
        authors(20_000),
    );
    let feed = quickly(|| parse(&json)).unwrap();
    assert_eq!(feed.items.len(), 500);
    for item in [&feed.items[0], &feed.items[499]] {
        assert_eq!(item.metadata.authors.as_ref().unwrap().value.len(), 20);
    }

    let author = "<author><name>A</name></author>".repeat(20_000);
    let body = atom(&(author + &"<entry/>".repeat(20_000)));
    assert_eq!(quickly(|| parse(&body)).unwrap().items.len(), 500);
}

#[test]
fn deep_markup_and_long_dates_stay_cheap() {
    let deep = "<x>".repeat(50_000) + &"</x>".repeat(50_000);
    let bodies = [
        rss(&deep),
        rss(&format!("<item><description>{deep}</description></item>")),
        rss(&format!(
            "<item><pubDate>{}</pubDate></item>",
            "Jan 1 ".repeat(500_000)
        )),
    ];
    for body in bodies {
        let _ = quickly(|| parse(&body));
    }
}

/// `feed-rs` copies an item's media text into each group: 280 KB can become 1.3 GB.
#[test]
fn only_the_first_media_groups_are_read() {
    let item = |groups: usize| {
        let empty = "<media:group/>".repeat(groups);
        let last = r#"<media:group><media:thumbnail url="https://a.example/a.png"/></media:group>"#;
        rss_item(&format!("{empty}{last}<title>After</title>"))
    };
    assert!(item(15).metadata.image.is_some());
    assert_eq!(item(16).metadata.image, None);
    assert_eq!(item(16).metadata.title, text("After"));

    // An item inside another does not start a new count.
    let groups = "<media:group/>".repeat(10);
    let last = r#"<media:group><media:thumbnail url="https://a.example/a.png"/></media:group>"#;
    let entry = only(
        &atom(&format!("<entry>{groups}<item/>{groups}{last}</entry>")).replace(
            "<feed ",
            r#"<feed xmlns:media="http://search.yahoo.com/mrss/" "#,
        ),
    );
    assert_eq!(entry.metadata.image, None);
}

/// `quick-xml` compares a repeated attribute with all before it.
#[test]
fn many_attributes_stay_cheap() {
    let different: String = (0..15_000).map(|n| format!("a{n}='' ")).collect();
    let same = "zz='' ".repeat(30_000);
    let item = quickly(|| rss_item(&format!("<title {different}{same}>One</title>")));
    assert_eq!(item.metadata.title, text("One"));
}

/// `feed-rs` compares each file with all others in the item.
#[test]
fn many_files_in_an_item_stay_cheap() {
    let files: String = (0..60_000)
        .map(|n| format!(r#"<enclosure url="https://a.example/{n}"/>"#))
        .collect();
    let media = r#"<media:content url="https://a.example/a.png" type="image/png"/>"#;
    let item = quickly(|| rss_item(&format!("{media}{files}")));
    assert!(item.metadata.image.is_some());
}

#[test]
fn json_that_nobody_reads_is_ignored() {
    let list = format!("[{}0]", r#"{"":0},"#.repeat(100_000));
    let body = format!(
        r#"{{"version": "https://jsonfeed.org/version/1", "_x": {list},
        "items": [{{"id": "1", "_y": {list}, "tags": null}}]}}"#
    );
    let feed = quickly(|| parse(&body)).unwrap();
    assert_eq!(feed.title, "");
    assert_eq!(feed.items[0].key, "1");
}

// Keys

#[test]
fn items_without_an_id_get_a_stable_key() {
    let body = rss(
        "<item><title>One</title><pubDate>2026-12-27</pubDate></item>\
         <item><title>Two</title></item>\
         <item><description>Only text</description></item>\
         <item><link>https://a.example/1?utm_source=x</link></item>\
         <item><guid> </guid><link>https://a.example/2</link></item>",
    );
    let keys = |body: &str| -> Vec<String> {
        let items = parse(body).unwrap().items;
        items.into_iter().map(|item| item.key).collect()
    };
    let first = keys(&body);
    assert_eq!(first, keys(&body));
    assert!(first.iter().all(|key| !key.is_empty()));
    let mut distinct = first.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), 5, "{first:?}");
    assert_eq!(first[3], "https://a.example/1");
}

#[test]
fn an_id_that_is_no_address_is_repeated_like_others() {
    let items = "<item><guid>z</guid><title>One</title></item>\
        <item><guid isPermaLink='false'>z</guid><title>Two</title></item>";
    let items = parse(&rss(items)).unwrap().items;
    assert_eq!(items[0].key, "z One");
    assert_eq!(items[1].key, "z Two");
}

/// The keys of items with this ID, link, title and date.
fn keys_of(items: &[[&str; 4]]) -> Vec<String> {
    let items = items.iter().map(|[id, link, title, date]| {
        let part = |name: &str, text: &str| match text {
            "" => String::new(),
            text => format!("<{name}>{text}</{name}>"),
        };
        let parts = [
            part("guid", id),
            part("link", link),
            part("title", title),
            part("pubDate", date),
        ];
        format!("<item>{}</item>", parts.concat())
    });
    let items = parse(&rss(&items.collect::<String>())).unwrap().items;
    items.into_iter().map(|item| item.key).collect()
}

#[test]
fn a_shared_id_or_link_gets_only_what_tells_items_apart() {
    let page = "https://a.example/show";
    let other = "https://a.example/2";
    let day = "2026-12-27T10:00:00Z";
    let next = "2026-12-28T10:00:00Z";
    for (items, expected) in [
        // An item that is alone keeps its key when its title changes.
        (vec![["g", page, "One", day]], vec!["g".to_string()]),
        (vec![["", page, "One", day]], vec![page.into()]),
        (
            vec![["g", page, "One", day], ["g", other, "One", day]],
            vec![format!("g {page}"), format!("g {other}")],
        ),
        (
            vec![["g", page, "One", day], ["g", page, "Two", day]],
            vec![format!("g {page} One"), format!("g {page} Two")],
        ),
        (
            vec![["", page, "One", day], ["", page, "Two", day]],
            vec![format!("{page} One"), format!("{page} Two")],
        ),
        (
            vec![["g", "", "One", day], ["g", "", "Two", day]],
            vec!["g One".into(), "g Two".into()],
        ),
        (
            vec![["", page, "One", day], ["", page, "One", next]],
            vec![format!("{page} One {day}"), format!("{page} One {next}")],
        ),
        // Only the items that need more get it.
        (
            vec![
                ["g", page, "One", day],
                ["g", page, "Two", day],
                ["g", other, "Three", day],
                ["h", page, "Four", day],
            ],
            vec![
                format!("g {page} One"),
                format!("g {page} Two"),
                format!("g {other}"),
                "h".into(),
            ],
        ),
    ] {
        assert_eq!(keys_of(&items), expected);
    }
}

#[test]
fn entries_without_title_are_told_apart_by_their_whole_text() {
    let start = "The same words begin each of these notes. ".repeat(10);
    let entry = |date: &str, end: &str| {
        format!(
            "<item><link>https://a.example/notes</link>{date}\
             <description>{start}{end}</description></item>"
        )
    };
    let day = "<pubDate>21 Dec 2026 08:00:00 GMT</pubDate>";
    for date in ["", day] {
        let notes = [entry(date, "One"), entry(date, "Two"), entry(date, "Two")].concat();
        let keys = || {
            let items = parse(&rss(&notes)).unwrap().items;
            items.into_iter().map(|item| item.key).collect::<Vec<_>>()
        };
        let found = keys();
        assert_eq!(found, keys());
        assert_ne!(found[0], found[1]);
        // Nothing tells these apart, so they are one article.
        assert_eq!(found[1], found[2]);
    }
    // The date is enough.
    let dated = [entry(day, "One"), entry("", "Two")].concat();
    let dated = parse(&rss(&dated)).unwrap().items;
    assert!(dated[0].key.ends_with("2026-12-21T08:00:00Z"));
}

#[test]
fn keys_have_a_limit_and_stay_different() {
    let long = "ñ".repeat(500_000);
    let key = |guid: &str| rss_item(&format!("<guid>{guid}</guid>")).key;
    let keys = [
        key(&format!("{long}1")),
        key(&format!("{long}2")),
        key(&format!("{long}ñ1")),
    ];
    assert!(keys.iter().all(|key| key.len() <= 500));
    assert!(keys[0] != keys[1] && keys[0] != keys[2]);
}

#[test]
fn a_whole_feed_keeps_only_so_much() {
    let path = "q".repeat(470);
    let images = "<img src=x>".repeat(140);
    let item = |n| {
        format!(
            "<item><title>Item {n}</title><link>https://a.example/{path}/{n}</link>
            <description><![CDATA[<p>Text</p>{images}]]></description></item>"
        )
    };
    let items: String = (0..500).map(item).collect();
    let items = parse(&rss(&items)).unwrap().items;
    assert_eq!(items.len(), 500);
    let mut size = 0;
    for (n, item) in items.iter().enumerate() {
        assert_eq!(item.metadata.title, text(&format!("Item {n}")));
        assert!(item.link.is_some());
        size += serde_json::to_vec(&item.blocks).unwrap().len();
    }
    assert!(size <= 40_000_000, "{size}");
    // Images go first, and the page may have what is missing.
    assert_eq!(items[0].blocks.len(), 141);
    let last = &items[499];
    assert_eq!(last.blocks, [paragraph(0, "Text")]);
    assert!(last.is_excerpt);
}

// What is not a feed

#[test]
fn a_page_is_not_a_feed() {
    for body in [
        "",
        "hello",
        "<!DOCTYPE html><html><head><title>x</title></head><body><p>Hi<br></body></html>",
        "<!doctype html><script>if (a<b && c>d) { x = '<rss>' }</script>",
        "<html><body><!-- unfinished",
        "<?xml version=\"1.0\"?><urlset><url/></urlset>",
        "<",
        "{}",
        "{ broken",
        r#"{"version": "2.0", "title": "an API", "items": []}"#,
        "[1, 2]",
    ] {
        assert_eq!(parse(body), Err(SourceError::NotAFeed), "{body}");
    }
}

#[test]
fn a_broken_feed_is_malformed() {
    for body in [
        "<rss version=\"2.0\"><channel><title>T</title><item><title>cut o",
        "<rss version=\"2.0\"><channel><item></wrong></item></channel></rss>",
        "<rss><![CDATA[ never closed",
        "<rss version=\"2.0\"></rss>",
        r#"{"version": "https://jsonfeed.org/version/1", "title": "T", "items": [{"#,
    ] {
        assert_eq!(parse(body), Err(SourceError::Malformed), "{body}");
    }
}

/// Pieces of feeds in random order: no panic, and only safe links.
#[test]
fn random_feeds_do_not_panic() {
    const PIECES: [&str; 28] = [
        "<rss version='2.0'>",
        "</rss>",
        "<channel>",
        "</channel>",
        "<item>",
        "</item>",
        "<item/>",
        "<feed>",
        "</feed>",
        "<entry>",
        "</entry>",
        "<title>",
        "</title>",
        "<link>",
        "</link>",
        "<link href='javascript:x'/>",
        "<content type='html'>",
        "</content>",
        "<![CDATA[",
        "]]>",
        "<!--",
        "-->",
        "&lt;a href='file:///x'>",
        "&#0;",
        "&",
        "ñ",
        "<?xml encoding='utf-16'?>",
        "<category term='a'",
    ];
    let mut seed: u64 = 7;
    let mut next = |max: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % max as u64) as usize
    };
    let mut parsed = 0;
    for _ in 0..5_000 {
        let pieces: String = (0..next(12)).map(|_| PIECES[next(PIECES.len())]).collect();
        for body in [pieces.clone(), rss(&pieces), atom(&pieces)] {
            if let Ok(feed) = parse(&body) {
                parsed += 1;
                let shown = format!("{feed:?}");
                assert!(!shown.contains("scheme: \"file\""), "{body}");
                assert!(!shown.contains("scheme: \"javascript\""), "{body}");
            }
        }
    }
    assert!(parsed > 100, "{parsed}");
}

// Finding feeds in a page

#[test]
fn discover_finds_feed_links_in_page_order() {
    let html = r#"<html><head>
        <link rel="stylesheet" href="/style.css">
        <link rel="alternate" type="application/rss+xml" href="/feed.xml">
        <link rel="alternate" hreflang="es" href="/es/">
        <link rel="ALTERNATE home" type="Application/Atom+XML; charset=utf-8" href="https://b.example/atom">
        <link rel="alternate" type="application/json" href="/wp-json/1">
        <link rel="alternate" type="application/feed+json" href="feed.json">
        <link rel="alternate" type="application/rss+xml" href="/feed.xml">
        <link rel="alternate" type="application/rss+xml" href="javascript:alert(1)">
        <link rel="alternate" type="application/rss+xml" href="file:///etc/passwd">
        <link rel="alternate" type="application/rss+xml">
        </head><body></body></html>"#;
    let found = discover(html, &url("https://a.example/blog/"));
    let expected = [
        "https://a.example/feed.xml",
        "https://b.example/atom",
        "https://a.example/blog/feed.json",
    ];
    assert_eq!(found[..3], expected.map(url));
}

#[test]
fn discover_uses_the_pages_base() {
    let html =
        r#"<base href="/news/"><link rel="alternate" type="application/rss+xml" href="rss">"#;
    let found = discover(html, &url("https://a.example/x/y"));
    assert_eq!(found[0], url("https://a.example/news/rss"));
}

#[test]
fn discover_is_safe_with_hostile_pages() {
    let base = url("https://a.example/");
    let common = COMMON.map(|path| base.join(path).unwrap());
    assert_eq!(quickly(|| discover(&"<div>".repeat(50_000), &base)), common);
    let many: String = (0..20_000)
        .map(|n| format!(r#"<link rel="alternate" type="application/rss+xml" href="/{n}">"#))
        .collect();
    assert_eq!(quickly(|| discover(&many, &base)).len(), 20 + COMMON.len());
    let links =
        r#"<a class="rss" href="javascript:x">x</a><a href="/feedback">x</a>"#.repeat(10_000);
    assert_eq!(quickly(|| discover(&links, &base)), common);
}

/// Tried when a page names no feed.
const COMMON: [&str; 5] = ["/feed", "/rss", "/index.xml", "/feed.xml", "/atom.xml"];

#[test]
fn discover_accepts_the_general_xml_types() {
    for kind in ["text/xml", "application/xml"] {
        let html = format!(r#"<link rel="alternate" type="{kind}" href="/f">"#);
        let found = discover(&html, &url("https://a.example/"));
        assert_eq!(found[0], url("https://a.example/f"), "{kind}");
    }
}

#[test]
fn discover_knows_links_that_look_like_feeds() {
    let base = url("https://a.example/");
    let found = |link: &str| discover(link, &base).len() > COMMON.len();
    for link in [
        r#"<a href="/x" class="icon-rss">x</a>"#,
        r#"<a href="/x" title="Our RSS">x</a>"#,
        r#"<a href="/x" rel="feed">x</a>"#,
        r#"<a href="https://feeds.b.example/c">x</a>"#,
        r#"<a href="/tag/atom.php">x</a>"#,
    ] {
        assert!(found(link), "{link}");
    }
    for link in [
        r#"<a href="/feedback">x</a>"#,
        r##"<a href="#feed">x</a>"##,
        r#"<a href="/x">RSS</a>"#,
    ] {
        assert!(!found(link), "{link}");
    }
}

#[test]
fn links_in_a_page_leave_tries_for_common_addresses() {
    let links: String = (0..50)
        .map(|n| format!(r#"<a class="feed-item" href="/post/{n}">x</a>"#).repeat(2))
        .collect();
    let found = discover(&links, &url("https://a.example/"));
    let expected = ["/post/0", "/post/1", "/feed", "/rss", "/index.xml"];
    let expected = expected.map(|path| url("https://a.example/").join(path).unwrap());
    assert_eq!(found[..5], expected);
}

#[test]
fn discover_then_looks_at_links_and_common_addresses() {
    let html = r#"<body>
        <a href="/about">About</a>
        <a href="/index.xml" class="icon-rss" rel="nofollow"></a>
        <a href="/a" title="Our RSS">x</a>
        <link rel="alternate" type="application/rss+xml" href="/declared">
        </body>"#;
    let found = discover(html, &url("https://a.example/blog/page?x=1"));
    let expected = [
        "https://a.example/declared",
        "https://a.example/index.xml",
        "https://a.example/a",
        "https://a.example/feed",
        "https://a.example/rss",
        "https://a.example/feed.xml",
        "https://a.example/atom.xml",
    ];
    assert_eq!(found, expected.map(url));
}

// The picture of the feed itself

#[test]
fn a_feed_names_its_picture() {
    let picture = "https://site.example/a.png";
    let json = |field: &str| {
        format!(
            r#"{{"version": "https://jsonfeed.org/version/1.1", "title": "T", {field}, "items": []}}"#
        )
    };
    for body in [
        rss("<image><url>https://site.example/a.png</url><title>T</title></image>"),
        // Relative to the address of the feed.
        rss("<image><url>/a.png</url></image>"),
        rss(r#"<itunes:image href="https://site.example/a.png"/>"#),
        atom("<logo>https://site.example/a.png</logo>"),
        atom("<icon>https://site.example/a.png</icon>"),
        // The logo is the larger one.
        atom("<icon>https://site.example/b.ico</icon><logo>https://site.example/a.png</logo>"),
        json(r#""icon": "https://site.example/a.png""#),
        json(r#""favicon": "https://site.example/a.png""#),
        json(r#""favicon": "https://site.example/b.ico", "icon": "https://site.example/a.png""#),
        // The login of the user is only for the feed.
        rss("<image><url>https://user:secret@site.example/a.png</url></image>"),
    ] {
        assert_eq!(parse(&body).unwrap().picture, Some(url(picture)), "{body}");
    }
}

/// Medium gives its own logo to whoever has none, also on an address of their own.
#[test]
fn the_logo_of_medium_is_no_picture_of_a_feed() {
    let named = |address: &str| {
        let image = format!("<image><url>{address}</url></image>");
        parse(&rss(&image)).unwrap().picture
    };
    for host in ["cdn-images-1.medium.com/proxy", "miro.medium.com"] {
        let logo = format!("https://{host}/1*TGH72Nnw24QL3iV9IOm4VA.png");
        assert_eq!(named(&logo), None, "{logo}");
    }
    let own = "https://cdn-images-1.medium.com/proxy/1*abc.png";
    assert_eq!(named(own), Some(url(own)));
    // Another picture of the same feed still counts.
    let both = format!(
        r#"<feed xmlns="http://www.w3.org/2005/Atom"><id>a</id><title>A</title>
        <logo>https://miro.medium.com/1*TGH72Nnw24QL3iV9IOm4VA.png</logo><icon>{own}</icon></feed>"#
    );
    assert_eq!(parse(&both).unwrap().picture, Some(url(own)));
}

/// A feed can write anything there, and it must not cost its articles.
#[test]
fn a_feed_names_only_a_picture_of_the_web() {
    let long = format!("https://site.example/{}", "a".repeat(100_000));
    for address in [
        "file:///etc/passwd",
        "data:image/png;base64,AAAA",
        "javascript:alert(1)",
        "feedstone-image://localhost/a",
        "http://",
        "",
        &long,
    ] {
        for body in [
            rss(&format!(
                "<image><url>{address}</url></image><item><title>A</title></item>"
            )),
            rss(&format!(
                r#"<itunes:image href="{address}"/><item><title>A</title></item>"#
            )),
            atom(&format!(
                "<logo>{address}</logo><entry><id>1</id><title>A</title></entry>"
            )),
            format!(
                r#"{{"version": "https://jsonfeed.org/version/1", "title": "T", "icon": "{address}",
                    "items": [{{"id": "1", "title": "A"}}]}}"#
            ),
        ] {
            let feed = parse(&body).unwrap();
            assert_eq!(feed.picture, None, "{body:.200}");
            assert_eq!(feed.items.len(), 1, "{body:.200}");
        }
    }
    // One that is broken does not hide the other, and one of the wrong type costs nothing.
    let both = atom("<logo>data:,</logo><icon>https://site.example/a.png</icon>");
    let picture = Some(url("https://site.example/a.png"));
    assert_eq!(parse(&both).unwrap().picture, picture);
    let odd = r#"{"version": "https://jsonfeed.org/version/1", "title": "T", "icon": [{}],
        "items": [{"id": "1", "title": "A"}]}"#;
    let odd = parse(odd).unwrap();
    assert_eq!((odd.picture, odd.items.len()), (None, 1));
    assert_eq!(parse(&rss("")).unwrap().picture, None);
}

/// The picture of an article is not that of its feed.
#[test]
fn the_picture_of_an_item_is_not_that_of_the_feed() {
    let item = r#"<item><title>A</title><itunes:image href="https://site.example/a.png"/>
        <image><url>https://site.example/a.png</url></image></item>"#;
    assert_eq!(parse(&rss(item)).unwrap().picture, None);
}
