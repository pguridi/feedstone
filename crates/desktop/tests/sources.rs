//! Feeds on a private network, and the discussions of articles, through the commands.

mod common;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use common::{Folder, Setup, call, item, new_server, options, rss, wait, xml};
use feedstone_desktop::{Dialogs, Options, Question};
use serde_json::{Value, json};
use tauri::{WebviewWindowBuilder, test::mock_builder};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};

/// A server on this computer that the app does not know.
fn private_server(answer: ResponseTemplate) -> (MockServer, String) {
    let server = new_server();
    wait(Mock::given(any()).respond_with(answer).mount(&server));
    let link = format!("{}/feed?token=secret", server.uri());
    (server, link)
}

fn allow(setup: &Setup, link: &str) -> Result<Value, Value> {
    setup.call("allow_private_feed", json!({ "link": link }))
}

fn hits(server: &MockServer) -> usize {
    wait(server.received_requests()).unwrap().len()
}

#[test]
fn a_private_address_is_reached_only_after_the_user_agrees() {
    let setup = Setup::new();
    let (server, link) = private_server(xml(&rss("Shed", &item("Hammer", "", "Text"))));
    let port = server.address().port();
    let added = setup.call("add_feed", json!({ "link": link }));
    assert_eq!(added, Err(json!("blocked_address")));
    // Adding never asks, wherever the link comes from.
    assert!(setup.dialogs.take_asked().is_empty());

    let before = setup.changes();
    assert_eq!(allow(&setup, &link), Ok(json!(null)));
    assert_eq!(
        setup.dialogs.take_asked(),
        [format!("allow 127.0.0.1 {port}")]
    );
    assert_eq!((setup.changes(), hits(&server)), (before, 0));
    assert_eq!(setup.call("feeds", json!({})), Ok(json!([])));

    setup.dialogs.rest();
    setup.dialogs.agree(true);
    let feed = allow(&setup, &link).unwrap();
    assert_eq!(
        (&feed["title"], &feed["private"]),
        (&json!("Shed"), &json!(true))
    );
    assert!(!feed.to_string().contains("secret"));
    assert_eq!(setup.titles(), ["Hammer"]);
    // It holds for that feed, also in a refresh, and for no other.
    let before = hits(&server);
    setup.call("refresh", json!({})).unwrap();
    assert_eq!(hits(&server), before + 1);
    let other = link.replace("/feed", "/other");
    let other = setup.call("add_feed", json!({ "link": other }));
    assert_eq!(other, Err(json!("blocked_address")));
}

#[test]
fn the_question_names_what_will_be_contacted() {
    for (link, asked) in [
        ("http://[::1]:8080/", "allow [::1] 8080"),
        (
            "http://user:secret@192.168.0.1/feed?token=secret",
            "allow 192.168.0.1 80",
        ),
        ("https://0x7f.1/", "allow 127.0.0.1 443"),
        ("http://localhost:631/", "allow localhost 631"),
    ] {
        // Offline, no name would be found. Nothing is contacted, because nobody agrees.
        let setup = Setup::new();
        assert_eq!(allow(&setup, link), Ok(json!(null)), "{link}");
        assert_eq!(setup.dialogs.take_asked(), [asked]);
    }
}

/// A broken window could otherwise ask until the user gives in, or cover the screen.
#[test]
fn a_flood_of_questions_opens_one_dialog_after_the_other_and_none_after_a_refusal() {
    #[derive(Default)]
    struct Slow {
        open: AtomicUsize,
        most: AtomicUsize,
        questions: AtomicUsize,
    }
    impl Slow {
        fn show(&self) {
            let open = self.open.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(open, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(300));
            self.open.fetch_sub(1, Ordering::SeqCst);
        }
    }
    impl Dialogs for Slow {
        fn pick_opml(&self) -> Option<PathBuf> {
            self.show();
            None
        }
        fn save_opml(&self) -> Option<PathBuf> {
            self.show();
            None
        }
        fn confirm(&self, _: Question) -> bool {
            self.questions.fetch_add(1, Ordering::SeqCst);
            self.show();
            false
        }
    }
    let folder = Folder::new();
    let slow = Arc::new(Slow::default());
    let options = Options {
        dialogs: Some(slow.clone()),
        ..options(&folder.0)
    };
    let app = feedstone_desktop::build(mock_builder(), options).unwrap();
    let window = WebviewWindowBuilder::new(&app, "main", Default::default());
    let window = window.build().unwrap();
    let start = Instant::now();
    let link = json!({ "link": "http://192.168.0.1/" });
    thread::scope(|scope| {
        for n in 0..12 {
            let (window, link) = (&window, &link);
            scope.spawn(move || {
                let (command, args) = match n % 3 {
                    0 => ("import_feeds", json!({})),
                    1 => ("export_feeds", json!({ "includePrivate": false })),
                    _ => ("allow_private_feed", link.clone()),
                };
                let answer = call(window, command, args);
                assert!([Ok(json!(null)), Err(json!("too_soon"))].contains(&answer));
            });
        }
    });
    // Without a question the answer says so, and is no refusal by the user.
    for _ in 0..20 {
        let before = slow.questions.load(Ordering::SeqCst);
        let answer = call(&window, "allow_private_feed", link.clone());
        let expected = match slow.questions.load(Ordering::SeqCst) - before {
            0 => Err(json!("too_soon")),
            _ => Ok(json!(null)),
        };
        assert_eq!(answer, expected);
    }
    // One for every 5 seconds, should the computer be that slow.
    let most = 1 + start.elapsed().as_secs() as usize / 5;
    let questions = slow.questions.load(Ordering::SeqCst);
    assert!((1..=most).contains(&questions), "{questions}");
    assert_eq!(slow.most.load(Ordering::SeqCst), 1);
}

#[test]
fn a_public_address_is_never_asked_about() {
    let setup = Setup::offline();
    setup.dialogs.agree(true);
    // An address of a DNS server. The app of this test reaches nobody.
    assert_eq!(allow(&setup, "https://1.1.1.1/feed"), Err(json!("timeout")));
    assert_eq!(allow(&setup, "nonsense"), Err(json!("invalid_link")));
    assert!(setup.dialogs.take_asked().is_empty());
}

/// The user agreed to one place. Where it leads to is another.
#[test]
fn what_an_allowed_address_leads_to_stays_blocked() {
    let setup = Setup::new();
    let (hidden, target) = private_server(xml(&rss("Hidden", "")));
    let redirect = ResponseTemplate::new(302).insert_header("location", target.as_str());
    let (_server, link) = private_server(redirect);
    setup.dialogs.agree(true);
    assert_eq!(allow(&setup, &link), Err(json!("blocked_address")));
    assert_eq!(setup.dialogs.take_asked().len(), 1);
    assert_eq!(hits(&hidden), 0);
}

#[test]
fn a_discussion_opens_only_at_its_place_and_with_its_address() {
    let setup = Setup::new();
    let comments = "<comments>https://talk.example/1?a=$(id)</comments></item>";
    let light = item("Light", "", "Text").replace("</item>", comments);
    let evil = item("Evil", "", "Text")
        .replace("</item>", "<comments>file:///etc/passwd</comments></item>");
    setup.add("/feed", &rss("Pier", &(light + &evil)));
    let open = |title: &str, source: usize, url: &str| {
        let id = setup.article(title);
        let args = json!({ "articleId": id, "source": source, "url": url });
        setup.call("open_discussion", args)
    };
    let view = json!({ "id": setup.article("Light"), "asked": true });
    let view = setup.call("open_article", view).unwrap();
    let url = view["sources"][0]["discussion"].as_str().unwrap();
    for (title, source, url) in [
        ("Light", 1, url),
        ("Light", 0, "https://evil.example/"),
        ("Evil", 0, "file:///etc/passwd"),
    ] {
        assert_eq!(
            open(title, source, url),
            Err(json!("not_found")),
            "{title} {url}"
        );
    }
    assert!(setup.opened.lock().unwrap().is_empty());
    assert_eq!(open("Light", 0, url), Ok(json!(null)));
    assert_eq!(*setup.opened.lock().unwrap(), [url]);
}
