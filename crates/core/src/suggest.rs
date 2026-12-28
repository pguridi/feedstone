//! Which feeds of the catalogue fit those that the user follows. It asks nobody and stores nothing.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use crate::catalogue::{CatalogueFeed, topics};
use crate::extract::metadata::owner_key;
use crate::hash::fnv1a;
use crate::settings::ReadingLanguage;

const MAX_SUGGESTIONS: usize = 6;
/// With the same main topic.
const MAX_OF_TOPIC: usize = 2;
const MAX_REASONS: usize = 2;

// The points of two feeds for each other, doubled, because a topic that only its parent shares counts
// for half.
const SAME_MAIN: u32 = 4;
const SAME_OTHER: u32 = 2;

/// A feed of the catalogue that may please the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub id: &'static str,
    /// The one or two followed feeds that gave it the most points, by their IDs in the catalogue.
    pub because: Vec<&'static str>,
}

/// The feeds that share most topics with those that are followed, at most six. `followed` and
/// `hidden` are IDs of the catalogue. Equal ones take turns: another `week` brings others.
pub fn suggest(
    all: &'static [CatalogueFeed],
    followed: &HashSet<&str>,
    hidden: &HashSet<&str>,
    reading: &[ReadingLanguage],
    week: i64,
) -> Vec<Suggestion> {
    // In the order of the catalogue, so that the answer does not depend on that of the set.
    let (mine, others): (Vec<_>, Vec<_>) = all
        .iter()
        .partition(|feed| followed.contains(feed.id.as_str()));
    let sites: HashSet<_> = mine
        .iter()
        .filter_map(|feed| owner_key(&feed.site))
        .collect();
    let mine: Vec<_> = mine.into_iter().map(Subject::of).collect();

    let mut candidates: Vec<_> = others
        .into_iter()
        .filter(|feed| reading.contains(&feed.language) && !hidden.contains(feed.id.as_str()))
        .filter_map(|feed| {
            let candidate = Subject::of(feed);
            let points: u32 = mine.iter().map(|one| candidate.points(one)).sum();
            (points > 0).then_some((points, candidate))
        })
        .filter(|(_, one)| owner_key(&one.feed.site).is_none_or(|site| !sites.contains(&site)))
        .collect();
    candidates.sort_by_cached_key(|(points, one)| (Reverse(*points), turn(&one.feed.id, week)));

    let mut of_topic: HashMap<_, usize> = HashMap::new();
    let chosen = candidates.iter().filter(|(_, one)| {
        let count = of_topic.entry(one.main().id).or_default();
        *count += 1;
        *count <= MAX_OF_TOPIC
    });
    chosen
        .take(MAX_SUGGESTIONS)
        .map(|(_, one)| Suggestion {
            id: &one.feed.id,
            because: one.reasons(&mine),
        })
        .collect()
}

/// The place among equal ones. The week comes first, because the last bytes hardly change the order.
fn turn(id: &str, week: i64) -> u64 {
    fnv1a(&[&week.to_le_bytes(), id.as_bytes()].concat())
}

/// A topic as its place in the list, which is quicker to compare than its ID.
#[derive(Clone, Copy)]
struct Place {
    id: usize,
    /// The topic above it, or itself on the first level.
    first_level: usize,
}

static PLACES: LazyLock<HashMap<&str, Place>> = LazyLock::new(|| {
    let mut places: HashMap<&str, Place> = HashMap::new();
    for (id, topic) in topics().iter().enumerate() {
        // A parent stands before its children.
        let first_level = topic
            .parent
            .as_ref()
            .map_or(id, |above| places[&**above].id);
        places.insert(&topic.id, Place { id, first_level });
    }
    places
});

/// What a feed is about.
struct Subject {
    feed: &'static CatalogueFeed,
    /// The main one first.
    topics: Vec<Place>,
}

impl Subject {
    fn of(feed: &'static CatalogueFeed) -> Subject {
        // A test holds that each feed has a topic and knows them all.
        let topics = feed.topics.iter().map(|id| PLACES[&**id]).collect();
        Subject { feed, topics }
    }

    fn main(&self) -> Place {
        self.topics[0]
    }

    /// How much this feed has in common with another one.
    fn points(&self, other: &Subject) -> u32 {
        let (a, b) = (self.main(), other.main());
        let are_near = a.first_level == b.first_level;
        let main = match a.id == b.id {
            true => SAME_MAIN,
            false if are_near => SAME_MAIN / 2,
            false => 0,
        };
        let is_main = |topic: Place| topic.id == a.id && a.id == b.id;
        let mut best = 0;
        for x in self.topics.iter().filter(|topic| !is_main(**topic)) {
            // What is above both main topics was counted with these.
            let is_counted = are_near && x.first_level == a.first_level;
            for y in &other.topics {
                if x.id == y.id {
                    best = SAME_OTHER;
                } else if x.first_level == y.first_level && !is_counted {
                    best = best.max(SAME_OTHER / 2);
                }
            }
        }
        main + best
    }

    fn reasons(&self, followed: &[Subject]) -> Vec<&'static str> {
        let mut reasons: Vec<_> = followed
            .iter()
            .map(|one| (self.points(one), one.feed.id.as_str()))
            .filter(|(points, _)| *points > 0)
            .collect();
        reasons.sort_by_key(|(points, _)| Reverse(*points));
        reasons.truncate(MAX_REASONS);
        reasons.into_iter().map(|(_, id)| id).collect()
    }
}
