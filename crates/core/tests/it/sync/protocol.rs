//! What is sent to FreshRSS and Miniflux, and what is read of their answers: recorded ones, see
//! `docs/research/google-reader-servers.md`, and hostile ones.

use feedstone_core::sync::protocol::*;
use serde_json::{Value, json};

use crate::common::url;

const LONG: &str = "tag:google.com,2005:reader/item/";

/// The recorded answers of a server.
struct Recorded {
    kind: Kind,
    login: &'static str,
    token: &'static str,
    ids: &'static str,
    ids_starred: &'static str,
    items: &'static str,
    items_gone: &'static str,
    items_odd: &'static str,
    subscriptions: &'static str,
    unknown_call: &'static str,
    /// What the server says instead of what was asked.
    refusals: [&'static str; 3],
}

macro_rules! recorded {
    ($kind:ident, $folder:literal) => {
        Recorded {
            kind: Kind::$kind,
            login: include_str!(concat!($folder, "/login.txt")),
            token: include_str!(concat!($folder, "/token.txt")),
            ids: include_str!(concat!($folder, "/ids.json")),
            ids_starred: include_str!(concat!($folder, "/ids-starred.json")),
            items: include_str!(concat!($folder, "/items.json")),
            items_gone: include_str!(concat!($folder, "/items-gone.json")),
            items_odd: include_str!(concat!($folder, "/items-odd.json")),
            subscriptions: include_str!(concat!($folder, "/subscriptions.json")),
            unknown_call: include_str!(concat!($folder, "/unknown-call.txt")),
            refusals: [
                include_str!(concat!($folder, "/login-refused.txt")),
                include_str!(concat!($folder, "/add-again.txt")),
                include_str!(concat!($folder, "/add-dead.txt")),
            ],
        }
    };
}

const FRESHRSS: Recorded = recorded!(FreshRss, "freshrss");
const MINIFLUX: Recorded = recorded!(Miniflux, "miniflux");

fn token_of(text: &str) -> Token {
    read_token(text).ok().unwrap()
}

/// Reads the answer to a request for these.
fn read_items(body: &str, asked: &[ItemId]) -> Result<Items, BadAnswer> {
    let mut groups = items(asked);
    let read = groups.next().unwrap().read(body);
    assert!(groups.next().is_none());
    read
}

fn print(link: &str, title: &str) -> Print {
    Print::new(Some(&url(link)), title)
}

fn numbers(range: std::ops::Range<i64>) -> Vec<ItemId> {
    range.map(ItemId).collect()
}

fn ids_of(list: List, body: &str) -> Result<Vec<ItemId>, BadAnswer> {
    let mut ids = IdList::new(list);
    ids.add(body)?;
    Ok(ids.ids().to_vec())
}

/// A page of a list with these IDs.
fn page(ids: impl IntoIterator<Item = i64>, continuation: Option<&str>) -> String {
    let refs: Vec<_> = ids
        .into_iter()
        .map(|id| json!({ "id": id.to_string() }))
        .collect();
    json!({ "itemRefs": refs, "continuation": continuation }).to_string()
}

/// An article as both servers write it.
fn item(id: &str, link: &str, categories: Value) -> Value {
    json!({
        "id": format!("{LONG}{id}"),
        "title": "A lamp",
        "canonical": [{ "href": link }],
        "categories": categories,
        "origin": { "streamId": "feed/1" },
        "summary": { "content": "<p>Text</p>" },
    })
}

fn good(id: &str) -> Value {
    item(id, "https://a.example/1", json!([]))
}

fn answer(items: &[Value]) -> String {
    json!({ "items": items }).to_string()
}

fn read_all(body: &str, asked: &[i64]) -> Items {
    let asked: Vec<_> = asked.iter().copied().map(ItemId).collect();
    read_items(body, &asked).unwrap()
}

fn feed(id: &str, link: &str, title: &str) -> Value {
    json!({ "id": id, "title": title, "url": link, "categories": [] })
}

fn feeds_of(feeds: &[Value]) -> Feeds {
    let body = json!({ "subscriptions": feeds }).to_string();
    read_feeds(Kind::Miniflux, &body).unwrap()
}

// Requests

#[test]
fn each_request_says_what_it_asks() {
    let gets = [
        (token(), "/reader/api/0/token", None),
        (
            feeds(),
            "/reader/api/0/subscription/list",
            Some("output=json"),
        ),
    ];
    for (request, path, query) in gets {
        assert_eq!(request.path, path);
        assert_eq!(request.query().as_deref(), query);
        assert_eq!(request.body(Some(&token_of("tok"))), None);
    }
    let lists = [
        (
            List::Newest,
            "s=user%2F-%2Fstate%2Fcom.google%2Freading-list",
        ),
        (
            List::Unread,
            "s=user%2F-%2Fstate%2Fcom.google%2Freading-list&xt=user%2F-%2Fstate%2Fcom.google%2Fread",
        ),
        (List::Saved, "s=user%2F-%2Fstate%2Fcom.google%2Fstarred"),
    ];
    for (list, stream) in lists {
        let request = IdList::new(list).request().unwrap();
        assert_eq!(request.path, "/reader/api/0/stream/items/ids");
        let query = format!("output=json&{stream}&n=10000");
        assert_eq!(request.query(), Some(query));
        assert_eq!(request.body(Some(&token_of("tok"))), None);
    }
}

#[test]
fn a_login_has_the_password_only_in_its_form() {
    let request = login("ann & bob", "a=b&c+d");
    assert_eq!(request.path, "/accounts/ClientLogin");
    assert_eq!(request.query(), None);
    let body = request.body(None).unwrap();
    assert_eq!(body, "Email=ann+%26+bob&Passwd=a%3Db%26c%2Bd");
    assert_eq!(request.needs, Needs::Nothing);
    let login = read_login("Auth=ann/0").ok().unwrap();
    assert_eq!(authorization(&login), "GoogleLogin auth=ann/0");
}

#[test]
fn a_change_carries_the_token() {
    let ids = [ItemId(5), ItemId(-355_401_917_359_550_817)];
    let changes = [
        (Mark::Read, true, "a=user%2F-%2Fstate%2Fcom.google%2Fread"),
        (Mark::Read, false, "r=user%2F-%2Fstate%2Fcom.google%2Fread"),
        (
            Mark::Saved,
            true,
            "a=user%2F-%2Fstate%2Fcom.google%2Fstarred",
        ),
        (
            Mark::Saved,
            false,
            "r=user%2F-%2Fstate%2Fcom.google%2Fstarred",
        ),
    ];
    for (mark, on, value) in changes {
        let (group, request) = set_mark(&ids, mark, on).next().unwrap();
        assert_eq!(group, ids);
        assert_eq!(request.path, "/reader/api/0/edit-tag");
        assert_eq!(request.query(), None);
        let body = request.body(Some(&token_of("to&k"))).unwrap();
        assert_eq!(body, format!("{value}&i=5&i=-355401917359550817&T=to%26k"));
    }
}

#[test]
fn a_request_has_a_limited_number_of_articles() {
    let ids = numbers(0..501);
    let count = |request: &Request| {
        assert_eq!(request.needs, Needs::LoginAndToken);
        let body = request.body(Some(&token_of("t"))).unwrap();
        body.matches("i=").count()
    };
    let changes: Vec<_> = set_mark(&ids, Mark::Read, true)
        .map(|(group, request)| (group.len(), count(&request)))
        .collect();
    assert_eq!(changes, [(250, 250), (250, 250), (1, 1)]);
    let groups: Vec<_> = items(&ids).map(|group| count(&group.request)).collect();
    assert_eq!(groups, [100, 100, 100, 100, 100, 1]);
    let first = items(&ids).next().unwrap().request;
    assert_eq!(first.path, "/reader/api/0/stream/items/contents");
    assert!(
        first
            .body(None)
            .unwrap()
            .starts_with("output=json&i=0&i=1&")
    );
    // Without an ID, a server may answer with all its articles.
    assert_eq!(items(&[]).count(), 0);
    assert_eq!(set_mark(&[], Mark::Read, true).count(), 0);
}

#[test]
fn a_feed_is_added_with_its_address_and_folder_only() {
    let link = url("https://a.example/feed?a=1&b=2");
    let body = |folder| {
        add_feed(&link, folder)
            .body(Some(&token_of("tok")))
            .unwrap()
    };
    assert_eq!(
        add_feed(&link, None).path,
        "/reader/api/0/subscription/edit"
    );
    let start = "ac=subscribe&s=feed%2Fhttps%3A%2F%2Fa.example%2Ffeed%3Fa%3D1%26b%3D2";
    assert_eq!(body(None), format!("{start}&T=tok"));
    assert_eq!(
        body(Some("Tea & more")),
        format!("{start}&a=user%2F-%2Flabel%2FTea+%26+more&T=tok")
    );
    // A folder without a visible name is none.
    assert_eq!(body(Some(" \u{202e}")), format!("{start}&T=tok"));
}

#[test]
fn no_request_removes_anything() {
    let ids = [ItemId(1)];
    let all = [Mark::Read, Mark::Saved]
        .into_iter()
        .flat_map(|mark| [true, false].map(|on| set_mark(&ids, mark, on).next().unwrap().1))
        .chain(items(&ids).map(|group| group.request))
        .chain(
            [List::Newest, List::Unread, List::Saved]
                .map(|list| IdList::new(list).request().unwrap()),
        )
        .chain([login("a", "b"), token(), feeds()])
        .chain([add_feed(&url("https://a.example/"), Some("unsubscribe"))]);
    for request in all {
        let form = request.body(Some(&token_of("t"))).unwrap_or_default();
        let pairs: Vec<_> = url::form_urlencoded::parse(form.as_bytes()).collect();
        assert!(
            !["disable-tag", "rename-tag", "mark-all-as-read"]
                .iter()
                .any(|call| request.path.ends_with(call))
        );
        for (name, value) in pairs {
            assert!(name != "ac" || value == "subscribe", "{value}");
            assert!(
                name != "r" || value.starts_with("user/-/state/com.google/"),
                "{value}"
            );
        }
    }
}

// Answers

#[test]
fn reads_the_answers_of_both_servers() {
    for server in [FRESHRSS, MINIFLUX] {
        let login = authorization(&read_login(server.login).ok().unwrap());
        assert!(login.starts_with("GoogleLogin auth=alice"), "{login}");
        assert!(!login.contains('\n'));
        assert!(read_token(server.token).is_ok());

        let newest = ids_of(List::Newest, server.ids).unwrap();
        let starred = ids_of(List::Saved, server.ids_starred).unwrap();
        assert_eq!((newest.len(), starred.contains(&newest[1])), (3, true));

        // The four articles of "tea", by the last number of their link.
        let answer = read_items(server.items, &newest).unwrap();
        assert!(answer.gone.is_empty());
        let marks: Vec<_> = newest
            .iter()
            .map(|id| (answer.found[id].is_read, answer.found[id].is_saved))
            .collect();
        assert_eq!(marks, [(true, false), (false, true), (true, true)]);
        // The fourth was not asked for.
        assert_eq!(answer.found.len(), 3);
        let link = print("https://site.example/tea/1?id=1", "").link;
        assert_eq!(answer.found[&newest[0]].print.link, link);

        let gone = read_items(server.items_gone, &newest).unwrap();
        assert!(gone.found.is_empty());
        assert_eq!(gone.gone, newest);

        let feeds = read_feeds(server.kind, server.subscriptions).unwrap();
        assert!(feeds.is_whole && feeds.unusable.is_empty());
        let at = |path: &str| {
            let mut feeds = feeds.feeds.iter();
            feeds.find(|feed| feed.url.path() == path).unwrap()
        };
        let tea = at("/tea.xml");
        assert_eq!(tea.name.as_deref(), Some("My tea"));
        assert_eq!(tea.folder.as_deref(), Some("Drinks"));
        assert_eq!(tea.id, answer.found[&newest[0]].feed);
        // FreshRSS wrote the signs of this name as wide ones, but not those of the folder.
        let odd = at("/odd.xml");
        assert_eq!(odd.name.as_deref(), Some(r#"Odd <i>feed</i> & "more""#));
        assert_eq!(odd.folder.as_deref(), Some("<b>A & B</b>/sub"));
    }
}

#[test]
fn an_empty_list_in_place_of_an_object_is_an_error() {
    let asked = [ItemId(1)];
    let pages = [FRESHRSS, MINIFLUX].map(|server| server.unknown_call);
    let refusals = FRESHRSS.refusals.into_iter().chain(MINIFLUX.refusals);
    let others = [
        "",
        " ",
        "null",
        "0",
        "\"\"",
        "{}",
        "[[]]",
        "[[], null]",
        "[{}]",
        "<html></html>",
        r#"{"itemRefs":null,"items":null,"subscriptions":null}"#,
        r#"{"itemRefs":{},"items":{},"subscriptions":{}}"#,
    ];
    for body in pages.into_iter().chain(refusals).chain(others) {
        assert_eq!(ids_of(List::Saved, body), Err(BadAnswer), "{body}");
        assert_eq!(read_items(body, &asked).err(), Some(BadAnswer), "{body}");
        assert_eq!(
            read_feeds(Kind::FreshRss, body).err(),
            Some(BadAnswer),
            "{body}"
        );
        assert!(read_login(body).is_err(), "{body}");
        assert_eq!(read_ok(body), Err(BadAnswer), "{body}");
    }
    for body in [
        "",
        " ",
        "[]",
        "{}",
        "<html></html>",
        "a\nb",
        "a\u{0}b",
        "a\tb",
    ] {
        assert!(read_token(body).is_err(), "{body}");
    }
    assert_eq!(read_ok("OK"), Ok(()));
    assert_eq!(read_ok("OK\n"), Ok(()));
}

#[test]
fn a_login_cannot_add_a_header() {
    for body in [
        "Auth=",
        "Auth= ",
        "Auth=a\u{0}b",
        "Auth=a\rX: b",
        "SID=a",
        "XAuth=a",
    ] {
        assert!(read_login(body).is_err(), "{body:?}");
    }
    let long = "a".repeat(10_000);
    assert!(read_login(&format!("Auth={long}")).is_err());
    assert!(read_token(&long).is_err());
    let login = read_login("SID=x\r\nAuth=josé/1\r\n").ok().unwrap();
    assert_eq!(authorization(&login), "GoogleLogin auth=josé/1");
}

#[test]
fn an_answer_that_is_cut_is_an_error() {
    fn check(body: &str, is_refused: impl Fn(&str) -> bool) {
        let body = body.trim_end();
        assert!(!is_refused(body));
        let ends = (0..body.len()).filter(|end| body.is_char_boundary(*end));
        for end in ends {
            assert!(is_refused(&body[..end]), "{end}");
        }
    }
    for server in [FRESHRSS, MINIFLUX] {
        check(server.ids, |body| ids_of(List::Newest, body).is_err());
        check(server.items, |body| read_items(body, &[ItemId(1)]).is_err());
        check(server.subscriptions, |body| {
            read_feeds(server.kind, body).is_err()
        });
    }
}

#[test]
fn both_forms_of_an_id_are_one() {
    let id = |text: &str| ItemId::parse(text).map(|id| id.0);
    let long = |hex: &str| id(&format!("{LONG}{hex}"));
    assert_eq!(id("-355401917359550817"), Some(-355_401_917_359_550_817));
    assert_eq!(long("fb115bd6d34a8e9f"), id("-355401917359550817"));
    assert_eq!(long("FB115BD6D34A8E9F"), id("-355401917359550817"));
    assert_eq!(long("000663c6dcff44f7"), id("1798555622655223"));
    // Digits only: decimal by itself, also with 16 of them, but not in the long form.
    assert_eq!(id("1798555622655223"), Some(1_798_555_622_655_223));
    assert_eq!(long("0000000000000010"), Some(16));
    assert_eq!(id("9223372036854775807"), Some(i64::MAX));
    assert_eq!(id("-9223372036854775808"), Some(i64::MIN));
}

#[test]
fn ids_with_signs_or_sql_are_left_out() {
    let long = |rest: &str| format!("{LONG}{rest}");
    let bad = [
        "",
        "-",
        "+5",
        " 5",
        "5 ",
        "5.0",
        "5e3",
        "0x5",
        "5&T=x",
        "1' OR '1'='1",
        "abc!",
        "٥",
        "fb115bd6d34a8e9f",
        "9223372036854775808",
        "-9223372036854775809",
        "18446744073709551616",
        "../5",
        "5\n",
        "5\u{202e}",
        &"1".repeat(100_000),
        &long(""),
        &long("5"),
        &long("+000000000000005"),
        &long("-000000000000005"),
        &long("00000000000000005"),
        &long("000000000000000g"),
        &long("00000000000000é"),
    ];
    let mut refs: Vec<_> = bad.iter().map(|id| json!({ "id": id })).collect();
    refs.extend([
        json!({ "id": 5 }),
        json!({ "id": null }),
        json!({ "id": ["5"] }),
        json!({}),
        json!(null),
        json!("5"),
        json!(5),
        json!(["5"]),
        json!([]),
        json!({ "id": "7", "directStreamIds": [1, {}], "timestampUsec": -1e300 }),
        json!({ "id": "7" }),
    ]);
    let body = json!({ "itemRefs": refs }).to_string();
    assert_eq!(ids_of(List::Newest, &body), Ok(vec![ItemId(7)]));

    for id in ["feed/5", "feed/-a_b.c:9"] {
        assert_eq!(FeedId::parse(id).unwrap().as_str(), id);
    }
    let long = format!("feed/{}", "1".repeat(60));
    for id in [
        "",
        "5",
        "feed/",
        "feed/5'",
        "feed/ 5",
        "feed/5&s=x",
        "feed/é",
        "user/5",
        &long,
    ] {
        assert_eq!(FeedId::parse(id), None, "{id}");
    }
}

#[test]
fn a_page_that_repeats_ends() {
    let mut ids = IdList::new(List::Saved);
    ids.add(&page(1..4, Some("a"))).unwrap();
    let query = ids.request().unwrap().query().unwrap();
    assert!(query.ends_with("&n=10000&c=a"), "{query}");
    // A page that moved because of a change has some of the last one.
    ids.add(&page(3..6, Some("b"))).unwrap();
    assert!(ids.request().is_some());
    ids.add(&page(3..6, Some("c"))).unwrap();
    assert!(ids.request().is_none());
    assert_eq!(ids.ids(), numbers(1..6));

    let mut empty = IdList::new(List::Saved);
    empty.add(&page([], Some("a"))).unwrap();
    assert!(empty.request().is_none());
}

#[test]
fn an_endless_list_ends() {
    // Always one more.
    let mut ids = IdList::new(List::Unread);
    let mut pages = 0;
    while ids.request().is_some() {
        pages += 1;
        ids.add(&page([pages], Some(&pages.to_string()))).unwrap();
    }
    assert_eq!(pages, 10);

    // More on a page than was asked for.
    let long = page(0..60_000, Some("a"));
    for (list, most) in [
        (List::Newest, 10_000),
        (List::Unread, 50_000),
        (List::Saved, 50_000),
    ] {
        let mut ids = IdList::new(list);
        ids.add(&long).unwrap();
        assert_eq!(ids.ids(), numbers(0..most));
        assert!(ids.request().is_none());
    }
    // The last page asks only for the rest.
    let mut ids = IdList::new(List::Newest);
    ids.add(&page(0..9_990, Some("a"))).unwrap();
    assert!(
        ids.request()
            .unwrap()
            .query()
            .unwrap()
            .ends_with("&n=10&c=a")
    );
}

#[test]
fn a_strange_next_page_is_an_error() {
    let long = "1".repeat(65);
    for next in [
        json!(5),
        json!([]),
        json!("a b"),
        json!("a&s=x"),
        json!("é"),
        json!(long),
    ] {
        let body = json!({ "itemRefs": [{ "id": "1" }], "continuation": next }).to_string();
        assert_eq!(ids_of(List::Newest, &body), Err(BadAnswer), "{next}");
    }
    let body = json!({ "itemRefs": [{ "id": "1" }], "continuation": "" }).to_string();
    let mut ids = IdList::new(List::Newest);
    ids.add(&body).unwrap();
    assert!(ids.request().is_none());
}

#[test]
fn deep_nesting_does_no_harm() {
    let deep = "[".repeat(1_000_000) + &"]".repeat(1_000_000);
    let bodies = [
        format!(r#"{{"x":{deep},"itemRefs":[{deep},{{"id":"1","x":{deep}}}]}}"#),
        format!(r#"{{"x":{deep},"items":[{deep}]}}"#),
    ];
    assert_eq!(ids_of(List::Newest, &bodies[0]), Ok(vec![ItemId(1)]));
    let items = read_all(&bodies[1], &[1]);
    assert!(items.found.is_empty() && items.gone.is_empty());
}

#[test]
fn a_folder_named_like_a_mark_is_no_mark() {
    let marks = |categories: Value| {
        let body = answer(&[item("0000000000000001", "https://a.example/", categories)]);
        let items = read_all(&body, &[1]);
        let item = &items.found[&ItemId(1)];
        (item.is_read, item.is_saved)
    };
    let none = [
        "user/-/label/user/-/state/com.google/read",
        "user/1/label/state/com.google/starred",
        "user/-/label/read",
        "user/-/state/com.google/reading-list",
        "user/-/state/com.google/read/x",
        "user/-/state/com.google/Read",
        "user/-/state/org.freshrss/starred",
        "user//state/com.google/read",
        "x/user/-/state/com.google/read",
        "read",
        "",
    ];
    assert_eq!(marks(json!(none)), (false, false));
    assert_eq!(
        marks(json!(["user/-/state/com.google/read"])),
        (true, false)
    );
    assert_eq!(
        marks(json!(["user/123/state/com.google/starred"])),
        (false, true)
    );
}

#[test]
fn an_article_in_doubt_has_no_marks_and_is_not_gone() {
    let id = "0000000000000001";
    let without = |field: &str| {
        let mut item = good(id);
        item.as_object_mut().unwrap().remove(field);
        item
    };
    let with = |field: &str, value: Value| {
        let mut item = good(id);
        item[field] = value;
        item
    };
    let star = json!(["user/-/state/com.google/starred"]);
    let many = vec!["user/-/label/a"; 5_000];
    // Without a list of marks, "unread" and "no star" would only be a guess.
    let odd = [
        vec![without("categories")],
        vec![with("categories", json!(null))],
        vec![with("categories", json!({}))],
        vec![with("categories", json!("user/-/state/com.google/read"))],
        vec![with("categories", json!([5]))],
        vec![with("categories", json!(many))],
        vec![without("origin")],
        vec![with("origin", json!({ "streamId": 1 }))],
        vec![with("origin", json!(["feed/1"]))],
        vec![with("origin", json!({ "streamId": "feed/<b>" }))],
        vec![without("id")],
        vec![with("id", json!(1))],
        vec![json!([id])],
        vec![json!(null)],
        // Twice, and not the same.
        vec![good(id), with("categories", star)],
        vec![
            good(id),
            item(id, "https://a.example/2", json!([])),
            good(id),
        ],
    ];
    for items in odd {
        let read = read_all(&answer(&items), &[1, 2]);
        assert!(read.found.is_empty(), "{items:?}");
        assert!(!read.gone.contains(&ItemId(1)), "{items:?}");
    }
    // One that is damaged costs no other.
    let read = read_all(&answer(&[json!(5), good("0000000000000002")]), &[1, 2]);
    assert_eq!(read.found.keys().collect::<Vec<_>>(), [&ItemId(2)]);
    assert!(read.gone.is_empty());
    // The rest is on another page.
    let body = json!({ "items": [good(id)], "continuation": "5" }).to_string();
    assert!(read_all(&body, &[1, 2]).gone.is_empty());
}

#[test]
fn articles_are_found_by_id() {
    let (one, two) = (good("0000000000000001"), good("0000000000000002"));
    let items = read_all(
        &answer(&[two.clone(), one.clone(), two.clone()]),
        &[1, 2, 3],
    );
    assert_eq!(items.found.len(), 2);
    assert_eq!(items.gone, [ItemId(3)]);
    // Others that nobody asked for change nothing.
    let items = read_all(&answer(&[two, one]), &[1]);
    assert_eq!(items.found.keys().collect::<Vec<_>>(), [&ItemId(1)]);
    // More than can be asked for at once.
    let many: Vec<_> = (0..5_000).map(|id| good(&format!("{id:016x}"))).collect();
    let items = read_all(&answer(&many), &[1, 4_999, 6_000]);
    assert_eq!(items.found.keys().collect::<Vec<_>>(), [&ItemId(1)]);
    assert!(items.gone.is_empty());
}

#[test]
fn a_strange_link_is_none() {
    let long = format!("https://a.example/{}", "a".repeat(5_000));
    for link in [
        "",
        "/1",
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,x",
        &long,
    ] {
        let items = read_all(&answer(&[item("0000000000000001", link, json!([]))]), &[1]);
        assert_eq!(items.found[&ItemId(1)].print.link, None, "{link}");
    }
    let mut odd = good("0000000000000001");
    odd["title"] = json!(5);
    odd["canonical"] = json!([5, { "href": 5 }]);
    odd["alternate"] = json!([{ "href": "https://a.example/3" }]);
    let items = read_all(&answer(&[odd]), &[1]);
    assert_eq!(
        items.found[&ItemId(1)].print,
        print("https://a.example/3", "")
    );
}

#[test]
fn a_name_with_tags_or_direction_marks_is_plain() {
    let secret = "https://a.example/feed?token=abc";
    let long = "a".repeat(5_000);
    let mut in_folder = feed("feed/5", "https://a.example/5", "e");
    in_folder["categories"] = json!([{ "label": "\u{202e}ab\u{0}c\n<i>" }, { "label": "second" }]);
    let mut odd_folder = feed("feed/6", "https://a.example/6", "f");
    odd_folder["categories"] = json!([5, { "label": 5 }, { "label": "\u{200b}" }]);
    let read = feeds_of(&[
        feed(
            "feed/1",
            "https://a.example/1",
            "<b>\u{202e}lamp\u{2066}</b>\u{1b}[31m",
        ),
        feed("feed/2", secret, secret),
        feed("feed/3", "https://a.example/3", "\u{202e}\u{200b} "),
        feed("feed/4", "https://a.example/4", &long),
        in_folder,
        odd_folder,
    ]);
    let names: Vec<_> = read.feeds.iter().map(|feed| feed.name.as_deref()).collect();
    // The address of a feed is no name for it, because it can hold a secret.
    let expected = [
        Some("<b>lamp</b> [31m"),
        None,
        None,
        Some(&long[..500]),
        Some("e"),
        Some("f"),
    ];
    assert_eq!(names, expected);
    assert_eq!(read.feeds[4].folder.as_deref(), Some("ab c <i>"));
    assert_eq!(read.feeds[5].folder, None);
    // Only FreshRSS writes signs as wide ones, so elsewhere they are meant.
    let wide = feeds_of(&[feed("feed/1", "https://a.example/1", "Q＆A")]);
    assert_eq!(wide.feeds[0].name.as_deref(), Some("Q＆A"));
}

#[test]
fn a_feed_that_cannot_be_used_is_still_there() {
    let good = feed("feed/1", "https://a.example/1", "a");
    let read = feeds_of(&[
        good.clone(),
        good.clone(),
        feed("feed/2", "file:///etc/passwd", "b"),
        feed("feed/3", "", "c"),
        json!({ "id": "feed/4", "url": 5 }),
        // Twice, and not the same.
        feed("feed/5", "https://a.example/5", "e"),
        feed("feed/5", "https://a.example/6", "e"),
    ]);
    assert_eq!(
        read.feeds
            .iter()
            .map(|feed| feed.id.as_str())
            .collect::<Vec<_>>(),
        ["feed/1"]
    );
    let unusable: Vec<_> = read.unusable.iter().map(FeedId::as_str).collect();
    assert_eq!(unusable, ["feed/2", "feed/3", "feed/4", "feed/5"]);
    assert!(read.is_whole);

    for odd in [
        json!(5),
        json!({}),
        feed("feed/'", "https://a.example/", "a"),
        json!(["feed/2"]),
    ] {
        let read = feeds_of(&[odd, good.clone()]);
        assert_eq!(read.feeds.len(), 1);
        assert!(!read.is_whole);
    }
    let many: Vec<_> = (0..5_001)
        .map(|n| feed(&format!("feed/{n}"), &format!("https://a.example/{n}"), "a"))
        .collect();
    let read = feeds_of(&many);
    assert_eq!((read.feeds.len(), read.is_whole), (5_000, false));
    assert!(feeds_of(&many[1..]).is_whole);
    assert!(feeds_of(&[]).is_whole);
}

// Which article is meant

#[test]
fn a_link_that_miniflux_wrote_anew_is_the_same() {
    let link = |link: &str| print(link, "").link;
    // As in the feed, and from Miniflux.
    let same = [
        ("z=1&a=2", "z=1&a=2"),
        ("z=1&a=2&utm_medium=q", "a=2&z=1"),
        ("q=a%20b&z=%7Ex&utm_medium=q", "q=a+b&z=~x"),
        ("flag&z=&utm_medium=q", "flag=&z="),
        ("a=1&a=0&utm_medium=q", "a=1&a=0"),
        (
            "mtm_source=1&gad_source=2&srsltid=3&Vero_ID=4&ref=tag",
            "gad_source=2&ref=tag",
        ),
        ("utm_medium=q", ""),
        ("mtm_x=q", ""),
        ("q=%FF&b=1&utm_medium=q", "b=1&q=%FF"),
    ];
    for (ours, theirs) in same {
        let ours = link(&format!("https://a.example/b?{ours}"));
        assert_eq!(
            ours,
            link(&format!("https://a.example/b?{theirs}")),
            "{theirs}"
        );
    }
    assert_eq!(
        link("https://a.example/b?mtm_x=q"),
        link("https://a.example/b")
    );
    assert_eq!(
        link("https://a.example/%7Eann/%7e"),
        link("https://a.example/~ann/~")
    );
    assert_eq!(
        link("https://ann:pw@a.example/b"),
        link("https://a.example/b")
    );

    let base = link("https://a.example/b?a=1&b=2");
    let others = [
        "b?a=2&b=1",
        "b?a=1",
        "b?a=1&b=2&c",
        "b?a=1%26b%3D2",
        "B?a=1&b=2",
        "b/?a=1&b=2",
        "b",
    ];
    for other in others {
        assert_ne!(link(&format!("https://a.example/{other}")), base, "{other}");
    }
    // What is no text stays apart.
    assert_ne!(
        link("https://a.example/?q=%FF"),
        link("https://a.example/?q=%FE")
    );
    assert_ne!(
        link("https://a.example/?q=%FF"),
        link("https://a.example/?q=%25FF")
    );
    assert_ne!(
        link("https://a.example/?a=1&a=0"),
        link("https://a.example/?a=0&a=1")
    );
}

/// The same feeds on both servers: each article finds the one of the other.
#[test]
fn the_articles_of_one_server_are_found_on_the_other() {
    let read = |server: Recorded| -> Vec<(String, Print)> {
        let answer: Value = serde_json::from_str(server.items_odd).unwrap();
        let items = answer["items"].as_array().unwrap();
        let ids: Vec<_> = items
            .iter()
            .map(|item| ItemId::parse(item["id"].as_str().unwrap()).unwrap())
            .collect();
        let read = read_items(server.items_odd, &ids).unwrap();
        assert_eq!(read.found.len(), 17);
        items
            .iter()
            .zip(&ids)
            .map(|(item, id)| {
                let link = url(item["canonical"][0]["href"].as_str().unwrap());
                (link.path().to_string(), read.found[id].print)
            })
            .collect()
    };
    let (freshrss, miniflux) = (read(FRESHRSS), read(MINIFLUX));
    for (path, print) in &freshrss {
        let found = find_item(*print, miniflux.iter().map(|(path, print)| (path, *print)));
        // Miniflux lost the whole query of this one, because of its `;`.
        let expected = (path != "/b/8/").then_some(path);
        assert_eq!(found, expected);
    }
    let title = |prints: &[(String, Print)], path: &str| {
        prints
            .iter()
            .find(|(found, _)| found == path)
            .unwrap()
            .1
            .title
    };
    for path in ["/a/1", "/a/3", "/A/4", "/a/5"] {
        assert_eq!(title(&freshrss, path), title(&miniflux, path), "{path}");
    }
}

#[test]
fn the_title_decides_only_between_equal_links() {
    let (one, two) = ("https://a.example/1", "https://a.example/2");
    let find = |link: &str, title: &str, ours: &[(&str, &str)]| {
        let ours = ours
            .iter()
            .map(|(link, title)| print(link, title))
            .enumerate();
        find_item(print(link, title), ours)
    };
    assert_eq!(find(one, "new title", &[(two, "b"), (one, "a")]), Some(1));
    assert_eq!(
        find(one, "b", &[(one, "a"), (one, "b"), (two, "b")]),
        Some(1)
    );
    // In doubt, none.
    assert_eq!(find(one, "c", &[(one, "a"), (one, "b")]), None);
    assert_eq!(find(one, "a", &[(one, "a"), (one, "a")]), None);
    assert_eq!(find(one, "a", &[(two, "a")]), None);
    assert_eq!(find(one, "a", &[]), None);
    let without = Print::new(None, "a");
    assert_eq!(find_item(without, [((), without)]), None);
}

#[test]
fn titles_are_compared_as_they_are_shown() {
    let title = |text: &str| Print::new(None, text).title;
    assert_eq!(title("AT＆T ＜b＞ ＂hi＂"), title("AT&T <b> \"hi\""));
    assert_eq!(title(" two \n  spaces\u{202e} "), title("two spaces"));
    assert_eq!(title("\u{200b}"), title(""));
    assert_ne!(title("Lamp"), title("lamp"));
}

#[test]
fn an_answer_says_how_large_it_may_be() {
    let ids = [ItemId(1)];
    assert_eq!(items(&ids).next().unwrap().request.max_bytes, 30_000_000);
    assert_eq!(feeds().max_bytes, 5_000_000);
    assert_eq!(
        IdList::new(List::Newest).request().unwrap().max_bytes,
        5_000_000
    );
    for request in [
        login("a", "b"),
        token(),
        set_mark(&ids, Mark::Read, true).next().unwrap().1,
    ] {
        assert_eq!(request.max_bytes, 100_000);
    }
}

#[test]
fn stored_prints_stay_valid() {
    // FNV-1a of `https://a.example/b?a=2+3&z=1` and of `Q&A <b>`.
    let print = print(
        "https://a.example/b?z=1&utm_source=x&a=2%203&mtm_x=1#c",
        "Q＆A  <b>",
    );
    assert_eq!(print.link, Some(0xca79_498e_a298_5c67));
    assert_eq!(print.title, 0x326a_fa7b_e3e7_8365);
}
