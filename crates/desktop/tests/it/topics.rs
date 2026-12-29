//! Topics, through the commands. The feeds of the catalogue are real, so nothing that follows them may reach a
//! network.

use crate::common::{Setup, item, rss};
use feedstone_core::catalogue;
use serde_json::{Value, json};

fn topics(setup: &Setup) -> Value {
    setup.call("topics", json!({})).unwrap()
}

fn feed(setup: &Setup, id: &str) -> Value {
    let feeds = setup.call("feeds", json!({})).unwrap();
    let mut feeds = feeds.as_array().unwrap().iter();
    feeds.find(|feed| feed["id"] == id).unwrap().clone()
}

fn set_feed_topic(setup: &Setup, id: &str, topic: Value) -> Result<Value, Value> {
    setup.call("set_feed_topic", json!({ "id": id, "topic": topic }))
}

#[test]
fn unknown_topics_are_refused() {
    let setup = Setup::offline();
    let id = setup
        .store()
        .add_feed(&"https://a.example/feed".parse().unwrap(), "Mine", None);
    let id = id.unwrap().to_string();
    setup
        .call("set_topics", json!({ "ids": ["space"] }))
        .unwrap();
    let topic = json!({ "type": "topic", "id": "rust" });
    set_feed_topic(&setup, &id, topic).unwrap();
    let before = (topics(&setup), feed(&setup, &id), setup.changes());
    let not_allowed = Err(json!("not_allowed"));
    for name in [
        "",
        "nonsense",
        "Space",
        "space ",
        "../x",
        "' OR 1",
        "sp\u{200b}ace",
    ] {
        let answer = setup.call("set_topics", json!({ "ids": ["rust", name] }));
        assert_eq!(answer, not_allowed, "{name:?}");
        let topic = json!({ "type": "topic", "id": name });
        assert_eq!(set_feed_topic(&setup, &id, topic), not_allowed, "{name:?}");
    }
    // Each is known, but they are more than there are.
    let many = vec!["rust"; catalogue::topics().len() + 1];
    assert_eq!(
        setup.call("set_topics", json!({ "ids": many })),
        not_allowed
    );
    // Not one of the choices.
    for topic in [
        json!(null),
        json!("rust"),
        json!({ "type": "all" }),
        json!({ "type": "topic" }),
    ] {
        assert!(
            set_feed_topic(&setup, &id, topic.clone()).is_err(),
            "{topic}"
        );
    }
    let after = (topics(&setup), feed(&setup, &id), setup.changes());
    assert_eq!(after, before);
}

#[test]
fn a_topic_is_given_only_to_a_feed_that_is_followed() {
    let setup = Setup::offline();
    for id in ["01941f29-7c00-7000-8000-000000000000", "../x"] {
        let answer = set_feed_topic(&setup, id, json!({ "type": "none" }));
        assert_eq!(answer, Err(json!("not_found")), "{id}");
    }
}

#[test]
fn the_topics_come_with_the_numbers_of_their_feeds() {
    let setup = Setup::offline();
    let ids = json!({ "ids": ["rust_blog", "lwn"] });
    setup.call("follow_catalogue", ids).unwrap();
    let mine = setup
        .store()
        .add_feed(&"https://a.example/feed".parse().unwrap(), "Mine", None);
    let mine = mine.unwrap().to_string();
    let before = setup.changes();
    setup
        .call("set_topics", json!({ "ids": ["space", "programming"] }))
        .unwrap();
    assert_eq!(setup.changes(), before + 1);
    let answer = topics(&setup);
    assert_eq!(answer["chosen"], json!(["programming", "space"]));
    assert_eq!(answer["suggested"], json!([]));
    assert_eq!(answer["feeds"]["rust"], 1);
    assert_eq!(answer["feeds"]["space"], Value::Null);
    assert_eq!(answer["without"], json!([mine]));
    setup.call("set_topics", json!({ "ids": [] })).unwrap();
    assert_eq!(topics(&setup)["chosen"], json!([]));
}

#[test]
fn a_feed_says_its_topics_and_what_was_chosen() {
    let setup = Setup::offline();
    setup
        .call("follow_catalogue", json!({ "ids": ["rust_blog"] }))
        .unwrap();
    let feeds = setup.call("feeds", json!({})).unwrap();
    let id = feeds[0]["id"].as_str().unwrap().to_owned();
    let shown = || {
        let feed = feed(&setup, &id);
        json!([feed["topics"], feed["topicChoice"], feed["lostTopics"]])
    };
    let automatic = json!([["rust"], { "type": "automatic" }, false]);
    assert_eq!(shown(), automatic);
    let space = json!({ "type": "topic", "id": "space" });
    set_feed_topic(&setup, &id, space.clone()).unwrap();
    assert_eq!(shown(), json!([["space"], space, false]));
    set_feed_topic(&setup, &id, json!({ "type": "none" })).unwrap();
    assert_eq!(shown(), json!([[], { "type": "none" }, false]));
    set_feed_topic(&setup, &id, json!({ "type": "automatic" })).unwrap();
    assert_eq!(shown(), automatic);
}

#[test]
fn a_pick_says_its_topic_and_the_reader_those_of_the_feed() {
    let setup = Setup::new();
    let feed = setup.add("/feed", &rss("A feed", &item("One", "", "Text")));
    let article = setup.article("One");
    set_feed_topic(&setup, &feed, json!({ "type": "topic", "id": "space" })).unwrap();
    // The reason names what was chosen: here the topic above.
    setup
        .call("set_topics", json!({ "ids": ["science"] }))
        .unwrap();
    let priority = &setup.home()["priority"];
    assert_eq!(priority[0]["id"], article);
    assert_eq!(
        priority[0]["reason"],
        json!({ "code": "topic", "topic": "science" })
    );
    let open = json!({ "id": article, "asked": false });
    let shown = setup.call("open_article", open).unwrap();
    assert_eq!(shown["topics"], json!(["space"]));
}
