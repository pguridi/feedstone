//! Profiles and tags on Mastodon, which can be on any host.

use url::{Host, Url};

use super::{Resolution, Source};

/// Sites whose profiles have the same form, and that have no such feed. On others, a wrong guess
/// costs one request: then the link is tried as an ordinary one.
const OTHERS: [&str; 6] = [
    "medium.com",
    "substack.com",
    "threads.com",
    "threads.net",
    "tiktok.com",
    "youtube.com",
];

pub struct Mastodon;

impl Source for Mastodon {
    fn id(&self) -> &'static str {
        "mastodon"
    }

    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let path = match parts(link)?[..] {
            [profile] if !is_feed(profile) => {
                let name = profile.strip_prefix('@')?;
                if let Some((name, server)) = name.split_once('@') {
                    return profile_on(server, name).map(Resolution::Feed);
                }
                is_name(name).then(|| format!("/@{name}.rss"))?
            }
            ["tags", tag] if !is_feed(tag) => format!("/tags/{tag}.rss"),
            _ => return None,
        };
        if !may_be_mastodon(link) {
            return None;
        }
        let mut feed = link.clone();
        feed.set_path(&path);
        feed.set_query(None);
        feed.set_fragment(None);
        Some(Resolution::Feed(feed))
    }

    fn reads(&self, feed: &Url) -> bool {
        parts(feed).is_some_and(|parts| match parts[..] {
            [profile] => profile.starts_with('@') && is_feed(profile),
            ["tags", tag] => is_feed(tag),
            _ => false,
        })
    }
}

fn parts(link: &Url) -> Option<Vec<&str>> {
    let parts = link.path_segments()?.filter(|part| !part.is_empty());
    Some(parts.collect())
}

fn is_feed(part: &str) -> bool {
    part.ends_with(".rss")
}

fn is_name(name: &str) -> bool {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    !name.is_empty() && name.chars().all(is_allowed)
}

/// The feed of somebody whose profile is shown on another server. The link chooses the host, so it
/// must be a plain name: no port, no login and no address of a computer.
fn profile_on(server: &str, name: &str) -> Option<Url> {
    let Ok(Host::Domain(server)) = Host::parse(server) else {
        return None;
    };
    if !is_name(name) || !server.contains('.') {
        return None;
    }
    let feed = Url::parse(&format!("https://{server}/@{name}.rss")).ok()?;
    may_be_mastodon(&feed).then_some(feed)
}

fn may_be_mastodon(link: &Url) -> bool {
    let host = link.host_str().unwrap_or_default();
    !OTHERS.iter().any(|other| {
        let rest = host.strip_suffix(other);
        rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}
