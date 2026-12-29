//! An AI with a key through the commands, with secrets in memory and servers on this computer.

use std::{fs, sync::Arc, thread};

use feedstone_core::{
    ai::format::{Model, Thinking},
    fetch::Reach,
    secrets::{SecretError, SecretId, SecretKind, Secrets},
    store::{
        Store,
        ai::{AiSession, JobKind, ModelChoice, PaidBy, Provider},
    },
};
use jiff::Timestamp;
use serde_json::{Value, json};
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{method, path},
};

use crate::{
    common::{Folder, new_server, until, wait},
    sync::Synced,
};

const KEY: &str = "sk-made-up-correct";
const LOCAL: &str = "dev.feedstone.app.local";
const LIST: &str = "/v1/models";

fn an_ai() -> MockServer {
    let server = new_server();
    let list = json!({"data": [{"id": "a"}, {"id": "b"}, {"id": "x\u{202e}y"}]});
    let answer = json!({
        "choices": [{"finish_reason": "stop", "message": {"content": r#"{"color":"blue"}"#}}],
        "usage": {"prompt_tokens": 60, "completion_tokens": 9},
    });
    let list = ResponseTemplate::new(200).set_body_json(list);
    let answer = ResponseTemplate::new(200).set_body_json(answer);
    wait(async {
        let get = Mock::given(method("GET")).and(path(LIST));
        get.respond_with(list).mount(&server).await;
        let post = Mock::given(method("POST")).and(path("/v1/chat/completions"));
        post.respond_with(answer).mount(&server).await;
    });
    server
}

fn hits(server: &MockServer) -> usize {
    wait(server.received_requests()).unwrap().len()
}

fn at(server: &MockServer) -> String {
    format!("{}/v1", server.uri())
}

fn own(address: &str, key: Value) -> Value {
    json!({ "provider": "own", "address": address, "key": key })
}

fn status(app: &Synced) -> Value {
    app.call("ai_status", json!({})).unwrap()
}

/// Connects this server without a key, and gives its ID.
fn connect(app: &Synced, server: &MockServer) -> String {
    let connected = app.call("connect_ai", own(&at(server), json!(null)));
    assert_eq!(connected, Ok(json!({ "type": "connected" })));
    app.dialogs.take_asked();
    let all = status(app);
    let mut all = all["connections"].as_array().unwrap().iter();
    let one = all.find(|one| one["address"] == at(server)).unwrap();
    one["id"].as_str().unwrap().to_owned()
}

fn choose(app: &Synced, id: &str, model: Value) -> Result<Value, Value> {
    let args = json!({ "job": "labels", "connection": id, "model": model });
    app.call("choose_ai_model", args)
}

fn automatic(app: &Synced, on: bool) -> Result<Value, Value> {
    app.call(
        "set_ai_automatic",
        json!({ "job": "labels", "automatic": on }),
    )
}

fn tokens(id: &str, most: Value) -> Value {
    json!({ "limit": { "type": "tokens", "connection": id, "most": most } })
}

fn dollars(most: u64) -> Value {
    json!({ "limit": { "type": "dollars", "most": most } })
}

/// A folder where private feeds of these names are followed, with the IDs of all.
fn with_private_feeds(names: &[&str]) -> (Folder, Vec<String>) {
    let folder = Folder::new();
    let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
    let add = |(n, name): (usize, &&str)| {
        let url = format!("https://news.example/{n}").parse().unwrap();
        let id = store.add_feed(&url, name, None).unwrap();
        store.set_feed_private(id, true).unwrap();
        id.to_string()
    };
    let ids = names.iter().enumerate().map(add).collect();
    (folder, ids)
}

fn open(folder: Folder) -> Synced {
    Synced::open(LOCAL, folder, Arc::default())
}

#[test]
fn an_ai_is_connected_chosen_and_disconnected() {
    let (app, server) = (Synced::new(), an_ai());
    let address = at(&server);
    let connected = app.call("connect_ai", own(&address, json!(KEY)));
    assert_eq!(connected, Ok(json!({ "type": "connected" })));
    let id = status(&app)["connections"][0]["id"].clone();
    let shown = json!({
        "id": id, "provider": "own", "address": address, "hasKey": true, "isHere": true,
        "tokenLimit": null, "waits": null, "pause": null,
    });
    assert_eq!(status(&app)["connections"], json!([shown]));
    let id = id.as_str().unwrap();
    let models = app.call("ai_models", json!({ "id": id })).unwrap();
    assert_eq!(models["problem"], json!(null));
    let names = models["models"].as_array().unwrap().iter();
    // One whose name would turn the text around is not offered.
    let names: Vec<_> = names.map(|model| model["id"].as_str().unwrap()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(choose(&app, id, json!("a")), Ok(json!(true)));

    // After a restart the key is read when it is needed.
    let app = app.restart();
    let job = json!([{
        "job": "labels", "connection": id, "model": "a", "automatic": false, "waits": null,
    }]);
    assert_eq!(status(&app)["jobs"], job);
    let test = json!({ "id": id, "model": "b" });
    assert_eq!(app.call("test_ai", test), Ok(json!(true)));
    assert!(app.dialogs.take_asked().is_empty());

    let gone = app.call("disconnect_ai", json!({ "id": id }));
    assert_eq!(gone, Ok(json!(null)));
    let after = status(&app);
    assert_eq!(after["connections"], json!([]));
    assert_eq!(after["keyLeft"], json!(false));
    assert_eq!(after["jobs"][0]["waits"], "not_connected");
    let place = SecretId::new(SecretKind::Ai, format!("own {address} key")).unwrap();
    assert!(app.secrets.get(&place).unwrap().is_none());
}

/// Each of these lets an AI do more, or somebody else read the articles.
#[test]
fn each_of_these_asks() {
    let names = ["n1", "n2", "n3", "n4", "n5", "n6", "n7", "n8"];
    let (folder, feeds) = with_private_feeds(&names);
    let app = open(folder);
    let (server, other) = (an_ai(), an_ai());
    let asked = |answer: Result<Value, Value>, question: &str| {
        assert_eq!(answer, Ok(json!(true)), "{question}");
        let asked = app.dialogs.take_asked();
        assert_eq!(asked.len(), 1, "{question}: {asked:?}");
        assert!(asked[0].starts_with(question), "{asked:?}");
    };
    let quiet = |answer: Result<Value, Value>| {
        assert_eq!(answer, Ok(json!(true)));
        assert!(app.dialogs.take_asked().is_empty());
    };
    app.call("connect_ai", own(&at(&server), json!(null)))
        .unwrap();
    let question = app.dialogs.take_asked();
    assert!(question[0].starts_with("ConnectAi") && question[0].contains(&at(&server)));
    let (id, second) = (connect(&app, &server), connect(&app, &other));

    let allow = |id: &str, allowed| app.call("set_feed_ai", json!({"id": id, "allowed": allowed}));
    asked(allow(&feeds[0], true), "AllowFeedAi { name: \"n1\" }");
    quiet(allow(&feeds[0], true));
    quiet(allow(&feeds[0], false));

    // For a job that does nothing by itself a choice needs none.
    quiet(choose(&app, &id, json!("a")));
    asked(automatic(&app, true), "AutomaticAi");
    quiet(automatic(&app, true));
    quiet(choose(&app, &id, json!("a")));
    asked(choose(&app, &id, json!("b")), "ChangeAi");
    asked(choose(&app, &second, json!("b")), "ChangeAi");
    asked(choose(&app, &second, json!(null)), "ChangeAi");
    assert_eq!(status(&app)["jobs"][0]["waits"], "auto");
    quiet(automatic(&app, false));

    let limit = |limit| app.call("set_ai_limit", limit);
    asked(
        limit(dollars(6_000_000_000)),
        "RaiseAiDollars { limit: 6000000000 }",
    );
    quiet(limit(dollars(1)));
    quiet(limit(tokens(&id, json!(0))));
    // The one request above it, and only that one.
    let test = || app.call("test_ai", json!({ "id": id, "model": "a" }));
    asked(test(), "PassAiLimit");
    asked(test(), "PassAiLimit");
    asked(limit(tokens(&id, json!(9_000))), "RaiseAiTokens");
    asked(limit(tokens(&id, json!(null))), "RaiseAiTokens");
    quiet(test());
}

/// Connects an AI outside of this computer, without asking it, and chooses its one model, which has no price.
fn chosen_outside(store: &Store, provider: Provider, address: &str) -> AiSession {
    let address = address.parse().unwrap();
    let paid_by = match provider {
        Provider::Own => PaidBy::Nothing,
        _ => PaidBy::Key,
    };
    let session = store.connect_ai(provider, &address, paid_by, Reach::Public);
    let session = session.unwrap();
    let model = Model {
        id: "a".into(),
        name: "a".into(),
        prices: None,
        thinking: Thinking::Unknown,
        marks_cache: false,
        longest_input: None,
        longest_answer: None,
        answer_limit: "max_tokens",
    };
    let models = [model];
    store
        .set_ai_models(session, &models, Timestamp::now())
        .unwrap();
    let named = ModelChoice::Named("a".into());
    store
        .choose_ai(JobKind::Labels, None, session, &named)
        .unwrap();
    session
}

/// Nobody could say what it costs, so the limit in dollars would never stop it.
#[test]
fn a_model_without_a_price_needs_a_limit() {
    for (provider, address) in [
        (Provider::OpenAi, "https://api.openai.com/v1"),
        (Provider::Own, "https://ai.example/v1"),
    ] {
        let folder = Folder::new();
        let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
        let id = chosen_outside(&store, provider, address)
            .connection
            .to_string();
        drop(store);
        let app = open(folder);
        assert_eq!(status(&app)["jobs"][0]["waits"], "needs_limit", "{address}");
        assert_eq!(automatic(&app, true), Err(json!("needs_limit")));
        assert!(app.dialogs.take_asked().is_empty());
        app.call("set_ai_limit", tokens(&id, json!(1_000))).unwrap();
        assert_eq!(automatic(&app, true), Ok(json!(true)), "{address}");
        // Without the limit it would go on for ever.
        app.dialogs.take_asked();
        assert_eq!(
            app.call("set_ai_limit", tokens(&id, json!(null))),
            Ok(json!(true))
        );
        assert_eq!(status(&app)["jobs"][0]["waits"], "needs_limit", "{address}");
    }
}

/// All private feeds go to an AI on this computer. Outside it, only those that the user allowed.
#[test]
fn the_question_names_the_private_feeds_that_go_along() {
    let (folder, feeds) = with_private_feeds(&["open", "shut", "also shut"]);
    let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
    store
        .set_ai_allowed(feeds[0].parse().unwrap(), true)
        .unwrap();
    let session = chosen_outside(&store, Provider::Own, "https://ai.example/v1");
    drop(store);
    let app = open(folder);
    // One outside needs a limit first, and until then nothing is asked.
    assert_eq!(status(&app)["jobs"][0]["waits"], "needs_limit");
    assert_eq!(automatic(&app, true), Err(json!("needs_limit")));
    assert!(app.dialogs.take_asked().is_empty());
    let id = session.connection.to_string();
    let limit = app.call("set_ai_limit", tokens(&id, json!(1_000)));
    assert_eq!(limit, Ok(json!(true)));
    assert!(app.dialogs.take_asked()[0].starts_with("RaiseAiTokens"));
    assert_eq!(automatic(&app, true), Ok(json!(true)));
    let question = &app.dialogs.take_asked()[0];
    assert!(
        question.contains(r#"private_feeds: ["open"], left_out: 2"#),
        "{question}"
    );
}

#[test]
fn a_refused_question_changes_nothing() {
    // Each in an app of its own, because after a refusal nothing is asked for a while.
    thread::scope(|scope| {
        for (command, args, no) in REFUSED {
            scope.spawn(move || refused(command, args, no));
        }
    });
}

type Args = fn(id: &str, feed: &str, other: &str) -> Value;

const REFUSED: [(&str, Args, Value); 6] = [
    (
        "connect_ai",
        |_, _, other| own(other, json!(KEY)),
        Value::Null,
    ),
    (
        "set_ai_limit",
        |_, _, _| dollars(6_000_000_000),
        Value::Bool(false),
    ),
    (
        "set_ai_limit",
        |id, _, _| tokens(id, json!(1)),
        Value::Bool(false),
    ),
    (
        "set_feed_ai",
        |_, feed, _| json!({ "id": feed, "allowed": true }),
        Value::Bool(false),
    ),
    (
        "test_ai",
        |id, _, _| json!({ "id": id, "model": "a" }),
        Value::Bool(false),
    ),
    (
        "choose_ai_model",
        |id, _, _| json!({ "job": "labels", "connection": id, "model": null }),
        Value::Bool(false),
    ),
];

fn refused(command: &str, args: Args, no: Value) {
    let (folder, feeds) = with_private_feeds(&["secret"]);
    let app = open(folder);
    let (server, other) = (an_ai(), an_ai());
    let id = connect(&app, &server);
    choose(&app, &id, json!("a")).unwrap();
    automatic(&app, true).unwrap();
    let limited = app.call("set_ai_limit", tokens(&id, json!(0)));
    assert_eq!(limited, Ok(json!(true)));
    let before = status(&app);
    app.dialogs.take_asked();
    app.dialogs.agree(false);
    let place = SecretId::new(SecretKind::Ai, format!("own {} key", at(&other))).unwrap();
    let sent = hits(&server);
    let args = args(&id, &feeds[0], &at(&other));
    assert_eq!(app.call(command, args.clone()), Ok(no), "{command}");
    assert_eq!(app.dialogs.take_asked().len(), 1, "{command}");
    // A script could ask again until the user clicks the wrong button, also with another question.
    let more = [(command, args), ("set_ai_limit", dollars(7_000_000_000))];
    for (next, args) in more {
        assert_eq!(app.call(next, args), Err(json!("too_soon")), "{command}");
    }
    assert!(app.dialogs.take_asked().is_empty());
    assert_eq!(status(&app), before, "{command}");
    assert_eq!((hits(&server), hits(&other)), (sent, 0));
    assert!(app.secrets.get(&place).unwrap().is_none());
}

#[test]
fn what_cannot_work_is_not_asked() {
    let app = Synced::new();
    let known = |provider: &str, key: Value, address: Value| json!({ "provider": provider, "key": key, "address": address });
    for (args, code) in [
        (own("nonsense", json!(null)), "invalid_link"),
        (own("https://me:x@1.1.1.1/v1", json!(KEY)), "invalid_link"),
        (own("https://1.1.1.1/v1?key=x", json!(KEY)), "invalid_link"),
        (own("http://1.1.1.1/v1", json!(KEY)), "needs_https"),
        (own("https://1.1.1.1/v1", json!("")), "bad_key"),
        (own("https://1.1.1.1/v1", json!("a\nb")), "bad_key"),
        (known("own", json!(KEY), json!(null)), "invalid_link"),
        (known("openai", json!(null), json!(null)), "bad_key"),
        // Our own address only, or the key could go elsewhere under a known name.
        (
            known("openai", json!(KEY), json!("https://1.1.1.1/v1")),
            "not_allowed",
        ),
        (known("somebody", json!(KEY), json!(null)), "unknown"),
    ] {
        let answer = app.call("connect_ai", args.clone());
        match code {
            // Tauri itself answers with a sentence, which the UI turns into this.
            "unknown" => assert!(answer.is_err()),
            code => assert_eq!(answer, Err(json!(code)), "{args}"),
        }
    }
    assert_eq!(automatic(&app, true), Err(json!("no_choice")));
    assert!(app.dialogs.take_asked().is_empty());

    // "Auto" can be stored, and does nothing yet.
    let server = an_ai();
    let id = connect(&app, &server);
    assert_eq!(choose(&app, &id, json!(null)), Ok(json!(true)));
    assert_eq!(automatic(&app, true), Err(json!("auto")));
    let (folder, _) = with_private_feeds(&[]);
    let store = Store::open(&folder.0.join("feedstone.db")).unwrap();
    let url = "https://news.example/".parse().unwrap();
    let public = store.add_feed(&url, "", None).unwrap().to_string();
    drop(store);
    let app = open(folder);
    let allow = app.call("set_feed_ai", json!({ "id": public, "allowed": true }));
    assert_eq!(allow, Err(json!("not_allowed")));
    assert!(app.dialogs.take_asked().is_empty());
}

#[test]
fn a_model_that_fails_the_test_is_not_chosen() {
    let (app, server) = (Synced::new(), an_ai());
    let id = connect(&app, &server);
    assert_eq!(choose(&app, &id, json!("a")), Ok(json!(true)));
    let before = status(&app)["jobs"].clone();
    assert_eq!(choose(&app, &id, json!("gone")), Err(json!("model_gone")));
    wait(server.reset());
    let words = json!({"choices": [{"finish_reason": "stop", "message": {"content": "blue"}}]});
    let words = ResponseTemplate::new(200).set_body_json(words);
    wait(
        Mock::given(method("POST"))
            .respond_with(words)
            .mount(&server),
    );
    assert_eq!(choose(&app, &id, json!("b")), Err(json!("model_failed")));
    assert_eq!(status(&app)["jobs"], before);
}

#[test]
fn the_same_with_v1_is_suggested() {
    let (app, server) = (Synced::new(), an_ai());
    let answer = app.call("connect_ai", own(&server.uri(), json!(null)));
    let suggested = json!({ "type": "suggestion", "address": at(&server) });
    assert_eq!(answer, Ok(suggested));
    assert_eq!(status(&app)["connections"], json!([]));
}

#[test]
fn a_store_that_refuses_connects_nothing_and_is_left_alone() {
    let (app, server) = (Synced::new(), an_ai());
    for (error, code) in [
        (SecretError::Denied, "no_access"),
        (SecretError::Unavailable, "no_secret_store"),
    ] {
        app.secrets.fail(Some(error));
        let answer = app.call("connect_ai", own(&at(&server), json!(KEY)));
        assert_eq!(answer, Err(json!(code)));
        assert_eq!(status(&app)["connections"], json!([]));
    }
    app.secrets.fail(None);
    app.call("connect_ai", own(&at(&server), json!(KEY)))
        .unwrap();
    let app = app.restart();
    let id = status(&app)["connections"][0]["id"].clone();
    app.secrets.fail(Some(SecretError::Denied));
    let retry = || app.call("retry_ai", json!({ "id": id }));
    assert_eq!(retry(), Err(json!("no_access")));
    assert_eq!(status(&app)["connections"][0]["waits"], "no_access");
    // macOS could ask for each.
    assert_eq!(retry(), Err(json!("too_soon")));
    app.secrets.fail(None);
    app.dialogs.rest();
    assert_eq!(retry(), Ok(json!(null)));
    assert_eq!(status(&app)["connections"][0]["waits"], json!(null));

    // The next start deletes what could not be deleted.
    app.secrets.fail(Some(SecretError::Denied));
    let gone = app.call("disconnect_ai", json!({ "id": id }));
    assert_eq!(gone, Err(json!("no_access")));
    assert_eq!(status(&app)["connections"], json!([]));
    assert_eq!(status(&app)["keyLeft"], json!(true));
    app.secrets.fail(None);
    let app = app.restart();
    until("the key is deleted", || {
        status(&app)["keyLeft"] == json!(false)
    });
}

/// Every command is called, with an AI that says all it hears again. No answer, question, event or file has the key.
#[test]
fn status_has_no_secret() {
    let (app, server, echo) = (Synced::new(), an_ai(), new_server());
    let says_again = |request: &wiremock::Request| {
        let key = request.headers.get("authorization");
        let key = key.map_or("", |key| key.to_str().unwrap());
        ResponseTemplate::new(403).set_body_json(json!({ "error": { "message": key } }))
    };
    wait(
        Mock::given(method("GET"))
            .respond_with(says_again)
            .mount(&echo),
    );
    let mut answers = vec![
        app.call("connect_ai", own(&at(&echo), json!(KEY))),
        app.call(
            "connect_ai",
            own(&format!("https://me:{KEY}@1.1.1.1/"), json!(KEY)),
        ),
        app.call("connect_ai", own(&at(&server), json!([KEY]))),
        app.call("connect_ai", own(&at(&server), json!({ KEY: 1 }))),
    ];
    assert!(answers.iter().all(Result::is_err), "{answers:?}");
    app.call("connect_ai", own(&at(&server), json!(KEY)))
        .unwrap();
    let id = status(&app)["connections"][0]["id"].clone();
    for (command, args) in [
        ("ai_status", json!({})),
        ("ai_models", json!({ "id": id })),
        ("test_ai", json!({ "id": id, "model": "a" })),
        ("retry_ai", json!({ "id": id })),
        (
            "choose_ai_model",
            json!({ "job": "labels", "connection": id, "model": "a" }),
        ),
        (
            "set_ai_automatic",
            json!({ "job": "labels", "automatic": true }),
        ),
        ("set_ai_limit", dollars(9_000_000_000)),
        ("settings", json!({})),
        ("sync_status", json!({})),
    ] {
        let answer = app.call(command, args);
        assert!(answer.is_ok(), "{command}: {answer:?}");
        answers.push(answer);
    }
    let events = app.events.lock().unwrap().clone();
    let said = format!("{answers:?} {events:?} {:?}", app.dialogs.take_asked());
    assert!(!said.contains(KEY), "{said}");
    let mut read = 0;
    for file in fs::read_dir(&app.folder.0).unwrap() {
        let file = file.unwrap().path();
        if file.is_file() {
            let bytes = fs::read(&file).unwrap();
            let mut parts = bytes.windows(KEY.len());
            assert!(!parts.any(|part| part == KEY.as_bytes()), "{file:?}");
            read += 1;
        }
    }
    assert!(read > 0);
}

/// Whatever its UI shows. A script in its page could call them.
#[test]
fn other_channels_refuse_every_command() {
    let server = an_ai();
    let id = "018f0000-0000-7000-8000-000000000000";
    let calls = [
        ("ai_status", json!({})),
        ("connect_ai", own(&at(&server), json!(KEY))),
        ("disconnect_ai", json!({ "id": id })),
        ("ai_models", json!({ "id": id })),
        ("test_ai", json!({ "id": id, "model": "a" })),
        ("retry_ai", json!({ "id": id })),
        (
            "choose_ai_model",
            json!({ "job": "labels", "connection": id, "model": "a" }),
        ),
        (
            "set_ai_automatic",
            json!({ "job": "labels", "automatic": true }),
        ),
        ("set_ai_limit", dollars(9_000_000_000)),
        ("set_feed_ai", json!({ "id": id, "allowed": true })),
    ];
    let all = crate::config::COMMANDS.iter();
    let of_ai = all.filter(|name| name.split('_').any(|word| word == "ai"));
    assert_eq!(
        of_ai.count(),
        calls.len(),
        "a new one belongs into this test"
    );
    for channel in ["dev.feedstone.app", "dev.feedstone.app.dev"] {
        let app = Synced::open(channel, Folder::new(), Arc::default());
        for (command, args) in &calls {
            let answer = app.call(command, args.clone());
            assert_eq!(answer, Err(json!("not_allowed")), "{channel} {command}");
        }
        assert!(app.dialogs.take_asked().is_empty());
    }
    assert_eq!(hits(&server), 0);
}
