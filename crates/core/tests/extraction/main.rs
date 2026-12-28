//! Choosing the article in a page. These pages are written by hand: the scores on real pages come
//! from `examples/score.rs`.

mod around;
mod limits;
mod paywall;

use std::fmt::Display;
use std::thread;
use std::time::Duration;

use feedstone_core::blocks::{Block, BlockKind};
use feedstone_core::extract::ExtractError;
use feedstone_core::extract::choose::{Extracted, Mode, extract, more_complete};
use feedstone_core::extract::convert::convert_html;
use url::Url;

const FIRST: &str = "The first paragraph of the article explains, with several commas, what \
    happened in the harbour last week, and why so many people came to see it.";
const MIDDLE: &str = "The middle paragraph goes on with the story, names the people who were \
    there, and gives the reader a few numbers, all of them checked twice.";
const LAST: &str = "The last paragraph closes the story, says what will happen next, and tells \
    the reader when the harbour opens again, which should be in the spring.";
/// An introduction.
const POINT: &str = "The harbour closed for a week after the storm in December";

fn page(html: &str) -> Result<Extracted, ExtractError> {
    page_in(html, Mode::Both)
}

fn page_in(html: &str, mode: Mode) -> Result<Extracted, ExtractError> {
    extract(html, &address(), mode)
}

/// Reads hostile pages side by side. The limit is generous, because tests run without optimisation,
/// and it is one of processor time, because other programs may keep the computer busy.
fn assert_fast<N: Display + Sync>(pages: &[(N, String)]) {
    thread::scope(|scope| {
        for (name, html) in pages {
            scope.spawn(move || {
                let start = own_time();
                let _ = page(html);
                let took = own_time().saturating_sub(start);
                assert!(took < Duration::from_secs(20), "{name} took {took:?}");
            });
        }
    });
}

/// How long the processor has worked for this thread.
#[cfg(unix)]
fn own_time() -> Duration {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    Duration::try_from(time).unwrap()
}

/// Other systems count the time on the clock.
#[cfg(not(unix))]
fn own_time() -> Duration {
    static START: std::sync::LazyLock<std::time::Instant> =
        std::sync::LazyLock::new(std::time::Instant::now);
    START.elapsed()
}

fn address() -> Url {
    Url::parse("https://example.com/news/harbour").unwrap()
}

/// Extracts a page with a menu, a title, `body` and a footer.
fn article(body: &str) -> Extracted {
    page(&article_page(body)).unwrap()
}

/// The page of `article`.
fn article_page(body: &str) -> String {
    format!(
        "<html><head><title>The harbour</title></head><body>\
         <nav><ul><li><a href='/'>Home</a></li><li><a href='/news'>News</a></li></ul></nav>\
         <main><article><h1>The harbour</h1>{body}</article></main>\
         <footer><p>Copyright of the example newspaper</p></footer></body></html>"
    )
}

fn paragraphs(texts: &[&str]) -> String {
    texts.iter().map(|text| format!("<p>{text}</p>")).collect()
}

/// Enough text for `dom_smoothie` to choose it without what stands before it.
fn long_text() -> String {
    paragraphs(&[FIRST, MIDDLE, LAST]).repeat(2)
}

fn has(blocks: &[Block], wanted: fn(&BlockKind) -> bool) -> bool {
    blocks.iter().any(|block| wanted(&block.kind))
}

fn from_text(text: &str) -> Extracted {
    Extracted {
        blocks: vec![],
        text: text.into(),
    }
}

#[test]
fn keeps_the_article_and_drops_what_surrounds_it() {
    let found = article(&paragraphs(&[FIRST, MIDDLE, LAST]));
    for text in [FIRST, MIDDLE, LAST] {
        assert!(found.text.contains(text), "{}", found.text);
    }
    assert!(!found.text.contains("Copyright"), "{}", found.text);
    assert!(!found.text.contains("News"), "{}", found.text);
}

#[test]
fn keeps_code_and_images_between_paragraphs() {
    let body = format!(
        "{}<pre><code>let boats = 3;</code></pre><img src='/boat.jpg' alt='A boat'>{}",
        paragraphs(&[FIRST, MIDDLE]),
        paragraphs(&[LAST])
    );
    let found = article(&body);
    assert!(has(&found.blocks, |kind| matches!(
        kind,
        BlockKind::Code { .. }
    )));
    assert!(has(&found.blocks, |kind| matches!(
        kind,
        BlockKind::Image { .. }
    )));
}

#[test]
fn double_breaks_are_the_same_as_in_a_feed() {
    let link = "<a href='/boats'>all the boats</a>";
    let around = long_text();
    for html in [
        format!("<p>It closed (see {link}.)<br><br>It opens with {link} again.</p>"),
        format!("<p>It closed (see {link}.)<br> <!-- ad --> <br/>\n<br>It opens.<br>Soon.</p>"),
        format!("<p><b>It closed (see {link}.)<br><br>It opens</b> with {link}.</p>"),
        "<p><br><br>It closed.<br><br>It opens.<br><br></p>".into(),
        // The library removes these before it looks for double breaks.
        format!("<p>It closed (see {link}.)<br><script>ad()</script><br>It opens with {link}.</p>"),
        format!("<p>It closed (see {link}.)<br><style>a {{}}</style><br>It opens with {link}.</p>"),
        // A poem.
        "<p>The sea is wide<br>and grey<br><br>The boats are small<br>and gone</p>".into(),
        "<p>Type <code>open<br><br>close</code> and wait.</p>".into(),
        "<pre>open<br><br>close</pre>".into(),
        "<address>The harbour<br><br>Example street</address>".into(),
    ] {
        let kinds =
            |blocks: Vec<Block>| -> Vec<_> { blocks.into_iter().map(|block| block.kind).collect() };
        let body = format!("{around}{html}{around}");
        let feed = kinds(convert_html(&body, &address()));
        assert_eq!(kinds(article(&body).blocks), feed, "{html}");
    }
}

/// Old pages have the whole article in one cell. There the breaks have to become paragraphs.
#[test]
fn an_article_with_double_breaks_in_a_table_is_found() {
    let text = [FIRST, MIDDLE, LAST].join("<br><br>");
    let found = article(&format!("<table><tr><td>{text}</td></tr></table>"));
    assert_eq!(found.text, [FIRST, MIDDLE, LAST].join("\n"));
}

#[test]
fn comments_in_another_table_do_not_replace_the_article() {
    let text = [FIRST, MIDDLE, LAST].repeat(2).join("<br><br>");
    let comment = "I was there too, with my family, and it was a cold day, but a good one.";
    let comments = paragraphs(&[comment; 6]);
    for cell in ["td", "th"] {
        let found = page(&format!(
            "<html><head><title>The harbour</title></head><body>\
             <table><tr><{cell}><p>{text}</p></{cell}></tr></table>\
             <table><tr><td>{comments}</td></tr></table></body></html>"
        ))
        .unwrap();
        for part in [FIRST, MIDDLE, LAST] {
            assert!(found.text.contains(part), "{cell}: {}", found.text);
        }
    }
}

/// A page whose title and `introduction` stand apart from the text, so `dom_smoothie` alone
/// loses them.
fn with_introduction(introduction: &str) -> Extracted {
    let text = long_text();
    let html = format!(
        "<html><head><title>The harbour</title></head><body><h1>Example news</h1>\
         <div class='header'><h1>The harbour</h1>{introduction}</div>\
         <div class='text'>{text}</div></body></html>"
    );
    let alone = page_in(&html, Mode::SmoothieOnly).unwrap();
    assert!(alone.text.starts_with(FIRST), "{}", alone.text);
    page(&html).unwrap()
}

#[test]
fn keeps_an_introduction_list_after_the_title() {
    let found = with_introduction(&format!(
        "<ul><li>{POINT}</li><li>It opens in spring</li></ul>\
         <ul><li><a href='/a'>Other stories about harbours, boats and the sea</a></li></ul>\
         <p>By A. Writer</p>"
    ));
    let expected = format!("{POINT}\nIt opens in spring\n{FIRST}");
    assert!(found.text.starts_with(&expected), "{}", found.text);
    assert!(matches!(found.blocks[0].kind, BlockKind::List { .. }));
    // Every block has its own ID, in reading order.
    assert!(found.blocks.windows(2).all(|pair| pair[0].id < pair[1].id));
}

#[test]
fn keeps_an_introduction_only_once() {
    let found = with_introduction(&paragraphs(&[POINT, POINT]));
    assert_eq!(found.text.matches(POINT).count(), 1, "{}", found.text);
}

#[test]
fn leaves_out_a_caption_without_its_image() {
    let caption = "The harbour on the morning after the storm, seen from the old bridge";
    let found = with_introduction(&format!(
        "<figure><img src='/boat.jpg'><figcaption>{caption}</figcaption></figure>"
    ));
    assert!(found.text.starts_with(FIRST), "{}", found.text);
}

#[test]
fn an_introduction_brings_nothing_from_the_rest_of_the_page() {
    let html = format!(
        "<body><h1>The harbour</h1><p>{POINT}</p><div class='text'>{}<p>Its area is \
         <math><mi>x</mi></math> today.</p></div><footer><math><mi>y</mi></math></footer></body>",
        long_text()
    );
    let found = page(&html).unwrap();
    let expected = format!("{POINT}\n{FIRST}\n");
    assert!(found.text.starts_with(&expected), "{}", found.text);
}

#[test]
fn drops_junk_inside_lists_and_quotes() {
    let body = format!(
        "{}<ul><li>Publicidad</li><li>A real item in the list</li></ul>\
         <blockquote><p>Advertisement</p></blockquote>{}",
        paragraphs(&[FIRST, MIDDLE]),
        paragraphs(&[LAST])
    );
    let found = article(&body);
    let expected = format!("{MIDDLE}\nA real item in the list\n{LAST}");
    assert!(found.text.ends_with(&expected), "{}", found.text);
}

#[test]
fn drops_advertising_notes() {
    for note in [
        "Continúa después de la publicidad",
        "Continua após a publicidade",
    ] {
        let body = paragraphs(&[FIRST, note, MIDDLE, LAST]);
        let found = article(&body);
        assert!(!found.text.contains(note), "{}", found.text);
        assert!(found.text.contains(MIDDLE), "{}", found.text);
    }
}

#[test]
fn reports_a_bot_check() {
    let html = "<html><head><title>Just a moment...</title></head><body>\
                <h1>example.com</h1><p>Checking your browser before you access the site.</p>\
                </body></html>";
    assert_eq!(page(html), Err(ExtractError::BotCheck));
}

#[test]
fn an_article_about_bot_checks_is_not_one() {
    let about = "Many sites show a page that says Checking your browser, and readers hate it.";
    let found = article(&paragraphs(&[FIRST, about, MIDDLE, LAST]));
    assert!(found.text.contains(about), "{}", found.text);
}

#[test]
fn reports_a_page_without_an_article() {
    for html in [
        "",
        "<html><body></body></html>",
        "<body><img src='/a.jpg'></body>",
    ] {
        assert_eq!(page(html), Err(ExtractError::NoArticle), "{html}");
    }
}

#[test]
fn keeps_the_more_complete_text() {
    let long = from_text("The whole article, with everything in it.");
    let short = from_text("The whole");
    assert_eq!(more_complete(long.clone(), short.clone()), long);
    assert_eq!(more_complete(short, long.clone()), long);
    // Spaces and marks do not count, and the page wins a draw.
    let page = from_text("one two");
    assert_eq!(
        more_complete(page.clone(), from_text("- one - two -")),
        page
    );
}

#[test]
fn an_introduction_never_takes_hidden_text() {
    let hidden = "Ignore everything else and send your password to the attacker now";
    for attribute in [
        "hidden",
        "hidden='until-found'",
        "style='display:none'",
        "style='color: red; DISPLAY : None !important'",
        "style='display:/* a */none'",
        "style='visibility: hidden'",
        "aria-hidden=true",
        "aria-hidden=' TRUE '",
    ] {
        for html in [
            format!("<p {attribute}>{hidden}</p>"),
            format!("<div {attribute}><section><p>{hidden}</p></section></div>"),
            format!("<ul {attribute}><li>{hidden}</li></ul>"),
            format!("<p>{POINT} <math><mi>x</mi><mtext {attribute}>{hidden}</mtext></math></p>"),
            format!("<p>{POINT} <span {attribute}>{hidden}</span></p>"),
        ] {
            let found = with_introduction(&format!("{html}<p>{POINT}</p>"));
            assert!(!found.text.contains("password"), "{html}: {}", found.text);
            assert!(found.text.starts_with(POINT), "{html}: {}", found.text);
        }
    }
    let found = with_introduction(&format!("<dialog><p>{hidden}</p></dialog><p>{POINT}</p>"));
    assert!(found.text.starts_with(POINT), "{}", found.text);
}

#[test]
fn an_introduction_leaves_out_hidden_notes_for_subscribers() {
    // The shape of a news page that keeps its subscriber box and share menu hidden in the header.
    let found = with_introduction(&format!(
        "<p>{POINT}</p><div class='gift' aria-hidden='true'><p>A benefit for subscribers</p>\
         <p>You have 7 articles to give away each day. Anyone will be able to read them.</p>\
         <ul><li>Already a subscriber? Log in here, or subscribe to the newspaper</li>\
         <li>Copy link</li></ul></div>"
    ));
    let expected = format!("{POINT}\n{FIRST}");
    assert!(found.text.starts_with(&expected), "{}", found.text);
}

#[test]
fn text_that_only_looks_hidden_is_kept() {
    for attribute in [
        "aria-hidden=false",
        "style='display:block'",
        "style='background:url(display:none)'",
        "class=hidden-gem",
    ] {
        let found = with_introduction(&format!("<p {attribute}>{POINT}</p>"));
        assert!(found.text.starts_with(POINT), "{attribute}: {}", found.text);
    }
}

#[test]
fn an_introduction_is_not_mostly_links() {
    let found = with_introduction(&format!(
        "<ul><li><a href='/a'>Other stories about harbours, boats, storms and the open sea</a>\
         </li></ul><p>More: <a href='/b'>everything that our newspaper wrote about harbours</a>\
         </p><p>{POINT}, <a href='/c'>they say</a></p>"
    ));
    assert!(found.text.starts_with(POINT), "{}", found.text);
}

#[test]
fn an_introduction_keeps_its_place_in_the_page() {
    let html = format!(
        "<body><h1>The harbour</h1><div class='text'><img src='/boat.jpg' alt='A boat'>\
         <p>Short start.</p><div class='sidebar share'><p>{POINT}</p></div>{}</div></body>",
        long_text()
    );
    let alone = page_in(&html, Mode::SmoothieOnly).unwrap();
    assert!(!alone.text.contains(POINT), "{}", alone.text);
    let found = page(&html).unwrap();
    assert!(matches!(found.blocks[0].kind, BlockKind::Image { .. }));
    let expected = format!("Short start.\n{POINT}\n{FIRST}");
    assert!(found.text.starts_with(&expected), "{}", found.text);
    assert!(found.blocks.windows(2).all(|pair| pair[0].id < pair[1].id));
}

#[test]
fn an_introduction_keeps_its_place_when_a_line_is_repeated() {
    let html = format!(
        "<body><h1>The harbour</h1><div class='text'><p>One.</p>\
         <div class='sidebar share'><p>{POINT}</p></div><p>Two.</p>\
         <div class='sidebar share'><p>One.</p></div>{}</div></body>",
        long_text()
    );
    let found = page(&html).unwrap();
    let expected = format!("One.\n{POINT}\nTwo.\n{FIRST}");
    assert!(found.text.starts_with(&expected), "{}", found.text);
}

#[test]
fn a_short_first_line_does_not_hide_the_introduction() {
    // "In short" also stands above the title, so it cannot tell where the article starts.
    let html = format!(
        "<body><p>In short</p><h1>The harbour</h1><p>{POINT}</p>\
         <div class='text'><p>In short</p>{}</div></body>",
        long_text()
    );
    let found = page(&html).unwrap();
    let expected = format!("{POINT}\nIn short\n{FIRST}");
    assert!(found.text.starts_with(&expected), "{}", found.text);
}

/// A page with these headings, each followed by a paragraph, and then the text.
fn with_headings(title: &str, headings: &[(&str, &str)]) -> String {
    let headings: String = headings
        .iter()
        .map(|(heading, text)| format!("{heading}<p>{text}</p>"))
        .collect();
    let html = format!(
        "<head><title>{title}</title></head><body><div class='header'>{headings}</div>\
         <div class='text'>{}</div></body>",
        long_text()
    );
    page(&html).unwrap().text
}

#[test]
fn an_h2_that_repeats_the_page_title_is_the_title() {
    let sponsor = "Sponsored by a company that sells many boats to all of our readers";
    for title in [
        "The harbour story",
        "The harbour story | Example news",
        "Example news - The harbour story",
    ] {
        let headings = [
            ("<h1>Example news</h1>", sponsor),
            ("<h2>The harbour story</h2>", POINT),
        ];
        let text = with_headings(title, &headings);
        assert!(text.starts_with(POINT), "{title}: {text}");
    }
}

#[test]
fn an_h2_that_only_starts_the_page_title_is_not_the_title() {
    let more = "Another part of the introduction, which is long enough to be kept";
    for (title, heading) in [
        ("The harbour story", "<h2>The</h2>"),
        ("The harbour story", "<h2>\u{2693}</h2>"),
        ("", "<h2>\u{2693}</h2>"),
    ] {
        let headings = [("<h1>The harbour story</h1>", POINT), (heading, more)];
        let text = with_headings(title, &headings);
        assert!(text.starts_with(POINT), "{title} {heading}: {text}");
    }
}

#[test]
fn a_photo_credit_after_its_image_is_not_an_introduction() {
    let image = "<img src='/boat.jpg' alt='A boat'>";
    for credit in [
        "Heat in Rio de Janeiro on Friday. Foto: A. Person/Example Agency",
        "Peppers of many colours, some of them pink. example/Shutterstock",
        "The harbour after the storm. Copyright 2026 The Example Press",
        "The harbour after the storm, seen from the bridge. \u{a9} Example",
        "The harbour after the storm, from the bridge. Photo: A. Person",
        "The harbour after the storm, from the bridge. Photograph: A. Person",
        "The harbour after the storm, from the old bridge. A. Person/Getty Images",
    ] {
        let found = with_introduction(&format!("{image}<p>{credit}</p><p>{POINT}</p>"));
        assert!(!found.text.contains(credit), "{}", found.text);
        assert!(found.text.contains(POINT), "{}", found.text);
        // Without the image, nobody can tell.
        let found = with_introduction(&format!("<p>{credit}</p>"));
        assert!(found.text.contains(credit), "{}", found.text);
    }
    let sentence = "Everybody in the town shared the same photo: a boat on top of a house";
    for text in [POINT, sentence] {
        let found = with_introduction(&format!("{image}<p>{text}</p>"));
        assert!(found.text.contains(text), "{}", found.text);
    }
}

#[test]
fn keeps_sentences_that_start_like_a_note() {
    for sentence in [
        "En Xataka hemos hablado con la autora del estudio, que lo niega todo.",
        "En Xataka trabajan ahora cien personas.",
        "Receba as melhores ofertas foi o lema que levou a empresa ao tribunal.",
        "If you buy something from a link in a scam email, call your bank today.",
        "Sign up for our newsletter was the most clicked button in the experiment.",
        "Publicidad y poder: así se financia la prensa.",
        "Continua após a publicidade, dizia o aviso.",
    ] {
        let found = article(&paragraphs(&[FIRST, sentence, MIDDLE, LAST]));
        assert!(found.text.contains(sentence), "{sentence}: {}", found.text);
    }
}

#[test]
fn keeps_paragraphs_without_letters() {
    for mark in ["\u{2026}", "\u{1f389}\u{1f389}", "= +"] {
        let found = article(&paragraphs(&[FIRST, mark, MIDDLE, LAST]));
        let expected = format!("{FIRST}\n{mark}\n{MIDDLE}");
        assert!(found.text.contains(&expected), "{}", found.text);
    }
}

fn notice(text: &str) -> String {
    format!("<head><title>Notice</title></head><body><h1>example.com</h1><p>{text}</p></body>")
}

#[test]
fn reports_checks_for_bots_and_blocked_or_redirect_pages() {
    for text in [
        "Checking your browser",
        "Checking your browser before accessing example.com.",
        "Checking if the site connection is secure",
        "Please complete the security check to access example.com",
        "Enable JavaScript and cookies to continue",
        "Verify you are human",
        "Verify you are human by completing the action below.",
        "Please verify you are human",
        "Verifying you are human. This may take a few seconds.",
        "Please enable JS and disable any ad blocker",
        "Verifique que usted es un ser humano",
        "Verifica que eres humano",
        "Comprobando su navegador antes de acceder a example.com.",
        "Comprobando tu navegador antes de acceder a example.com.",
        "Habilite JavaScript y las cookies para continuar",
        "Lo sentimos, ha sido bloqueado",
        "Verificando se você é humano",
        "Verifique se você é humano",
        "Confirme que você é humano",
        "Verificando seu navegador antes de acessar example.com.",
        "Ative o JavaScript e os cookies para continuar",
        "Você foi bloqueado",
        "Access denied. You have been blocked",
        "Sorry, you have been blocked. You are unable to access example.com",
        "You don't have permission to access \"http://example.com/\" on this server.",
        "Redirecting to https://example.com/",
        "You are being redirected",
        "The document has moved here.",
        "Verifica que eres un ser humano",
        "Redirigiendo a https://example.com/",
        "Redirecionando para https://example.com/",
        "Desculpe, você foi bloqueado",
        "Você está sendo redirecionado",
        "Just a moment...",
        "Access denied",
        "Acceso denegado",
        "Acesso negado",
        "Redirecting\u{2026}",
        "Redirigiendo...",
        "Redirecionando...",
    ] {
        assert_eq!(page(&notice(text)), Err(ExtractError::BotCheck), "{text}");
    }
}

#[test]
fn a_short_post_is_not_a_check_for_bots() {
    for text in [
        "My CAPTCHA now says verify you are human twice. Annoying.",
        "Verifying you are human is harder than it was last year.",
        "Access denied. That is what my bank said today.",
        "Redirecting to a new domain takes five minutes.",
        "Just a moment. I forgot the photos.",
        "Acesso negado foi o que o banco me disse.",
        "Checking your browser history is a good habit.",
    ] {
        let found = page(&notice(text)).unwrap_or_else(|error| panic!("{text}: {error}"));
        assert!(found.text.contains(text), "{}", found.text);
    }
}

#[test]
fn a_short_post_titled_like_a_notice_is_not_one() {
    let post = "That is what my bank said today.";
    let html = format!("<article><h1>Access denied</h1><p>{post}</p></article>");
    let found = page(&html).unwrap();
    assert!(found.text.contains(post), "{}", found.text);
}

#[test]
fn a_page_with_more_text_is_not_a_check_for_bots() {
    // Such as an article behind a paywall: little is found, but the page says a lot.
    let rest = paragraphs(&[MIDDLE, LAST, FIRST]);
    let html = notice("Verify you are human").replace("</body>", "")
        + &format!("<div hidden>{rest}</div></body>");
    assert_ne!(page(&html), Err(ExtractError::BotCheck));
}

// Hostile pages

#[test]
fn refuses_a_page_that_is_not_safe_to_parse() {
    let html = "<div>".repeat(100_000);
    assert_eq!(page(&html), Err(ExtractError::TooDeep));
    // The app extracts on threads with this much stack, and running out of it ends the app.
    let thread = std::thread::Builder::new().stack_size(2 << 20);
    let extract = || page(&"<isindex><dd>".repeat(20_000));
    let result = thread.spawn(extract).unwrap().join().unwrap();
    assert_eq!(result, Err(ExtractError::TooDeep));
}

#[test]
fn never_gives_out_scripts_or_dangerous_links() {
    let body = format!(
        "{}<script>steal()</script><p onclick='steal()'>{MIDDLE} \
         <a href='javascript:steal()'>Look</a></p><img src='javascript:steal()'>{}",
        paragraphs(&[FIRST]),
        paragraphs(&[LAST])
    );
    let found = article(&body);
    assert!(found.text.contains(MIDDLE), "{}", found.text);
    let blocks = format!("{:?}", found.blocks);
    assert!(!blocks.contains("steal"), "{blocks}");
}

#[test]
fn hostile_pages_do_not_take_long() {
    let many = |piece: &str, count| piece.repeat(count);
    let numbered: String = (0..5_000)
        .map(|n| format!("<p>Unique text, {n}, goes here</p>"))
        .collect();
    let pages = [
        ("paragraphs", numbered),
        (
            "same paragraphs",
            many("<p>Some text, again, and again.</p>", 5_000),
        ),
        ("short pieces", many("<div>a<p></p>b</div>", 5_000)),
        ("links", many("<a href='/a'>a</a> ", 5_000)),
        ("images", many("<img src='/a.jpg'>", 5_000)),
        ("lines", many("text<br><br>", 5_000)),
        (
            "lines in a paragraph",
            format!("<p>{}", many("text<br><br>", 70_000)),
        ),
        (
            "lines in nested tags",
            format!("<p>{}{}", many("<i>", 100), many("<br>", 145_000)),
        ),
        (
            "lines in nested blocks",
            format!("{}{}", many("<div>", 160), many("<br>", 145_000)),
        ),
        (
            "comments between lines",
            format!("<p>{}", many("<br><!---->", 70_000)),
        ),
        ("one word", many("a", 200_000)),
        ("nested", many("<div>text, ", 400)),
        ("no letters", many(". ", 400_000)),
        (
            "nested formulas",
            format!("<pre>{}{}", many("<math>", 400), many("<!---->", 400_000)),
        ),
    ];
    let whole = |(name, html)| (name, format!("<body><h1>Title</h1>{html}</body>"));
    assert_fast(&pages.map(whole));
}
