//! How the picks of a day are chosen: important feeds and topics take turns. Without the store and the clock.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::catalogue;
use crate::home::Reason;

/// The feed whose turn a pick uses up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turn {
    pub feed: Uuid,
    /// The last day on which it had a new pick. `None` when it never had one.
    pub last_pick: Option<Date>,
}

/// An article that may be picked, for an important feed, for a chosen topic, or for both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub id: Uuid,
    pub important: Option<Turn>,
    /// The chosen topic that it stands for, and the feed that gave it.
    pub topic: Option<(&'static str, Turn)>,
    pub date: Timestamp,
}

/// A place of the day that is given already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken {
    pub feed: Uuid,
    pub reason: Reason,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pick {
    pub article: Uuid,
    pub feed: Uuid,
    pub reason: Reason,
}

/// How long an article goes before older ones.
const NEW: SignedDuration = SignedDuration::from_hours(24);

/// An article on one of the two sides.
struct Entry {
    pick: Pick,
    topic: Option<&'static str>,
    last_pick: Option<Date>,
    date: Timestamp,
}

/// Up to `count` picks, in the order in which they get their places. While both sides have candidates, the
/// next place goes to the one with fewer places. There it goes to the feed with the fewest, then to the topic
/// with the fewest, then to what is new, and then to the feed that was picked longest ago. The rest only makes
/// the choice certain. So whoever posts more gets no more turns while others wait.
pub fn choose(
    candidates: &[Candidate],
    taken: &[Taken],
    now: Timestamp,
    count: usize,
) -> Vec<Pick> {
    let entry = |one: &Candidate, turn: Turn, reason| Entry {
        pick: Pick {
            article: one.id,
            feed: turn.feed,
            reason,
        },
        topic: one.topic.map(|(topic, _)| topic),
        last_pick: turn.last_pick,
        date: one.date,
    };
    let important = candidates.iter().filter_map(|one| {
        let turn = one.important?;
        Some(entry(one, turn, Reason::ImportantFeed))
    });
    let of_topics = candidates.iter().filter_map(|one| {
        let (topic, turn) = one.topic?;
        Some(entry(one, turn, Reason::Topic(topic)))
    });
    let mut sides: [Vec<_>; 2] = [important.collect(), of_topics.collect()];
    let sizes = sides.each_ref().map(|side| {
        let mut sizes: HashMap<Uuid, usize> = HashMap::new();
        for one in side {
            *sizes.entry(one.pick.feed).or_default() += 1;
        }
        sizes
    });
    let mut places = Places::default();
    for one in taken {
        places.add(one.feed, one.reason);
    }
    let mut picks = vec![];
    while picks.len() < count {
        let [important, of_topics] = &sides;
        let is_topics_turn =
            !of_topics.is_empty() && (important.is_empty() || places.sides[0] > places.sides[1]);
        let side = usize::from(is_topics_turn);
        let best = sides[side].iter().min_by_key(|one| {
            (
                places.feeds.get(&one.pick.feed).copied(),
                one.topic
                    .and_then(|topic| places.topics.get(topic).copied()),
                now.duration_since(one.date) > NEW,
                // `None` comes before any day.
                one.last_pick,
                sizes[side][&one.pick.feed],
                Reverse((one.date, one.pick.article)),
            )
        });
        let Some(Entry { pick, .. }) = best else {
            break;
        };
        let pick = *pick;
        places.add(pick.feed, pick.reason);
        for side in &mut sides {
            side.retain(|one| one.pick.article != pick.article);
        }
        picks.push(pick);
    }
    picks
}

/// How many places of the day each one has.
#[derive(Default)]
struct Places {
    /// Of the important feeds, and of the topics.
    sides: [usize; 2],
    feeds: HashMap<Uuid, usize>,
    topics: HashMap<&'static str, usize>,
}

impl Places {
    fn add(&mut self, feed: Uuid, reason: Reason) {
        *self.feeds.entry(feed).or_default() += 1;
        match reason {
            Reason::ImportantFeed => self.sides[0] += 1,
            Reason::Topic(topic) => {
                self.sides[1] += 1;
                *self.topics.entry(topic).or_default() += 1;
            }
        }
    }
}

/// The chosen topic that a feed with these topics stands for: the first of them that was chosen itself, or
/// through the one above it.
pub fn stands_for(topics: &[&'static str], chosen: &HashSet<&'static str>) -> Option<&'static str> {
    let mut found = topics.iter().map(|id| {
        let own = chosen.get(id);
        own.or_else(|| chosen.get(catalogue::above(id)?))
    });
    found.find_map(|one| one.copied())
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;

    use super::*;

    const DAY: Date = jiff::civil::date(2026, 12, 27);

    fn now() -> Timestamp {
        "2026-12-27T08:00:00Z".parse().unwrap()
    }

    fn feed(number: u128) -> Uuid {
        Uuid::from_u128(number)
    }

    fn turn(number: u128) -> Turn {
        Turn {
            feed: feed(number),
            last_pick: None,
        }
    }

    fn picked(number: u128, days_ago: i32) -> Turn {
        Turn {
            last_pick: Some(DAY - days_ago.days()),
            ..turn(number)
        }
    }

    /// An article of so many hours ago, with an ID of its own.
    fn article(
        hours: i64,
        important: Option<Turn>,
        topic: Option<(&'static str, Turn)>,
    ) -> Candidate {
        Candidate {
            id: Uuid::now_v7(),
            important,
            topic,
            date: now() - SignedDuration::from_hours(hours),
        }
    }

    fn of_topic(count: i64, topic: &'static str, turn: Turn) -> Vec<Candidate> {
        let hours = 1..=count;
        hours
            .map(|_| article(1, None, Some((topic, turn))))
            .collect()
    }

    fn of_important(count: i64, turn: Turn) -> Vec<Candidate> {
        (1..=count).map(|_| article(1, Some(turn), None)).collect()
    }

    fn chosen(candidates: &[Candidate], count: usize) -> Vec<Pick> {
        choose(candidates, &[], now(), count)
    }

    fn reasons(picks: &[Pick]) -> Vec<Reason> {
        picks.iter().map(|pick| pick.reason).collect()
    }

    fn feeds(picks: &[Pick]) -> Vec<Uuid> {
        picks.iter().map(|pick| pick.feed).collect()
    }

    fn places(picks: &[Pick]) -> HashMap<Uuid, usize> {
        let mut places = HashMap::new();
        for pick in picks {
            *places.entry(pick.feed).or_default() += 1;
        }
        places
    }

    use Reason::{ImportantFeed, Topic};

    #[test]
    fn both_sides_take_turns() {
        let all = [
            of_important(9, turn(1)),
            of_topic(1, "rust", turn(2)),
            of_topic(9, "rust", turn(3)),
        ];
        let picks = chosen(&all.concat(), 5);
        let rust = Topic("rust");
        let expected = [ImportantFeed, rust, ImportantFeed, rust, ImportantFeed];
        assert_eq!(reasons(&picks), expected);
    }

    #[test]
    fn topics_take_turns() {
        let mut all = of_topic(1, "space", turn(9));
        // Many feeds with one topic, and each would go before the only one of the other.
        for number in 1..=8 {
            all.extend(of_topic(1, "rust", turn(number)));
        }
        all.extend(of_topic(1, "space", picked(10, 1)));
        let picks = chosen(&all, 4);
        let count = |topic| {
            reasons(&picks)
                .iter()
                .filter(|one| **one == Topic(topic))
                .count()
        };
        assert_eq!((count("space"), count("rust")), (2, 2));
    }

    #[test]
    fn a_feed_gets_its_second_place_last() {
        let all = [
            of_topic(1, "rust", turn(1)),
            of_topic(1, "rust", picked(2, 1)),
            of_topic(5, "rust", picked(3, 40)),
            // The only one of its topic, so that this one always has the fewest places.
            of_topic(5, "space", turn(4)),
        ];
        let picks = chosen(&all.concat(), 5);
        let first: HashSet<_> = feeds(&picks[..4]).into_iter().collect();
        assert_eq!(first, HashSet::from([feed(1), feed(2), feed(3), feed(4)]));
        assert_eq!(picks[4].feed, feed(4));
    }

    #[test]
    fn the_last_day_goes_before_the_longest_wait() {
        let new = article(24, None, Some(("rust", picked(1, 1))));
        let old = article(25, None, Some(("rust", turn(2))));
        assert_eq!(feeds(&chosen(&[old, new], 2)), [feed(1), feed(2)]);
    }

    #[test]
    fn the_feed_picked_longest_ago_goes_first() {
        let all = [
            // It has the newest article, and the fewest.
            of_topic(1, "rust", picked(1, 1)),
            of_topic(3, "rust", picked(2, 9)),
            of_topic(2, "rust", picked(3, 3)),
        ];
        assert_eq!(feeds(&chosen(&all.concat(), 3)), [2, 3, 1].map(feed));
    }

    #[test]
    fn a_feed_that_was_never_picked_goes_before_it() {
        let all = [
            of_topic(1, "rust", picked(1, 900)),
            of_topic(50, "rust", turn(2)),
        ];
        assert_eq!(feeds(&chosen(&all.concat(), 2)), [2, 1].map(feed));
    }

    #[test]
    fn a_loud_feed_alone_in_its_topic_waits_for_the_others() {
        let mut all = of_topic(80, "space", turn(1));
        for number in 2..=12 {
            all.extend(of_topic(1, "rust", turn(number)));
        }
        let picks = chosen(&all, 10);
        assert_eq!(picks.len(), 10);
        assert_eq!(places(&picks)[&feed(1)], 1);
    }

    /// Of equal ones, that with the fewest candidates goes first, then the newest article and the ID.
    #[test]
    fn equal_feeds_have_an_order_too() {
        let mut one = of_topic(2, "rust", turn(1));
        let other = article(5, None, Some(("rust", turn(2))));
        one.push(other);
        assert_eq!(chosen(&one, 1)[0].article, other.id);
        let old = article(5, None, Some(("rust", turn(3))));
        let new = article(4, None, Some(("rust", turn(4))));
        assert_eq!(chosen(&[old, new], 1)[0].article, new.id);
        let later = Candidate {
            id: Uuid::now_v7(),
            ..new
        };
        assert_eq!(chosen(&[later, new], 1)[0].article, later.id);
    }

    /// Each has 20 new articles every morning.
    #[test]
    fn every_feed_gets_a_turn() {
        let mut last = HashMap::new();
        let mut when = HashMap::new();
        for morning in 0..8 {
            let mut all = vec![];
            for number in 0..30 {
                let turn = Turn {
                    feed: feed(number),
                    last_pick: last.get(&feed(number)).copied(),
                };
                let topic = ["rust", "space", "news"][number as usize % 3];
                all.extend(of_topic(20, topic, turn));
            }
            for pick in chosen(&all, 10) {
                last.insert(pick.feed, DAY + morning.days());
                when.entry(pick.feed).or_insert_with(Vec::new).push(morning);
            }
        }
        assert_eq!(when.len(), 30);
        for (feed, mornings) in when {
            assert!(
                mornings[0] <= 3 && mornings.len() >= 2,
                "{feed}: {mornings:?}"
            );
        }
    }

    #[test]
    fn one_side_alone_fills_all_places() {
        let topics = [of_topic(6, "rust", turn(1)), of_topic(6, "rust", turn(2))];
        assert_eq!(reasons(&chosen(&topics.concat(), 10)), [Topic("rust"); 10]);
        let important = [of_important(6, turn(1)), of_important(6, turn(2))];
        assert_eq!(
            reasons(&chosen(&important.concat(), 10)),
            [ImportantFeed; 10]
        );
        // Also from the moment when the other one has nothing left.
        let both = [of_important(2, turn(1)), of_topic(20, "rust", turn(2))].concat();
        let picks = reasons(&chosen(&both, 10));
        assert_eq!(picks.iter().filter(|one| **one == ImportantFeed).count(), 2);
        assert_eq!(picks.len(), 10);
    }

    #[test]
    fn one_feed_alone_fills_all_places() {
        assert_eq!(chosen(&of_topic(30, "rust", turn(1)), 10).len(), 10);
        assert_eq!(chosen(&of_topic(4, "rust", turn(1)), 10).len(), 4);
        assert_eq!(chosen(&[], 10), []);
    }

    #[test]
    fn an_article_of_both_sides_is_picked_once() {
        let both = article(1, Some(turn(1)), Some(("rust", turn(1))));
        let picks = chosen(&[both], 10);
        assert_eq!((picks.len(), picks[0].reason), (1, ImportantFeed));
    }

    #[test]
    fn a_first_level_topic_includes_those_below() {
        let chosen = |ids: &[&'static str]| ids.iter().copied().collect::<HashSet<_>>();
        assert_eq!(
            stands_for(&["rust"], &chosen(&["programming"])),
            Some("programming")
        );
        assert_eq!(stands_for(&["programming"], &chosen(&["rust"])), None);
        assert_eq!(stands_for(&["python"], &chosen(&["rust"])), None);
        // The narrow one says more.
        assert_eq!(
            stands_for(&["rust"], &chosen(&["programming", "rust"])),
            Some("rust")
        );
        // The first one that fits, in the order of the feed.
        let two = chosen(&["programming", "space"]);
        assert_eq!(stands_for(&["news", "space", "rust"], &two), Some("space"));
        assert_eq!(
            stands_for(&["news", "rust", "space"], &two),
            Some("programming")
        );
        assert_eq!(stands_for(&[], &two), None);
        assert_eq!(stands_for(&["rust"], &chosen(&[])), None);
    }

    #[test]
    fn what_the_day_has_counts() {
        let taken = |number, reason| Taken {
            feed: feed(number),
            reason,
        };
        let all = [
            of_important(5, turn(1)),
            of_topic(5, "rust", turn(2)),
            of_topic(5, "space", picked(3, 1)),
            of_topic(5, "rust", picked(4, 1)),
        ]
        .concat();
        let important = taken(1, ImportantFeed);
        let picks = |taken: &[Taken]| choose(&all, taken, now(), 1)[0];
        assert_eq!(picks(&[]).feed, feed(1));
        // The side, then the feed, then the topic.
        assert_eq!(picks(&[important]).feed, feed(2));
        let rust = taken(2, Topic("rust"));
        assert_eq!(picks(&[important, important, rust]).feed, feed(3));
        // One that is gone by now had its turn too.
        let gone = taken(99, Topic("rust"));
        assert_eq!(picks(&[important, important, gone]).feed, feed(3));
    }

    #[test]
    fn the_order_of_the_input_does_not_matter() {
        let mut all = vec![];
        for number in 0..12 {
            let last = (number % 3 > 0).then(|| DAY - (number as i32 % 5).days());
            let turn = Turn {
                feed: feed(number),
                last_pick: last,
            };
            let topic = ["rust", "space"][number as usize % 2];
            for n in 0..(number as i64 % 4 + 1) {
                let is_important = number % 4 == 0;
                all.push(article(
                    n * 13,
                    is_important.then_some(turn),
                    Some((topic, turn)),
                ));
            }
        }
        let expected = chosen(&all, 10);
        assert_eq!(expected.len(), 10);
        for start in 0..all.len() {
            all.rotate_left(start);
            assert_eq!(chosen(&all, 10), expected);
            all.reverse();
            assert_eq!(chosen(&all, 10), expected);
        }
    }

    /// Many important feeds leave half of the places to a single topic.
    #[test]
    fn one_topic_has_half_beside_30_important_feeds() {
        let mut all = vec![];
        for number in 0..230 {
            match number {
                0..30 => all.extend(of_important(20, turn(number))),
                30..45 => all.extend(of_topic(3, "rust", turn(number))),
                // Neither important nor in the topic, so none is a candidate.
                _ => {}
            }
        }
        let picks = chosen(&all, 10);
        let important = reasons(&picks)
            .iter()
            .filter(|one| **one == ImportantFeed)
            .count();
        assert_eq!((important, picks.len()), (5, 10));
        assert_eq!(places(&picks).len(), 10);
    }
}
