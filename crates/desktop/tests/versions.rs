//! The versions of an article, through the commands. Nothing reaches the network or the real browser: the
//! only site is a local one.

mod common;

use common::Folder;
use feedstone_core::{
    blocks::{Block, BlockKind, Inline},
    extract::metadata::Metadata,
    sources::Audio,
    store::{NewItem, NewPage, Saved, Store},
};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const STORY: &str = "https://news.example/story";

struct Setup {
    app: common::Setup,
    store: Store,
}

fn url(link: &str) -> Url {
    link.parse().unwrap()
}

/// The story as this feed has it, with a link in its text.
fn entry(feed: Uuid, site: &str, text: &str, link: &str) -> NewItem {
    let text = vec![
        Inline::Text(text.into()),
        Inline::Link {
            url: url(link),
            text: vec![Inline::Text("More".into())],
        },
    ];
    NewItem {
        is_excerpt: false,
        lacks_pictures: false,
        discussion: None,
        points: None,
        audio: None,
        origin: Some(url(&format!("https://{site}/"))),
        feed_id: feed,
        item_key: "story".into(),
        link: Some(url(STORY)),
        metadata: Metadata::default(),
        tags: vec![],
        blocks: vec![Block {
            id: 0,
            kind: BlockKind::Paragraph { text },
        }],
        text: String::new(),
    }
}

impl Setup {
    fn new() -> Self {
        let app = common::Setup::open_offline(Folder::new());
        let store = app.store();
        Setup { app, store }
    }

    fn feed(&self, site: &str) -> Uuid {
        let address = url(&format!("https://{site}/feed"));
        self.store.add_feed(&address, site, None).unwrap()
    }

    fn save(&self, item: NewItem) -> Uuid {
        match self.store.save_item(item).unwrap() {
            Saved::Created(id) | Saved::Updated(id) | Saved::Unchanged(id) => id,
            Saved::LeftOut => panic!("left out"),
        }
    }

    /// An article of a site that said "One lamp." and then "Two lamps.", each with a link of its own.
    fn article(&self, site: &str) -> (Uuid, Uuid) {
        let feed = self.feed(site);
        let link = |n| format!("https://{site}/{n}");
        let id = self.save(NewItem {
            link: Some(url(&link(0))),
            ..entry(feed, site, "One lamp. ", &link(1))
        });
        self.save(NewItem {
            link: Some(url(&link(0))),
            ..entry(feed, site, "Two lamps. ", &link(2))
        });
        let version = self.store.article(id).unwrap().unwrap().history;
        (id, version.compare_with.unwrap())
    }

    fn list(&self, article: Uuid) -> Value {
        let args = json!({ "id": article.to_string() });
        self.app.call("article_versions", args).unwrap()
    }

    fn open(&self, article: Uuid) -> Value {
        let args = json!({ "id": article.to_string(), "asked": true });
        self.app.call("open_article", args).unwrap()
    }

    fn open_version(&self, article: Uuid, version: &str) -> Result<Value, Value> {
        let args = json!({ "id": article.to_string(), "version": version });
        self.app.call("open_version", args)
    }

    fn open_link(&self, article: Uuid, version: Option<&str>, url: &str) -> Result<Value, Value> {
        let article = article.to_string();
        let args = json!({ "articleId": article, "version": version, "link": 0, "url": url });
        self.app.call("open_link", args)
    }

    /// Asks in every way for something that is not in the history of this article.
    fn assert_unknown(&self, article: Uuid, version: &str) {
        let id = article.to_string();
        let not_found = Err(json!("not_found"));
        assert_eq!(self.open_version(article, version), not_found, "{version}");
        for (from, to) in [
            (Some(version), None),
            (None, Some(version)),
            (Some(version), Some(version)),
        ] {
            let args = json!({ "id": id, "from": from, "to": to });
            let answer = self.app.call("compare_versions", args);
            assert_eq!(answer, not_found, "{version}");
        }
        for link in ["https://a.example/1", "https://evil.example/1"] {
            let answer = self.open_link(article, Some(version), link);
            assert_eq!(answer, not_found, "{version}");
        }
        assert!(self.app.opened.lock().unwrap().is_empty());
    }
}

#[test]
fn the_list_and_the_line_of_an_article_name_its_versions() {
    let setup = Setup::new();
    let (id, version) = setup.article("a.example");
    let view = setup.open(id);
    assert_eq!(view["version"], json!(null));
    assert_eq!(view["history"]["count"], 2);
    assert_eq!(view["history"]["compareWith"], version.to_string());
    assert_eq!(view["history"]["waiting"], json!(null));
    let list = setup.list(id);
    let [now, old] = &list.as_array().unwrap()[..] else {
        panic!("{list}");
    };
    assert_eq!(view["history"]["updatedAt"], now["seenAt"]);
    assert_eq!((&now["id"], &now["isNewest"]), (&json!(null), &json!(true)));
    assert_eq!(old["id"], version.to_string());
    assert_eq!(
        (&old["isFirst"], &old["source"]),
        (&json!(true), &json!("feed"))
    );
}

#[test]
fn an_opened_version_is_read_and_its_article_is_not() {
    let setup = Setup::new();
    let (id, version) = setup.article("a.example");
    let changes = setup.app.changes();
    let view = setup.open_version(id, &version.to_string()).unwrap();
    assert!(view["blocks"].to_string().contains("One lamp."));
    assert_eq!(
        (&view["id"], &view["version"]),
        (&json!(id), &json!(version))
    );
    assert_eq!(view["history"]["count"], 0);
    let read = |n: usize| setup.list(id)[n]["isRead"].clone();
    assert_eq!((read(0), read(1)), (json!(false), json!(true)));
    let card = &setup.store.latest(1).unwrap()[0];
    assert!(!card.read);
    assert_eq!(setup.app.changes(), changes, "no list shows it");
}

#[test]
fn a_comparison_says_what_changed() {
    let setup = Setup::new();
    let (id, version) = setup.article("a.example");
    let args = json!({ "id": id, "from": version, "to": null });
    let answer = setup.app.call("compare_versions", args).unwrap();
    assert_eq!(answer["type"], "lines");
    assert_eq!(answer["hasChangedWords"], true);
    let text = answer.to_string();
    assert!(text.contains("removed") && text.contains("added"));
    assert!(!text.contains("https://"), "it names no address: {text}");
}

#[test]
fn a_version_of_another_article_is_not_found() {
    let setup = Setup::new();
    let (id, _) = setup.article("a.example");
    let (_, other) = setup.article("b.example");
    for version in [
        &other.to_string(),
        // That of the article, one that nobody has, and nonsense.
        &id.to_string(),
        &Uuid::now_v7().to_string(),
        "../x",
        "' OR 1",
        "",
    ] {
        setup.assert_unknown(id, version);
    }
    assert!(
        !setup
            .store
            .kept_versions(other)
            .unwrap_or_default()
            .iter()
            .any(|one| one.is_read)
    );
}

/// Two feeds have the story. What the hostile one said before is in the library, under an ID that a script
/// in the UI could guess or keep.
#[test]
fn a_version_of_another_site_is_not_found() {
    let setup = Setup::new();
    let evil = setup.feed("evil.example");
    let own = |text: &str| NewItem {
        link: Some(url("https://evil.example/own")),
        ..entry(evil, "evil.example", text, "https://evil.example/1")
    };
    let bad = setup.save(own("A lie. "));
    setup.save(own("Another lie. "));
    let news = setup.feed("news.example");
    let says = |text| entry(news, "news.example", text, "https://news.example/1");
    let good = setup.save(says("One lamp. "));
    setup.save(says("Two lamps. "));
    let joins = entry(
        evil,
        "evil.example",
        "The third lie. ",
        "https://evil.example/1",
    );
    setup.save(joins);

    assert_eq!(setup.list(good).as_array().unwrap().len(), 2);
    assert!(!setup.open(good).to_string().contains("lie"));
    let lies = setup.store.kept_versions(bad).unwrap();
    assert!(!lies.is_empty());
    for lie in lies {
        setup.assert_unknown(good, &lie.id.to_string());
    }
}

#[test]
fn links_of_an_old_version_open() {
    let setup = Setup::new();
    let (id, version) = setup.article("a.example");
    let version = version.to_string();
    let view = setup.open_version(id, &version).unwrap();
    assert_eq!(view["links"], json!(["https://a.example/1"]));
    setup
        .open_link(id, Some(&version), "https://a.example/1")
        .unwrap();
    setup.open_link(id, None, "https://a.example/2").unwrap();
    let opened = setup.app.opened.lock().unwrap();
    assert_eq!(*opened, ["https://a.example/1", "https://a.example/2"]);
}

#[test]
fn a_link_that_is_in_no_version_is_refused() {
    let setup = Setup::new();
    let feed = setup.feed("a.example");
    let says = |text, link| entry(feed, "a.example", text, link);
    let id = setup.save(says("One lamp. ", "javascript:alert(1)"));
    setup.save(says("Two lamps. ", "https://a.example/2"));
    let version = setup.store.article(id).unwrap().unwrap().history;
    let version = version.compare_with.unwrap().to_string();
    for (version, link) in [
        // Not a link that opens, whichever text has it.
        (Some(&*version), "javascript:alert(1)"),
        // One of the other text.
        (Some(&*version), "https://a.example/2"),
        (None, "javascript:alert(1)"),
        (None, "https://evil.example/"),
    ] {
        let answer = setup.open_link(id, version, link);
        assert_eq!(answer, Err(json!("not_found")), "{link}");
    }
    assert!(setup.app.opened.lock().unwrap().is_empty());
}

/// Some feeds give the address of the episode as the page of the entry, and it can hold the token of
/// somebody who pays. Once it changed, only the old version still has the old one.
#[test]
fn an_old_version_does_not_tell_the_address_of_its_episode() {
    let setup = Setup::new();
    let feed = setup.feed("a.example");
    let says = |text, token| {
        let address = format!("https://sound.example/{token}/1.mp3");
        let sound = url(&address);
        let mut item = entry(feed, "a.example", text, "https://a.example/1");
        item.blocks.push(Block {
            id: 1,
            kind: BlockKind::Audio { src: sound.clone() },
        });
        NewItem {
            link: Some(sound.clone()),
            audio: Some(Audio {
                url: sound,
                seconds: None,
            }),
            ..item
        }
    };
    let id = setup.save(says("One lamp. ", "secret-1"));
    setup.save(says("Two lamps. ", "secret-2"));
    let version = setup.list(id)[1]["id"].as_str().unwrap().to_owned();
    let view = setup.open_version(id, &version).unwrap();
    assert!(view["blocks"].to_string().contains("One lamp."));
    assert!(!view.to_string().contains("secret"), "{view}");
    assert_eq!(
        (&view["url"], &view["episode"]),
        (&json!(null), &json!(null))
    );
    assert_eq!(view["media"], json!([]));
    let args = json!({ "id": id, "from": version, "to": null });
    let comparison = setup.app.call("compare_versions", args).unwrap();
    assert!(!comparison.to_string().contains("secret"));
}

#[test]
fn the_newest_text_takes_the_place_of_a_saved_one_and_the_ui_hears_of_it() {
    let setup = Setup::new();
    let feed = setup.feed("a.example");
    let says = |text| entry(feed, "a.example", text, "https://a.example/1");
    let id = setup.save(says("One lamp. "));
    setup.store.set_saved(id, true).unwrap();
    setup.save(says("Two lamps. "));
    let view = setup.open(id);
    assert!(view["blocks"].to_string().contains("One lamp."));
    let waiting = &view["history"]["waiting"];
    assert_eq!(waiting["why"], "saved");
    let newer = setup.open_version(id, waiting["id"].as_str().unwrap());
    assert!(newer.unwrap()["blocks"].to_string().contains("Two lamps."));

    let changes = setup.app.changes();
    let args = json!({ "id": id });
    // A second click is harmless.
    for _ in 0..2 {
        setup.app.call("show_newest", args.clone()).unwrap();
    }
    assert!(setup.app.changes() > changes);
    let view = setup.open(id);
    assert!(view["blocks"].to_string().contains("Two lamps."));
    assert_eq!(
        (&view["saved"], &view["history"]["waiting"]),
        (&json!(true), &json!(null))
    );
    assert_eq!(setup.list(id)[1]["isSaved"], true);
}

/// The feed has the whole text, and the user always wants the page.
#[test]
fn a_page_that_fails_beside_its_saved_text_does_not_call_that_the_text_of_the_feed() {
    let setup = Setup::new();
    let feed = setup.feed("a.example");
    setup.store.set_feed_full_page(feed, true).unwrap();
    let link = "https://a.example/1";
    let says = |text| NewItem {
        link: Some(url(link)),
        ..entry(feed, "a.example", text, link)
    };
    let id = setup.save(says("One lamp. "));
    let stored = setup.store.article(id).unwrap().unwrap();
    // All that the feed has, and more.
    let lines = ["One lamp. More", "Only the page counts the windows."];
    let paragraph = |line: &str| Block {
        id: 0,
        kind: BlockKind::Paragraph {
            text: vec![Inline::Text(line.into())],
        },
    };
    let page = NewPage {
        loaded_for: stored.feed_version,
        final_url: url(link),
        metadata: Metadata::default(),
        tags: vec![],
        blocks: lines.map(paragraph).to_vec(),
        text: lines.join("\n"),
    };
    setup.store.save_page(id, page).unwrap();
    setup.store.set_saved(id, true).unwrap();
    setup.save(says("Two lamps. "));

    let changes = setup.app.changes();
    setup.open(id);
    common::until("the page failed", || setup.app.changes() > changes);
    // As the UI asks after a change. To open it again would load again.
    let args = json!({ "id": id, "asked": false });
    let view = setup.app.call("open_article", args).unwrap();
    assert!(view["blocks"].to_string().contains(lines[1]));
    assert_eq!(view["missing"], "update", "{}", view["pageError"]);
}

const FIRST: &str = "The council counted one lamp in the harbour on Monday. It says that the lamp stays lit all \
                     night, that ships can see it from far away, and that nobody has to pay for the oil.";
const CORRECTED: &str = "The council counted two lamps in the harbour on Monday. It says that both stay lit all \
                         night, that ships can see them from far away, and that nobody has to pay for the oil.";
const CUT: &str = "The council counted two lamps in the harbour.";

/// The feed of the local site, with the whole text of its one story.
fn whole_story(site: &common::Setup, text: &str) -> String {
    let link = site.url("/story");
    let item = format!(
        "<item><guid>{link}</guid><title>The lamps</title><link>{link}</link><content:encoded \
         xmlns:content=\"http://purl.org/rss/1.0/modules/content/\"><![CDATA[<p>{text}</p>]]></content:encoded></item>"
    );
    common::rss("Harbour news", &item)
}

/// A feed gives a text, then a corrected one, then one that lost more than half. `then` gets the article
/// after the first text. Afterwards the reader has the story and its list of versions.
fn after_all_texts(then: impl FnOnce(&common::Setup, &str)) -> (common::Setup, String) {
    let setup = common::Setup::new();
    let feed = setup.add("/feed", &whole_story(&setup, FIRST));
    let list = json!({ "list": { "type": "feed", "id": feed }, "cursor": null });
    let id = setup.call("articles_in", list).unwrap()["items"][0]["id"].clone();
    let id = id.as_str().unwrap().to_owned();
    then(&setup, &id);
    for text in [CORRECTED, CUT] {
        setup.serve("/feed", common::xml(&whole_story(&setup, text)));
        setup.call("refresh", json!({})).unwrap();
    }
    (setup, id)
}

/// The words of a view, and why a newer text waits beside them.
fn shown(view: &Value) -> (String, &Value) {
    let text = view["blocks"][0]["kind"]["Paragraph"]["text"][0]["Text"].as_str();
    let text = text.unwrap_or_else(|| panic!("{view}"));
    (text.to_owned(), &view["history"]["waiting"]["why"])
}

#[test]
fn a_corrected_text_is_shown_and_a_line_tells_of_a_cut_one() {
    let (setup, id) = after_all_texts(|_, _| {});
    let args = json!({ "id": id, "asked": true });
    let view = setup.call("open_article", args.clone()).unwrap();
    assert_eq!(shown(&view), (CORRECTED.into(), &json!("short")));
    assert_eq!(view["history"]["count"], 3);
    setup.call("show_newest", json!({ "id": id })).unwrap();
    let view = setup.call("open_article", args).unwrap();
    assert_eq!(shown(&view), (CUT.into(), &json!(null)));
    assert_eq!(setup.hits("/story"), 0, "the feed has the whole text");
}

#[test]
fn a_saved_text_stays_and_a_line_tells_of_the_newest() {
    let (setup, id) = after_all_texts(|setup, id| {
        let args = json!({ "id": id, "saved": true });
        setup.call("set_saved", args).unwrap();
    });
    let args = json!({ "id": id, "asked": true });
    let view = setup.call("open_article", args).unwrap();
    assert_eq!(shown(&view), (FIRST.into(), &json!("saved")));
    let waiting = &view["history"]["waiting"]["id"];
    let args = json!({ "id": id, "version": waiting });
    let newest = setup.call("open_version", args).unwrap();
    assert_eq!(shown(&newest).0, CUT);
}
