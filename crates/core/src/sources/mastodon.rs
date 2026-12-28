//! Profiles and tags on Mastodon, which can be on any host.

use url::{Host, Url};

use super::{Resolution, Source, is_name, may_be_feed, parts};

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

    /// The feed of a person, from their profile or one of their posts, or that of a tag.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let parts = parts(link);
        if may_be_feed(link, &parts) {
            return None;
        }
        let is_post = |id: &&str| id.bytes().all(|c| c.is_ascii_digit());
        let path = match parts[..] {
            [profile] | [profile, _] if parts[1..].iter().all(is_post) => {
                let name = profile.strip_prefix('@')?;
                if let Some((name, server)) = name.split_once('@') {
                    return profile_on(server, name).map(Resolution::Feed);
                }
                is_name(name).then(|| format!("/@{name}.rss"))?
            }
            ["tags", tag] => format!("/tags/{tag}.rss"),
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
        match parts(feed)[..] {
            [profile] => profile.starts_with('@') && profile.ends_with(".rss"),
            ["tags", tag] => tag.ends_with(".rss"),
            _ => false,
        }
    }
}

/// The feed of somebody whose profile is shown on another server. The link chooses the host, so it
/// must be a plain name with a dot in it: no port, no login and no address of a computer.
fn profile_on(server: &str, name: &str) -> Option<Url> {
    let Ok(Host::Domain(server)) = Host::parse(server) else {
        return None;
    };
    let mut labels = server.split('.');
    if !is_name(name) || !server.contains('.') || labels.any(str::is_empty) {
        return None;
    }
    let feed = Url::parse(&format!("https://{server}/@{name}.rss")).ok()?;
    may_be_mastodon(&feed).then_some(feed)
}

fn may_be_mastodon(link: &Url) -> bool {
    let host = link.host_str().unwrap_or_default();
    // The same host can be written with a dot at the end.
    let host = host.strip_suffix('.').unwrap_or(host);
    !OTHERS.iter().any(|other| {
        let rest = host.strip_suffix(other);
        rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}
