//! Finds podcasts by name, in Apple's directory.

use std::time::Duration;

use feedstone_core::{
    fetch::{Fetcher, Request},
    pipeline::{self, Pace},
    sources::podcasts::search_request,
};
use tokio::time::timeout;

use crate::api::{ErrorCode, Podcast};

/// For a search with its wait.
const TIME: Duration = Duration::from_secs(20);

/// Nothing for an empty text.
pub async fn find(fetcher: &Fetcher, pace: &Pace, text: &str) -> Result<Vec<Podcast>, ErrorCode> {
    let locale = sys_locale::get_locale().unwrap_or_default();
    match search_request(text, country(&locale)) {
        Some(request) => ask(fetcher, pace, request, TIME).await,
        None => Ok(vec![]),
    }
}

async fn ask(
    fetcher: &Fetcher,
    pace: &Pace,
    request: Request,
    time: Duration,
) -> Result<Vec<Podcast>, ErrorCode> {
    let found = timeout(time, pipeline::find_podcasts(request, fetcher, pace)).await;
    let found = found.map_err(|_| ErrorCode::Timeout)??;
    let podcasts = found.into_iter().map(|podcast| Podcast {
        title: podcast.title,
        author: podcast.author,
        link: podcast.feed.into(),
    });
    Ok(podcasts.collect())
}

/// The country in the name of a language, as in `es-AR` or `zh-Hans-CN`. Empty without one.
fn country(locale: &str) -> &str {
    let mut parts = locale.split(['-', '_', '.']).skip(1);
    let is_country = |part: &&str| part.len() == 2 && part.bytes().all(|c| c.is_ascii_uppercase());
    parts.find(is_country).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, time::Instant};

    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::any};

    use super::*;

    const FOUND: &str = r#"{"results": [
        {"collectionName": "Radio", "artistName": "Ada", "feedUrl": "https://radio.example/feed?key=1"},
        {"collectionName": "Home", "feedUrl": "http://192.168.0.1/feed"},
        {"collectionName": "Bad", "feedUrl": "file:///etc/passwd"}
    ]}"#;

    async fn server(answer: ResponseTemplate) -> (MockServer, Fetcher, Request) {
        let server = MockServer::start().await;
        Mock::given(any()).respond_with(answer).mount(&server).await;
        let place = ("127.0.0.1".to_owned(), server.address().port());
        let request = Request {
            url: server.uri().parse().unwrap(),
            max_bytes: 1_000_000,
            etag: None,
            last_modified: None,
            read: None,
        };
        (server, Fetcher::new(HashSet::from([place])), request)
    }

    #[tokio::test]
    async fn two_searches_are_three_seconds_apart() {
        let (_server, fetcher, request) =
            server(ResponseTemplate::new(200).set_body_string(FOUND)).await;
        let pace = Pace::new();
        let start = Instant::now();
        let search = || ask(&fetcher, &pace, request.clone(), TIME);
        let (one, two) = tokio::join!(search(), search());
        assert!(start.elapsed() >= Duration::from_secs(3));
        for found in [one, two] {
            let found = serde_json::to_value(found.unwrap()).unwrap();
            // A private one is refused later, by the command that adds it.
            let expected = serde_json::json!([
                { "title": "Radio", "author": "Ada", "link": "https://radio.example/feed?key=1" },
                { "title": "Home", "author": "", "link": "http://192.168.0.1/feed" },
            ]);
            assert_eq!(found, expected);
        }
    }

    #[tokio::test]
    async fn a_search_that_fails_answers_with_a_code() {
        for (answer, code) in [
            (ResponseTemplate::new(503), ErrorCode::Server),
            (ResponseTemplate::new(403), ErrorCode::Refused),
            (
                ResponseTemplate::new(200).set_body_string("<p>secret"),
                ErrorCode::NotAFeed,
            ),
            (
                ResponseTemplate::new(200).set_delay(Duration::from_secs(60)),
                ErrorCode::Timeout,
            ),
        ] {
            let (_server, fetcher, request) = server(answer).await;
            let time = Duration::from_secs(if code == ErrorCode::Timeout { 1 } else { 20 });
            let found = ask(&fetcher, &Pace::new(), request, time).await;
            assert_eq!(found.err(), Some(code));
        }
    }

    #[tokio::test]
    async fn an_empty_text_asks_nobody() {
        let fetcher = Fetcher::new(HashSet::new());
        let found = find(&fetcher, &Pace::new(), " \n ").await.unwrap();
        assert!(found.is_empty());
    }

    #[test]
    fn the_country_comes_from_the_system() {
        let countries = ["es-AR", "pt_BR.UTF-8", "zh-Hans-CN", "en", "", "es-419"].map(country);
        assert_eq!(countries, ["AR", "BR", "CN", "", "", ""]);
    }
}
