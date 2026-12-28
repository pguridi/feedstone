//! Releases of projects on GitHub.

use url::Url;

use super::{FeedSource, ParsedFeed, Resolution, Source, SourceError};
use crate::fetch::Response;

/// First parts of GitHub's own pages, which are no owners. For one that is missing here, the feed
/// is not found, and the link is tried as an ordinary one.
const PAGES: [&str; 19] = [
    "about",
    "apps",
    "collections",
    "customer-stories",
    "enterprise",
    "features",
    "login",
    "marketplace",
    "notifications",
    "organizations",
    "orgs",
    "resources",
    "search",
    "settings",
    "solutions",
    "sponsors",
    "topics",
    "trending",
    "users",
];
/// Longest title, in characters, as for those that a feed gives.
const MAX_TITLE: usize = 500;

pub struct GitHub;

impl Source for GitHub {
    fn id(&self) -> &'static str {
        "github"
    }

    /// The releases of a repository, from any of its pages.
    fn resolve(&self, link: &Url) -> Option<Resolution> {
        let parts = parts(link)?;
        let [owner, repo, ..] = parts[..] else {
            return None;
        };
        let repo = repo.strip_suffix(".git").unwrap_or(repo);
        let is_feed = parts.last()?.ends_with(".atom");
        if is_feed || PAGES.contains(&owner) || !is_name(owner) || !is_name(repo) {
            return None;
        }
        let feed = format!("https://github.com/{owner}/{repo}/releases.atom");
        Url::parse(&feed).ok().map(Resolution::Feed)
    }

    fn reads(&self, feed: &Url) -> bool {
        project(feed).is_some()
    }

    /// Many releases are called only `1.101.0`, which says little among other articles.
    fn parse(&self, response: &Response) -> Result<ParsedFeed, SourceError> {
        let mut feed = FeedSource.parse(response)?;
        if let Some(project) = project(&response.final_url) {
            let titles = feed.items.iter_mut();
            for title in titles.filter_map(|item| item.metadata.title.as_mut()) {
                if !names(&title.value, project) {
                    let named = format!("{project} {}", title.value);
                    title.value = named.chars().take(MAX_TITLE).collect();
                }
            }
        }
        Ok(feed)
    }
}

/// The parts of a path on GitHub's site.
fn parts(link: &Url) -> Option<Vec<&str>> {
    let parts = link.path_segments()?.filter(|part| !part.is_empty());
    matches!(link.host_str()?, "github.com" | "www.github.com").then(|| parts.collect())
}

/// The repository whose releases are at an address.
fn project(feed: &Url) -> Option<&str> {
    match parts(feed)?[..] {
        [_, repo, "releases.atom"] if is_name(repo) => Some(repo),
        _ => None,
    }
}

/// Whether this can be the name of an owner or a repository.
fn is_name(name: &str) -> bool {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "_.-".contains(c);
    !name.is_empty() && name.chars().all(is_allowed)
}

/// Whether a title has the name of the project as a word of its own, in any case.
fn names(title: &str, project: &str) -> bool {
    let (title, project) = (title.to_lowercase(), project.to_lowercase());
    title.match_indices(&project).any(|(at, _)| {
        let before = title[..at].chars().next_back();
        let after = title[at + project.len()..].chars().next();
        ![before, after]
            .into_iter()
            .flatten()
            .any(char::is_alphanumeric)
    })
}
