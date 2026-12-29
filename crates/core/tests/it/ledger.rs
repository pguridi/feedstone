//! The ledger of the AI: limits, days, and what a crash or a wrong clock does to them.

use std::collections::HashMap;
use std::sync::Barrier;
use std::thread;

use feedstone_core::ai::Use;
use feedstone_core::ai::format::{Model, Thinking};
use feedstone_core::ai::prices::Prices;
use feedstone_core::blocks::plain_text;
use feedstone_core::fetch::Reach;
use feedstone_core::store::ai::{
    AiConnection, AiPermission, AiSession, ChoiceState, ConnectionState, Found, JobKind, Key, MOST,
    ModelChoice, Moment, NoRoom, Outcome, PaidBy, Pause, PauseWhy, Payer, Provider, Request,
    Reservation, Reserved, Results, Sum, TextForAi,
};
use feedstone_core::store::{NewPage, Store, StoreError};
use jiff::civil::Date;
use jiff::{SignedDuration, Timestamp, ToSpan};
use rusqlite::{Transaction, params};
use uuid::Uuid;

use crate::common::{
    Agreed, Dice, TestStore, is_not_allowed, is_not_found, item, page, paragraph, url,
};

const DOLLAR: u64 = 1_000_000_000;
const KEY: Key = Key([7; 32]);
const NOTHING: Use = Use {
    input: 0,
    cached: 0,
    written: 0,
    output: 0,
    cost: None,
};

/// Results in a table of the same database, as those of a feature are.
struct Table;

const RESULTS: &str =
    "CREATE TABLE result (key BLOB, paid INTEGER, unknown INTEGER, answer TEXT, final INTEGER)";

impl Results for Table {
    fn find(&self, tx: &Transaction, key: &Key) -> rusqlite::Result<Found> {
        let sql = "SELECT count(paid), ifnull(sum(unknown), 0), max(answer), max(final) FROM result WHERE key = ?1";
        tx.query_row(sql, [key.0], |row| {
            Ok(match row.get(2)? {
                Some(answer) => Found::Known(answer),
                None if row.get::<_, Option<bool>>(3)?.is_some() => Found::Final,
                None => Found::Open {
                    paid: row.get(0)?,
                    unknown: row.get(1)?,
                    last: None,
                },
            })
        })
    }

    fn begin(&self, tx: &Transaction, key: &Key, _: Timestamp) -> rusqlite::Result<()> {
        tx.execute("INSERT INTO result VALUES (?1, 1, 1, NULL, NULL)", [key.0])?;
        Ok(())
    }

    fn finish(
        &self,
        tx: &Transaction,
        key: &Key,
        outcome: Option<&Outcome>,
    ) -> rusqlite::Result<()> {
        let one = "WHERE rowid = (SELECT max(rowid) FROM result WHERE key = ?1 AND unknown = 1)";
        match outcome {
            None => tx.execute(&format!("DELETE FROM result {one}"), [key.0])?,
            Some(outcome) => {
                let answer = match outcome {
                    Outcome::Fits(answer) => Some(answer),
                    _ => None,
                };
                let sql = format!("UPDATE result SET unknown = 0, answer = ?2 {one}");
                tx.execute(&sql, params![key.0, answer])?
            }
        };
        Ok(())
    }

    fn end(&self, tx: &Transaction, key: &Key) -> rusqlite::Result<()> {
        let sql = "INSERT INTO result VALUES (?1, NULL, NULL, NULL, 1)";
        tx.execute(sql, [key.0]).map(drop)
    }
}

/// Keeps nothing.
struct Nowhere;

impl Results for Nowhere {
    fn find(&self, _: &Transaction, _: &Key) -> rusqlite::Result<Found> {
        Ok(Found::Final)
    }
    fn begin(&self, _: &Transaction, _: &Key, _: Timestamp) -> rusqlite::Result<()> {
        Ok(())
    }
    fn finish(&self, _: &Transaction, _: &Key, _: Option<&Outcome>) -> rusqlite::Result<()> {
        Ok(())
    }
    fn end(&self, _: &Transaction, _: &Key) -> rusqlite::Result<()> {
        Ok(())
    }
}

/// A model whose price for input is this.
fn listed(id: &str, price: u64) -> Model {
    Model {
        id: id.into(),
        name: format!("The model {id}"),
        prices: Some(Prices {
            input: price,
            cached: 2,
            written: 3,
            output: 4,
            request: 5,
        }),
        thinking: Thinking::Low,
        marks_cache: true,
        longest_input: Some(6),
        longest_answer: None,
        answer_limit: "max_completion_tokens",
    }
}

/// A clock in UTC.
fn at(time: &str) -> Moment {
    let now: Timestamp = time.parse().unwrap();
    Moment {
        now,
        today: day_of(now, 0),
    }
}

/// The day at a place so many hours east of Greenwich.
fn day_of(now: Timestamp, hours: i64) -> Date {
    let there = now + SignedDuration::from_hours(hours);
    there.to_string()[..10].parse().unwrap()
}

fn dollars(cost: u64) -> Use {
    Use {
        input: 100,
        output: 10,
        cost: Some(cost),
        ..NOTHING
    }
}

fn tokens(input: u64) -> Use {
    Use { input, ..NOTHING }
}

fn request(connection: Uuid, most: Use) -> Request<'static> {
    Request {
        connection,
        job: JobKind::Test,
        texts: &[],
        model: "a-model",
        payer: None,
        most,
        has_prices: false,
        above_limit: false,
    }
}

fn reserve(store: &Store, request: &Request, at: Moment) -> Result<Reservation, NoRoom> {
    match store.reserve_ai(request, &Nowhere, &KEY, at).unwrap() {
        Reserved::Yes(reservation) => Ok(reservation),
        Reserved::No(why) => Err(why),
    }
}

fn why_not(store: &Store, request: &Request, at: Moment) -> Option<NoRoom> {
    reserve(store, request, at).err()
}

impl TestStore {
    fn connect(&self, provider: Provider, address: &str, paid_by: PaidBy, reach: Reach) -> Uuid {
        let address = url(address);
        self.store
            .connect_ai(provider, &address, paid_by, reach)
            .unwrap()
            .connection
    }

    fn openai(&self) -> Uuid {
        let address = "https://api.openai.com/v1";
        self.connect(Provider::OpenAi, address, PaidBy::Key, Reach::Public)
    }

    fn plan(&self) -> Uuid {
        let address = "https://api.openai.com/v1";
        self.connect(Provider::OpenAi, address, PaidBy::Plan, Reach::Public)
    }

    fn own(&self, address: &str, reach: Reach) -> Uuid {
        self.connect(Provider::Own, address, PaidBy::Nothing, reach)
    }

    fn settle(&self, reservation: Reservation, used: Option<Use>, at: Moment) {
        let fits = Outcome::Fits("yes".into());
        self.store
            .settle_ai(reservation, used.as_ref(), &Nowhere, &KEY, &fits, at)
            .unwrap();
    }

    fn session(&self, id: Uuid) -> AiSession {
        self.connection(id, Timestamp::now()).session()
    }

    fn connection(&self, id: Uuid, now: Timestamp) -> AiConnection {
        let all = self.store.ai_connections(now).unwrap();
        all.into_iter().find(|one| one.id == id).unwrap()
    }

    /// All connections and jobs together: of the month, and of today.
    fn used(&self, at: Moment) -> (Sum, Sum) {
        let add = |a: Sum, b: Sum| Sum {
            tokens: a.tokens + b.tokens,
            cost: a.cost + b.cost,
        };
        let all = self.store.ai_use(at).unwrap();
        all.iter().fold(Default::default(), |(month, today), one| {
            (add(month, one.month), add(today, one.today))
        })
    }

    fn cost(&self, at: Moment) -> u64 {
        self.used(at).0.cost
    }

    fn number(&self, sql: &str) -> u64 {
        let count: i64 = self.sql().query_row(sql, [], |row| row.get(0)).unwrap();
        count as u64
    }

    /// Writes what the checks of the tables would refuse.
    fn damage(&self, sql: &str) {
        let conn = self.sql();
        conn.pragma_update(None, "ignore_check_constraints", true)
            .unwrap();
        conn.pragma_update(None, "foreign_keys", false).unwrap();
        assert!(conn.execute(sql, []).unwrap() > 0, "{sql}");
    }

    /// While something is done, each such write fails.
    fn breaking(&self, write: &str, table: &str, act: impl FnOnce()) {
        let sql = format!(
            "CREATE TRIGGER broken BEFORE {write} ON {table}
             BEGIN SELECT RAISE(ABORT, 'broken'); END;"
        );
        self.sql().execute_batch(&sql).unwrap();
        act();
        self.sql().execute_batch("DROP TRIGGER broken").unwrap();
    }

    fn private_feed(&self, name: &str) -> Uuid {
        let feed = self.new_feed(name);
        self.store.set_feed_private(feed, true).unwrap();
        self.store.set_ai_allowed(feed, true).unwrap();
        assert!(self.allowed(feed));
        feed
    }

    /// Of a new article of a feed.
    fn text_for_ai(&self, feed: Uuid) -> TextForAi {
        let article = self.save(item(feed, "a"));
        self.store.text_for_ai(article, Reach::Public).unwrap()
    }

    fn allowed(&self, feed: Uuid) -> bool {
        self.store.ai_permission(feed).unwrap() == AiPermission::Given
    }
}

#[test]
fn a_limit_is_filled_to_the_last_billionth() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = at("2026-12-29T12:00:00Z");
    reserve(&t.store, &request(ai, dollars(4 * DOLLAR)), now).unwrap();
    let ask = |cost| why_not(&t.store, &request(ai, dollars(cost)), now);
    assert_eq!(ask(DOLLAR + 1), Some(NoRoom::Dollars));
    assert_eq!(t.cost(now), 4 * DOLLAR);
    assert_eq!(ask(DOLLAR), None);
    assert_eq!(ask(1), Some(NoRoom::Dollars));
    // For all connections with a key together.
    let other = "https://api.anthropic.com/v1";
    let other = t.connect(Provider::Anthropic, other, PaidBy::Key, Reach::Public);
    let why = why_not(&t.store, &request(other, dollars(1)), now);
    assert_eq!(why, Some(NoRoom::Dollars));
}

#[test]
fn a_request_that_the_user_agreed_to_goes_above_the_limit_and_counts() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = at("2026-12-29T12:00:00Z");
    let agreed = Request {
        above_limit: true,
        ..request(ai, dollars(6 * DOLLAR))
    };
    reserve(&t.store, &agreed, now).unwrap();
    assert_eq!(t.cost(now), 6 * DOLLAR);
    let why = why_not(&t.store, &request(ai, dollars(0)), now);
    assert_eq!(why, Some(NoRoom::Dollars));
    // It does not take the place of a limit that was never set.
    let unknown = Request {
        above_limit: true,
        ..request(ai, tokens(1))
    };
    assert_eq!(why_not(&t.store, &unknown, now), Some(NoRoom::NeedsLimit));
}

#[test]
fn what_was_used_takes_the_place_of_what_was_reserved() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = at("2026-12-29T12:00:00Z");
    let most = request(ai, dollars(4 * DOLLAR));
    let one = reserve(&t.store, &most, now).unwrap();
    t.settle(one, Some(dollars(DOLLAR)), now);
    assert_eq!(t.cost(now), DOLLAR);
    // Without a price what was reserved stays, and so it does without any use.
    let one = reserve(&t.store, &most, now).unwrap();
    t.settle(one, Some(tokens(5)), now);
    assert_eq!(t.cost(now), 5 * DOLLAR);
    t.store.set_ai_month_limit(20 * DOLLAR).unwrap();
    let one = reserve(&t.store, &most, now).unwrap();
    t.settle(one, None, now);
    assert_eq!(t.cost(now), 9 * DOLLAR);
    // More than was expected counts too.
    let one = reserve(&t.store, &most, now).unwrap();
    t.settle(one, Some(dollars(6 * DOLLAR)), now);
    assert_eq!(t.cost(now), 15 * DOLLAR);
    let one = reserve(&t.store, &most, now).unwrap();
    t.store.give_back_ai(one, &Nowhere, &KEY, false).unwrap();
    assert_eq!(t.cost(now), 15 * DOLLAR);
}

#[test]
fn each_way_of_paying_has_its_limit() {
    let t = TestStore::new();
    let now = at("2026-12-29T12:00:00Z");
    let tomorrow = at("2026-12-30T00:00:00Z");
    let ask = |id, most, at| why_not(&t.store, &request(id, most), at);
    let plan = t.plan();
    assert_eq!(ask(plan, tokens(500_001), now), Some(NoRoom::Tokens));
    assert_eq!(ask(plan, tokens(500_000), now), None);
    assert_eq!(ask(plan, tokens(1), now), Some(NoRoom::Tokens));
    assert_eq!(ask(plan, tokens(500_000), tomorrow), None);
    // The user has to set one for an own address on the internet, for the whole month.
    let web = t.own("https://ai.example/v1", Reach::Public);
    assert_eq!(ask(web, tokens(1), now), Some(NoRoom::NeedsLimit));
    t.store.set_ai_token_limit(web, Some(10)).unwrap();
    assert_eq!(ask(web, tokens(10), now), None);
    assert_eq!(ask(web, tokens(1), tomorrow), Some(NoRoom::Tokens));
    let home = t.own("http://192.168.1.5:11434/v1", Reach::Home);
    assert_eq!(ask(home, tokens(MOST), now), None);
    assert_eq!(ask(home, tokens(MOST), now), None);
    // A model at a known provider without a price.
    let key = t.openai();
    assert_eq!(ask(key, tokens(1), now), Some(NoRoom::NeedsLimit));
    t.store.set_ai_token_limit(key, Some(10)).unwrap();
    assert_eq!(ask(key, tokens(10), now), None);
    assert_eq!(ask(key, tokens(1), now), Some(NoRoom::Tokens));
    // What an own server or a plan calls a cost is none of ours.
    let free = Use {
        cost: Some(MOST),
        ..tokens(1)
    };
    assert_eq!(ask(home, free, now), None);
    let one = reserve(&t.store, &request(home, free), now).unwrap();
    t.settle(one, Some(free), now);
    assert_eq!(t.cost(now), 0);
}

/// More than a few times what was reserved cannot have been paid, and must not fill the month.
#[test]
fn an_absurd_answer_counts_a_few_times_what_was_reserved() {
    let now = at("2026-12-29T12:00:00Z");
    let huge = Use {
        input: u64::MAX,
        cached: u64::MAX,
        written: u64::MAX,
        output: u64::MAX,
        cost: Some(u64::MAX),
    };
    let cent = DOLLAR / 100;
    for (reserved, told, counted) in [
        (DOLLAR, Some(DOLLAR / 2), DOLLAR / 2),
        // It can really be more than we expected.
        (DOLLAR, Some(4 * DOLLAR), 4 * DOLLAR),
        (DOLLAR, Some(u64::MAX), 5 * DOLLAR),
        (DOLLAR, None, DOLLAR),
        (0, Some(cent / 2), cent / 2),
        (0, Some(u64::MAX), cent),
    ] {
        let t = TestStore::new();
        let ai = t.openai();
        let one = reserve(&t.store, &request(ai, dollars(reserved)), now).unwrap();
        t.settle(one, Some(Use { cost: told, ..huge }), now);
        let tokens = 5 * dollars(0).input + 200_000;
        assert_eq!(
            t.used(now).0,
            Sum {
                tokens,
                cost: counted
            },
            "{told:?}"
        );
    }
    // What is asked for is not cut.
    let t = TestStore::new();
    let ai = t.openai();
    t.store.set_ai_month_limit(MOST).unwrap();
    let why = why_not(&t.store, &request(ai, huge), now);
    assert_eq!(why, Some(NoRoom::Dollars));
    let too_high = [
        t.store.set_ai_month_limit(MOST + 1),
        t.store.set_ai_token_limit(ai, Some(MOST + 1)),
    ];
    for result in too_high {
        is_not_allowed(result);
    }
}

/// A limit in tokens does not help: it would pass a limit of no dollars at all.
#[test]
fn a_price_without_a_cost_is_refused() {
    let t = TestStore::new();
    let ai = t.openai();
    let plan = t.plan();
    let now = at("2026-12-29T12:00:00Z");
    t.store.set_ai_token_limit(ai, Some(MOST)).unwrap();
    t.store.set_ai_month_limit(0).unwrap();
    let ask = |ai, has_prices, above_limit| {
        let most = Request {
            has_prices,
            above_limit,
            ..request(ai, tokens(1))
        };
        why_not(&t.store, &most, now)
    };
    assert_eq!(ask(ai, true, false), Some(NoRoom::NoCost));
    assert_eq!(ask(ai, true, true), Some(NoRoom::NoCost));
    assert_eq!(ask(ai, false, false), None);
    // Nobody pays for a plan by the token.
    assert_eq!(ask(plan, true, false), None);
}

/// In Auckland it is January already, and in Los Angeles still December.
#[test]
fn a_month_begins_where_the_user_is() {
    let t = TestStore::new();
    let ai = t.openai();
    let now: Timestamp = "2026-12-31T12:00:00Z".parse().unwrap();
    let there = |hours, later: i64| {
        let now = now + SignedDuration::from_hours(later);
        Moment {
            now,
            today: day_of(now, hours),
        }
    };
    let full = request(ai, dollars(5 * DOLLAR));
    let (here, auckland, los_angeles) = (there(0, 0), there(13, 1), there(-8, 2));
    assert_eq!(auckland.today, "2027-01-01".parse().unwrap());
    assert_eq!(los_angeles.today, "2026-12-31".parse().unwrap());
    let sent = reserve(&t.store, &full, here).unwrap();
    assert_eq!(why_not(&t.store, &full, here), Some(NoRoom::Dollars));
    reserve(&t.store, &full, auckland).unwrap();
    assert_eq!(why_not(&t.store, &full, auckland), Some(NoRoom::Dollars));
    // Flying back does not lose what was used in January: it counts there and here.
    assert_eq!(t.cost(los_angeles), 10 * DOLLAR);
    let january = there(-8, 24);
    assert_eq!(why_not(&t.store, &full, january), Some(NoRoom::Dollars));
    assert_eq!(t.cost(january), 5 * DOLLAR);
    // An answer that comes in January is for the month in which it was asked.
    t.settle(sent, Some(dollars(DOLLAR)), january);
    assert_eq!(t.cost(january), 5 * DOLLAR);
}

#[test]
fn a_reservation_survives_a_restart() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = at("2026-12-29T12:00:00Z");
    let full = request(ai, dollars(5 * DOLLAR));
    reserve(&t.store, &full, now).unwrap();
    let later = at("2026-12-31T23:59:59Z");
    let again = t.reopened();
    assert_eq!(why_not(&again, &full, later), Some(NoRoom::Dollars));
    assert_eq!(why_not(&again, &full, at("2027-01-01T00:00:00Z")), None);
}

/// Money and result change together or not at all, whichever of the two writes fails.
#[test]
fn a_crash_at_each_step_counts_as_paid() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = at("2026-12-29T12:00:00Z");
    t.sql().execute_batch(RESULTS).unwrap();
    let most = request(ai, dollars(DOLLAR));
    let reserve = || t.store.reserve_ai(&most, &Table, &KEY, now);
    let open = || t.number("SELECT count(*) FROM result WHERE unknown = 1");
    // Before it is sent, so nothing was paid.
    for table in ["ai_usage", "result"] {
        t.breaking("INSERT", table, || assert!(reserve().is_err()));
        assert_eq!((t.cost(now), open()), (0, 0));
    }
    let fits = Outcome::Fits("yes".into());
    let used = dollars(1);
    let mut paid = 0;
    let mut go = |write: &str, table: &str, is_given_back: bool| {
        let Reserved::Yes(one) = reserve().unwrap() else {
            panic!("there is room")
        };
        paid += 1;
        t.breaking(write, table, || {
            let result = if is_given_back {
                t.store.give_back_ai(one, &Table, &KEY, false)
            } else {
                t.store
                    .settle_ai(one, Some(&used), &Table, &KEY, &fits, now)
            };
            assert!(result.is_err());
        });
        assert_eq!(
            (t.cost(now), open()),
            (paid * DOLLAR, paid),
            "{write} {table}"
        );
    };
    go("UPDATE", "ai_usage", false);
    go("UPDATE", "result", false);
    go("DELETE", "ai_usage", true);
    go("DELETE", "result", true);
    // And without a crash.
    t.store.set_ai_month_limit(10 * DOLLAR).unwrap();
    let Reserved::Yes(one) = reserve().unwrap() else {
        panic!("there is room")
    };
    t.store
        .settle_ai(one, Some(&used), &Table, &KEY, &fits, now)
        .unwrap();
    assert_eq!((t.cost(now), open()), (4 * DOLLAR + 1, 4));
    let mut conn = t.sql();
    let tx = conn.transaction().unwrap();
    assert_eq!(Table.find(&tx, &KEY).unwrap(), Found::Known("yes".into()));
}

/// Also from two copies of the app.
#[test]
fn many_at_once_do_not_pass_the_limit() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = at("2026-12-29T12:00:00Z");
    let stores = [t.reopened(), t.reopened()];
    let start = Barrier::new(8);
    let most = request(ai, dollars(DOLLAR));
    let sent: usize = thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|n| {
                let (store, start, most) = (&stores[n % 2], &start, &most);
                scope.spawn(move || {
                    start.wait();
                    let tries = (0..3).filter(|_| why_not(store, most, now).is_none());
                    tries.count()
                })
            })
            .collect();
        threads.into_iter().map(|one| one.join().unwrap()).sum()
    });
    assert_eq!((sent, t.cost(now)), (5, 5 * DOLLAR));
}

#[test]
fn a_clock_that_was_ahead_costs_one_period() {
    let t = TestStore::new();
    let ai = t.openai();
    let full = request(ai, dollars(5 * DOLLAR));
    let why = |time: &str| why_not(&t.store, &full, at(time));
    assert_eq!(why("2028-06-10T12:00:00Z"), None);
    // The clock is right again. It counts in this month, also when each request is refused, and then no more.
    for day in 10..32 {
        let time = format!("2026-12-{day}T12:00:00Z");
        assert_eq!(why(&time), Some(NoRoom::Dollars), "{day}");
    }
    assert_eq!(why("2027-01-01T00:00:00Z"), None);
}

#[test]
fn a_clock_that_was_behind_forgets_nothing() {
    let t = TestStore::new();
    let ai = t.openai();
    let full = request(ai, dollars(5 * DOLLAR));
    let now = at("2026-12-29T12:00:00Z");
    let one = reserve(&t.store, &full, now).unwrap();
    let behind = at("2001-01-01T00:00:00Z");
    assert_eq!(why_not(&t.store, &full, behind), Some(NoRoom::Dollars));
    assert_eq!(t.cost(behind), 5 * DOLLAR);
    // An answer that comes when the clock is right again takes nothing away with the old rows.
    let later = at("2026-12-30T12:00:00Z");
    t.settle(one, None, later);
    assert_eq!(why_not(&t.store, &full, later), Some(NoRoom::Dollars));
    let day = t.number("SELECT count(*) FROM ai_usage WHERE day = '2026-12-29'");
    assert_eq!(day, 1);
}

#[test]
fn a_pause_from_a_wrong_clock_ends() {
    let t = TestStore::new();
    let ai = t.openai();
    let now: Timestamp = "2026-12-29T12:00:00Z".parse().unwrap();
    let hours = SignedDuration::from_hours;
    let pause = |until| {
        Some(Pause {
            until,
            why: PauseWhy::NoMoney,
        })
    };
    // Longer than a day is a day.
    t.store
        .set_ai_pause(t.session(ai), pause(Timestamp::MAX), now)
        .unwrap();
    assert_eq!(t.connection(ai, now).pause, pause(now + hours(24)));
    assert_eq!(t.connection(ai, now + hours(24)).pause, None);
    assert_eq!(t.connection(ai, now - hours(1)).pause, None);
    t.store
        .set_ai_pause(t.session(ai), pause(now), now)
        .unwrap();
    let after = t.connection(ai, now);
    assert_eq!((after.pause, after.failures), (None, 2));
    t.store.set_ai_pause(t.session(ai), None, now).unwrap();
    assert_eq!(t.connection(ai, now).failures, 0);
}

#[test]
fn old_use_goes_only_after_an_answer_and_its_sum_stays() {
    let t = TestStore::new();
    let (ai, home) = (
        t.openai(),
        t.own("http://localhost:1/v1", Reach::ThisComputer),
    );
    let rows = |table: &str| t.number(&format!("SELECT count(*) FROM {table}"));
    let ask = |id, time| reserve(&t.store, &request(id, dollars(1)), at(time)).unwrap();
    ask(ai, "2026-10-31T12:00:00Z");
    ask(ai, "2026-10-31T13:00:00Z");
    ask(home, "2026-10-31T12:00:00Z");
    ask(ai, "2026-11-01T12:00:00Z");
    let later = "2026-12-29T12:00:00Z";
    drop(t.reopened());
    let last = ask(ai, later);
    assert_eq!((rows("ai_usage"), rows("ai_day")), (5, 0));
    let october = at("2026-10-31T23:00:00Z");
    t.settle(last, None, at(later));
    assert_eq!((rows("ai_usage"), rows("ai_day")), (2, 2));
    // The two later ones count too, because their time has not come there.
    let used = t.used(october);
    assert_eq!((used.0.cost, used.1.cost), (4, 4));
    assert_eq!(used.0.tokens, 5 * size(&dollars(0)));
    assert_eq!(t.cost(at(later)), 1);
}

/// Whatever its kind, also one that this version does not know: nobody has to keep a list of them.
#[test]
fn try_again_reaches_every_job_of_its_connection() {
    let t = TestStore::new();
    let (ai, other) = (t.openai(), t.plan());
    let add = |job: &str, connection: Uuid, state: &str| {
        let sql =
            "INSERT INTO ai_choice (job, connection_id, model, state) VALUES (?1, ?2, 'a', ?3)";
        let row = rusqlite::params![job, connection.as_bytes(), state];
        t.sql().execute(sql, row).unwrap();
    };
    add("labels", ai, "paused");
    add("later", ai, "paused");
    add("gone", ai, "model_gone");
    add("other", other, "paused");
    let now = at("2026-12-10T12:00:00Z").now;
    let old = t.session(ai);
    let pause = Pause {
        until: now + SignedDuration::from_hours(1),
        why: PauseWhy::Busy,
    };
    t.store.set_ai_pause(old, Some(pause), now).unwrap();
    assert!(t.store.end_ai_pauses(old).unwrap());
    let sql = "SELECT group_concat(job || ' ' || state, ', ' ORDER BY job) FROM ai_choice";
    let states: String = t.sql().query_row(sql, [], |row| row.get(0)).unwrap();
    assert_eq!(
        states,
        "gone model_gone, labels ready, later ready, other paused"
    );
    let one = t.connection(ai, now);
    assert_eq!((one.pause, one.failures), (None, 0));
    t.store.disconnect_ai(ai).unwrap();
    assert!(!t.store.end_ai_pauses(old).unwrap());
}

/// Each jump makes the use of the real month old. It counts again when the clock is right.
#[test]
fn a_clock_that_is_ahead_spends_the_month_only_once_more() {
    let t = TestStore::new();
    let (ai, plan) = (t.openai(), t.plan());
    let (december, february) = (at("2026-12-10T12:00:00Z"), at("2027-02-07T12:00:00Z"));
    // How many of each fit.
    let spend = |at| {
        let all = [request(ai, dollars(DOLLAR)), request(plan, tokens(100_000))];
        all.map(|most| {
            let sent = std::iter::from_fn(|| reserve(&t.store, &most, at).ok());
            sent.count()
        })
    };
    // Its answer makes everything old, and it leaves the later month empty.
    let answer = |at| {
        let one = reserve(&t.store, &request(ai, dollars(0)), at).unwrap();
        t.settle(one, None, at);
    };
    assert_eq!(spend(december), [5, 5]);
    for _ in 0..8 {
        answer(february);
        assert_eq!(spend(december), [0, 0]);
    }
    // The limit of the wrong month can be spent early. It is missing there.
    assert_eq!(spend(february), [5, 5]);
    for _ in 0..8 {
        assert_eq!(spend(december), [0, 0]);
        assert_eq!(spend(february), [0, 0]);
    }
}

/// The first mistake of the clock moves the use into another month, and the second one would forget it there.
#[test]
fn a_clock_with_two_mistakes_frees_no_month() {
    let one = request;
    let spend = |t: &TestStore, ai, time: &str| {
        let sent = std::iter::from_fn(|| {
            let reservation = reserve(&t.store, &one(ai, dollars(DOLLAR)), at(time)).ok()?;
            t.settle(reservation, None, at(time));
            Some(())
        });
        sent.count()
    };
    // 51 days ahead, right, and 32 days ahead.
    let t = TestStore::new();
    let ai = t.openai();
    let mut february = 0;
    for _ in 0..4 {
        february += spend(&t, ai, "2027-02-20T12:00:00Z");
        t.used(at("2026-12-31T12:00:00Z"));
        february += spend(&t, ai, "2027-02-01T12:00:00Z");
    }
    assert_eq!(february, 5);
    // Right, 50 days behind, and 19 days behind.
    let t = TestStore::new();
    let ai = t.openai();
    let mut december = 0;
    for _ in 0..4 {
        december += spend(&t, ai, "2026-12-20T12:00:00Z");
        t.used(at("2026-10-31T12:00:00Z"));
        december += spend(&t, ai, "2026-12-01T12:00:00Z");
    }
    assert_eq!(december, 5);
    // Years behind, twice, with the answer of a server that needs no certificate.
    let t = TestStore::new();
    let ai = t.openai();
    let home = t.own("http://localhost:1/v1", Reach::ThisComputer);
    let mut december = 0;
    for _ in 0..4 {
        december += spend(&t, ai, "2026-12-20T12:00:00Z");
        t.used(at("2001-01-01T12:00:00Z"));
        let march = at("2001-03-01T12:00:00Z");
        let answer = reserve(&t.store, &request(home, tokens(1)), march).unwrap();
        t.settle(answer, None, march);
    }
    assert_eq!(december, 5);
}

/// Nobody waits longer because of a wrong clock than for the month, or for the day, that it showed.
#[test]
fn a_wrong_clock_locks_nobody_out_for_long() {
    let t = TestStore::new();
    let (ai, plan) = (t.openai(), t.plan());
    let full = [
        request(ai, dollars(5 * DOLLAR)),
        request(plan, tokens(500_000)),
    ];
    let fits = |time: &str| {
        let fits = |one| why_not(&t.store, one, at(time)).is_none();
        [fits(&full[0]), fits(&full[1])]
    };
    // Ten days ahead, in the next month.
    assert_eq!(fits("2027-01-05T12:00:00Z"), [true, true]);
    assert_eq!(fits("2026-12-26T12:00:00Z"), [false, false]);
    // The plan is only full for one day, and once more on the day that the clock showed.
    assert_eq!(fits("2026-12-27T12:00:00Z"), [false, true]);
    assert_eq!(fits("2027-01-01T12:00:00Z"), [false, false]);
    assert_eq!(fits("2027-01-02T12:00:00Z"), [false, true]);
    assert_eq!(fits("2027-01-05T18:00:00Z"), [false, false]);
    assert_eq!(fits("2027-01-06T12:00:00Z"), [false, true]);
    assert_eq!(fits("2027-02-01T12:00:00Z"), [true, true]);
}

/// The clock went back within a day, after it had been behind for days.
#[test]
fn the_day_of_a_plan_is_not_spent_twice() {
    let t = TestStore::new();
    let plan = t.plan();
    let full = request(plan, tokens(500_000));
    assert_eq!(why_not(&t.store, &full, at("2026-12-20T18:00:00Z")), None);
    t.used(at("2026-12-10T12:00:00Z"));
    let why = why_not(&t.store, &full, at("2026-12-20T12:00:00Z"));
    assert_eq!(why, Some(NoRoom::Tokens));
}

/// An OpenRouter model can have no price in its list, and then nothing is reserved in dollars.
#[test]
fn an_absurd_cost_without_a_price_does_not_fill_the_month() {
    let now = at("2026-12-29T12:00:00Z");
    for (sent, told, counted) in [
        // 110 tokens.
        (100, DOLLAR / 3, DOLLAR / 3),
        (100, u64::MAX, DOLLAR),
        // 4,010 tokens can be dearer than one dollar.
        (4000, 2 * DOLLAR, 2 * DOLLAR),
        (4000, u64::MAX, 4 * DOLLAR + DOLLAR / 100),
    ] {
        let t = TestStore::new();
        let ai = t.openai();
        t.store.set_ai_token_limit(ai, Some(MOST)).unwrap();
        let used = Use {
            input: sent,
            output: 10,
            ..NOTHING
        };
        let one = reserve(&t.store, &request(ai, used), now).unwrap();
        let cost = Some(told);
        t.settle(one, Some(Use { cost, ..used }), now);
        assert_eq!(t.cost(now), counted, "{told}");
    }
}

/// The ChatGPT plan takes no limit for the answer, so it can be much longer than expected.
#[test]
fn a_long_answer_counts_whole() {
    let now = at("2026-12-29T12:00:00Z");
    let mut long = listed("long", 1);
    long.longest_answer = Some(300_000);
    let mut short = listed("short", 1);
    short.longest_answer = Some(8_000);
    for (model, told, counted) in [
        ("a-model", 60_000, 60_000),
        ("a-model", u64::MAX, 200_000),
        ("short", u64::MAX, 200_000),
        ("long", 250_000, 250_000),
        ("long", u64::MAX, 300_000),
    ] {
        let t = TestStore::new();
        let plan = t.plan();
        let list = [long.clone(), short.clone()];
        t.store
            .set_ai_models(t.session(plan), &list, now.now)
            .unwrap();
        let most = Request {
            model,
            ..request(
                plan,
                Use {
                    output: 100,
                    ..NOTHING
                },
            )
        };
        let one = reserve(&t.store, &most, now).unwrap();
        t.settle(
            one,
            Some(Use {
                output: told,
                ..NOTHING
            }),
            now,
        );
        assert_eq!(t.used(now).1.tokens, counted, "{model} {told}");
    }
}

#[test]
fn a_damaged_sum_counts_as_the_most_there_is() {
    for damage in [
        "cost = -1",
        "cost = 9223372036854775807",
        "day = 'junk', cost = 5000000000",
    ] {
        let t = TestStore::new();
        let ai = t.openai();
        let small = request(ai, dollars(1));
        reserve(&t.store, &small, at("2026-10-31T12:00:00Z")).unwrap();
        let now = at("2026-12-29T12:00:00Z");
        let one = reserve(&t.store, &small, now).unwrap();
        t.settle(one, None, now);
        t.store.set_ai_month_limit(5 * DOLLAR).unwrap();
        t.damage(&format!("UPDATE ai_day SET {damage}"));
        let why = why_not(&t.store, &small, at("2026-10-31T12:00:00Z"));
        assert_eq!(why, Some(NoRoom::Dollars), "{damage}");
    }
}

/// Or a late answer would change the row of another request.
#[test]
fn the_number_of_a_request_is_never_used_again() {
    let t = TestStore::new();
    let ai = t.openai();
    let old = at("2026-10-01T12:00:00Z");
    let now = at("2026-12-29T12:00:00Z");
    let ask = |at| reserve(&t.store, &request(ai, dollars(DOLLAR)), at).unwrap();
    let (first, late) = (ask(old), ask(old));
    t.settle(first, None, now);
    assert_eq!(t.number("SELECT count(*) FROM ai_usage"), 0);
    let _others = [ask(now), ask(now)];
    t.settle(late, Some(dollars(0)), now);
    assert_eq!(t.cost(now), 2 * DOLLAR);
}

/// The money and the end are one step, or the question would be sent and refused again.
#[test]
fn what_is_given_back_can_be_final() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = at("2026-12-29T12:00:00Z");
    t.sql().execute_batch(RESULTS).unwrap();
    let ask = || {
        let most = request(ai, dollars(DOLLAR));
        match t.store.reserve_ai(&most, &Table, &KEY, now).unwrap() {
            Reserved::Yes(one) => one,
            Reserved::No(why) => panic!("{why:?}"),
        }
    };
    let found = |key: &Key| t.store.find_ai_result(&Table, key).unwrap();
    let open = |paid, unknown| Found::Open {
        paid,
        unknown,
        last: None,
    };
    let give_back = |one, is_final| t.store.give_back_ai(one, &Table, &KEY, is_final);
    assert_eq!(found(&KEY), open(0, 0));
    let one = ask();
    assert_eq!(found(&KEY), open(1, 1));
    give_back(one, false).unwrap();
    assert_eq!((found(&KEY), t.cost(now)), (open(0, 0), 0));
    let one = ask();
    t.breaking("INSERT", "result", || {
        assert!(give_back(one, true).is_err());
    });
    // Neither of the two happened.
    assert_eq!((found(&KEY), t.cost(now)), (open(1, 1), DOLLAR));
    give_back(ask(), true).unwrap();
    assert_eq!((found(&KEY), t.cost(now)), (Found::Final, DOLLAR));
    // Without a request.
    let other = Key([8; 32]);
    t.store.end_ai_question(&Table, &other).unwrap();
    assert_eq!((found(&other), t.cost(now)), (Found::Final, DOLLAR));
}

#[test]
fn late_news_changes_nothing() {
    let t = TestStore::new();
    let s = &t.store;
    let ai = t.openai();
    let now = Timestamp::now();
    let auto = ModelChoice::Auto;
    let named = ModelChoice::Named("a".into());
    s.pick_ai(JobKind::Labels, ai, &auto).unwrap();
    let news = |session| {
        let pause = Some(Pause {
            until: now + SignedDuration::from_hours(1),
            why: PauseWhy::Down,
        });
        let paused = ChoiceState::Paused;
        [
            s.set_ai_state(session, ConnectionState::KeyRefused)
                .unwrap(),
            s.set_ai_models(session, &[listed("a", 1)], now).unwrap(),
            s.set_ai_pause(session, pause, now).unwrap(),
            s.set_ai_choice_state(JobKind::Labels, session, &auto, paused)
                .unwrap(),
        ]
    };
    let state = || {
        let choice = s.ai_choice(JobKind::Labels).unwrap().unwrap();
        (t.connection(ai, now), s.ai_models(ai).unwrap(), choice)
    };
    let old = t.session(ai);
    s.disconnect_ai(ai).unwrap();
    let before = state();
    assert_eq!(before.0.state, ConnectionState::Disconnected);
    assert_eq!(news(old), [false; 4]);
    assert!(state() == before);
    // Only connecting ends it.
    let connected = ConnectionState::Connected;
    assert!(!s.set_ai_state(old, connected).unwrap());
    is_not_allowed(s.set_ai_state(old, ConnectionState::Disconnected));
    assert_eq!(t.openai(), ai);
    let before = state();
    assert_eq!(before.0.state, connected);
    assert_eq!(news(old), [false; 4]);
    assert!(state() == before);
    // With a new key, also without disconnecting first.
    let old = t.session(ai);
    assert_eq!(t.openai(), ai);
    assert_eq!(news(old), [false; 4]);
    let session = t.session(ai);
    s.pick_ai(JobKind::Labels, ai, &named).unwrap();
    let result = s.set_ai_choice_state(JobKind::Labels, session, &auto, ChoiceState::ModelGone);
    assert!(!result.unwrap());
    s.pick_ai(JobKind::Labels, ai, &auto).unwrap();
    assert_eq!(news(session), [true; 4]);
    // Money needs no session.
    assert!(s.set_ai_state(session, connected).unwrap());
    let at = at("2026-12-29T12:00:00Z");
    let one = reserve(s, &request(ai, dollars(DOLLAR)), at).unwrap();
    s.disconnect_ai(ai).unwrap();
    t.settle(one, Some(dollars(1)), at);
    assert_eq!(t.cost(at), 1);
}

/// Another account could pay after that.
#[test]
fn after_disconnecting_nothing_works_by_itself() {
    let t = TestStore::new();
    let s = &t.store;
    let (key, plan) = (t.openai(), t.plan());
    let turn_on = || {
        for (job, ai) in [(JobKind::Labels, key), (JobKind::Test, plan)] {
            s.pick_ai(job, ai, &ModelChoice::Auto).unwrap();
            s.set_ai_automatic(job, true).unwrap();
        }
        s.set_ai_plan_in_background(true).unwrap();
    };
    let is_on = || {
        let job = |job| s.ai_choice(job).unwrap().unwrap().automatic;
        let plan = s.ai_budget().unwrap().plan_in_background;
        [job(JobKind::Labels), job(JobKind::Test), plan]
    };
    turn_on();
    s.disconnect_ai(key).unwrap();
    assert_eq!(is_on(), [false, true, true]);
    t.openai();
    assert_eq!(is_on(), [false, true, true]);
    s.disconnect_ai(plan).unwrap();
    assert_eq!(is_on(), [false; 3]);
    // One that is disconnected does nothing at all.
    is_not_found(s.pick_ai(JobKind::Test, plan, &ModelChoice::Auto));
    t.plan();
    turn_on();
    // Another key or account in its place.
    t.plan();
    assert_eq!(is_on(), [true, false, false]);
    t.openai();
    assert_eq!(is_on(), [false; 3]);
    is_not_found(s.disconnect_ai(Uuid::now_v7()));
}

#[test]
fn a_feed_has_a_share_of_each_day() {
    let t = TestStore::new();
    let ai = t.openai();
    let (loud, other) = (t.new_feed("loud"), t.new_feed("other"));
    let ask = |feed, job, time| {
        let texts = [t.text_for_ai(feed)];
        let most = Request {
            payer: Some(Payer { feed, most: 2 }),
            job,
            texts: &texts,
            ..request(ai, dollars(1))
        };
        reserve(&t.store, &most, at(time))
    };
    let now = "2026-12-29T12:00:00Z";
    let one = ask(loud, JobKind::Labels, now).unwrap();
    ask(loud, JobKind::Labels, now).unwrap();
    assert_eq!(ask(loud, JobKind::Labels, now).err(), Some(NoRoom::Feed));
    assert!(ask(other, JobKind::Labels, now).is_ok());
    assert!(ask(loud, JobKind::Test, now).is_ok());
    // What used nothing takes nothing from the share.
    t.store.give_back_ai(one, &Nowhere, &KEY, false).unwrap();
    assert!(ask(loud, JobKind::Labels, now).is_ok());
    assert_eq!(ask(loud, JobKind::Labels, now).err(), Some(NoRoom::Feed));
    assert!(ask(loud, JobKind::Labels, "2026-12-30T00:00:00Z").is_ok());
    let unknown = Request {
        payer: Some(Payer {
            feed: Uuid::now_v7(),
            most: 1,
        }),
        ..request(ai, dollars(1))
    };
    let result = t.store.reserve_ai(&unknown, &Nowhere, &KEY, at(now));
    is_not_found(result);
}

#[test]
fn a_second_address_gives_no_second_share() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = at("2026-12-29T12:00:00Z");
    let [old, new] = t.addresses();
    let ask = |feed| {
        let most = Request {
            payer: Some(Payer { feed, most: 1 }),
            ..request(ai, dollars(1))
        };
        why_not(&t.store, &most, now)
    };
    assert_eq!(ask(old), None);
    t.merge([old, new]);
    assert_eq!(ask(new), Some(NoRoom::Feed));
}

#[test]
fn the_feed_is_forgotten_at_the_start_too() {
    let t = TestStore::new();
    let ai = t.openai();
    let feed = t.new_feed("a");
    let known = || t.number("SELECT count(*) FROM ai_usage WHERE feed_id IS NOT NULL");
    let hours = SignedDuration::from_hours;
    let now = Timestamp::now();
    let ask = |now: Timestamp| {
        let most = Request {
            payer: Some(Payer { feed, most: 9 }),
            ..request(ai, dollars(1))
        };
        let at = Moment {
            now,
            today: day_of(now, 0),
        };
        reserve(&t.store, &most, at).unwrap();
    };
    for age in [47, 49, -49] {
        t.sql().execute("DELETE FROM ai_usage", []).unwrap();
        ask(now - hours(age));
        assert_eq!(known(), 1);
        drop(t.reopened());
        assert_eq!(known(), u64::from(age == 47), "{age}");
    }
    // Without a restart, the next request does it.
    t.sql().execute("DELETE FROM ai_usage", []).unwrap();
    ask(now - hours(49));
    ask(now);
    assert_eq!(known(), 1);
}

/// Whatever stands in a row, it never counts for less.
#[test]
fn a_damaged_row_counts_as_the_most_there_is() {
    let now = at("2026-12-29T12:00:00Z");
    let full = |t: &TestStore, id| why_not(&t.store, &request(id, dollars(1)), now);
    let costs = [
        "UPDATE ai_usage SET cost = -5000000000",
        "UPDATE ai_usage SET cost = 9223372036854775807",
        "UPDATE ai_budget SET month_limit = -1",
        "UPDATE ai_budget SET month_limit = 9223372036854775807",
        "DELETE FROM ai_budget",
    ];
    for damage in costs {
        let t = TestStore::new();
        let ai = t.openai();
        reserve(&t.store, &request(ai, dollars(1)), now).unwrap();
        t.damage(damage);
        assert_eq!(full(&t, ai), Some(NoRoom::Dollars), "{damage}");
        t.store.ai_use(now).unwrap();
        // The user can set a limit again, though none is high enough for such a row.
        t.store.set_ai_month_limit(MOST).unwrap();
        let is_row = damage.contains("ai_usage");
        assert_eq!(full(&t, ai).is_some(), is_row, "{damage}");
    }
    let days = [
        "UPDATE ai_usage SET day = ''",
        "UPDATE ai_usage SET day = 'junk'",
        "UPDATE ai_usage SET day = '2 26-12-29'",
        "UPDATE ai_usage SET day = '', own_day = ''",
        "UPDATE ai_usage SET own_day = 'junk'",
        "UPDATE ai_usage SET day = '', time = ''",
        "UPDATE ai_usage SET day = '', time = 'junk'",
        "UPDATE ai_usage SET job = '', model = '', feed_id = x''",
    ];
    for damage in days {
        let t = TestStore::new();
        let ai = t.openai();
        reserve(&t.store, &request(ai, dollars(5 * DOLLAR)), now).unwrap();
        t.damage(damage);
        assert_eq!(full(&t, ai), Some(NoRoom::Dollars), "{damage}");
        assert_eq!(t.cost(now), 5 * DOLLAR, "{damage}");
    }
    let connections = [
        ("provider = 'junk'", NoRoom::NotConnected),
        ("paid_by = ''", NoRoom::NotConnected),
        ("address = 'junk'", NoRoom::NotConnected),
        ("state = 'junk'", NoRoom::NotConnected),
        ("reach = 'junk'", NoRoom::NeedsLimit),
        ("token_limit = -1", NoRoom::Tokens),
        ("token_limit = 9223372036854775807", NoRoom::Tokens),
    ];
    for (damage, why) in connections {
        let t = TestStore::new();
        let home = t.own("http://localhost:1/v1", Reach::ThisComputer);
        assert_eq!(full(&t, home), None);
        t.damage(&format!("UPDATE ai_connection SET {damage}"));
        assert_eq!(full(&t, home), Some(why), "{damage}");
        t.store.ai_connections(now.now).unwrap();
    }
}

/// It would be allowed for a model that nobody chose.
#[test]
fn a_damaged_choice_is_none() {
    let t = TestStore::new();
    let ai = t.openai();
    let named = ModelChoice::Named("a".into());
    for damage in ["state = ''", "connection_id = x''"] {
        t.store.pick_ai(JobKind::Labels, ai, &named).unwrap();
        assert!(t.store.ai_choice(JobKind::Labels).unwrap().is_some());
        t.damage(&format!("UPDATE ai_choice SET {damage}"));
        let choice = t.store.ai_choice(JobKind::Labels).unwrap();
        assert_eq!(choice, None, "{damage}");
    }
}

/// Until the next list comes.
#[test]
fn a_damaged_model_is_left_out() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = Timestamp::now();
    let mut unknown = listed("b", 1);
    (unknown.prices, unknown.answer_limit) = (None, "max_tokens");
    let list = [listed("a", u64::MAX), unknown];
    let changes = [
        "'{}'",
        "'junk'",
        "json_set(about, '$.prices.input', -1)",
        "json_set(about, '$.thinking', 'A lot')",
        "json_set(about, '$.answer_limit', 'model')",
        "json_remove(about, '$.prices.output')",
    ];
    for change in changes {
        t.store.set_ai_models(t.session(ai), &list, now).unwrap();
        assert_eq!(t.store.ai_models(ai).unwrap(), list);
        t.damage(&format!(
            "UPDATE ai_model SET about = {change} WHERE model = 'a'"
        ));
        assert_eq!(t.store.ai_models(ai).unwrap(), list[1..], "{change}");
        assert_eq!(t.store.ai_model(ai, "a").unwrap(), None, "{change}");
    }
}

/// Any number but 0 would be a yes.
#[test]
fn a_damaged_switch_is_off() {
    let t = TestStore::new();
    let ai = t.openai();
    let auto = ModelChoice::Auto;
    t.store.pick_ai(JobKind::Labels, ai, &auto).unwrap();
    t.damage("UPDATE ai_choice SET automatic = 2");
    let choice = t.store.ai_choice(JobKind::Labels).unwrap().unwrap();
    assert!(!choice.automatic);
    t.damage("UPDATE ai_budget SET plan_in_background = 2");
    assert!(!t.store.ai_budget().unwrap().plan_in_background);
    let feeds = t.addresses();
    t.damage("UPDATE subscription SET private = 1, ai_allowed = 2");
    assert_eq!(feeds.map(|feed| t.allowed(feed)), [false; 2]);
    t.merge(feeds);
    assert!(!t.allowed(feeds[1]));
}

/// What was reserved with it can still be settled, and its limits are known.
#[test]
fn a_chosen_model_that_left_the_list_is_still_known() {
    let t = TestStore::new();
    let (ai, other) = (
        t.openai(),
        t.own("http://localhost:1/v1", Reach::ThisComputer),
    );
    let now = Timestamp::now();
    let known = |id, model| {
        t.store
            .ai_model(id, model)
            .unwrap()
            .map(|one| one.prices.unwrap().input)
    };
    let choose = |model: &str| {
        let model = ModelChoice::Named(model.into());
        t.store.pick_ai(JobKind::Labels, ai, &model).unwrap();
    };
    for id in [ai, other] {
        let first = [listed("a", 1), listed("b", 1)];
        t.store.set_ai_models(t.session(id), &first, now).unwrap();
    }
    choose("a");
    for id in [ai, other] {
        t.store
            .set_ai_models(t.session(id), &[listed("c", 2)], now)
            .unwrap();
        assert_eq!(t.store.ai_models(id).unwrap(), [listed("c", 2)]);
        assert_eq!(known(id, "b"), None);
    }
    assert_eq!(known(ai, "a"), Some(1));
    // Nobody chose it there.
    assert_eq!(known(other, "a"), None);
    // It comes back with another price, and is named twice.
    let back = [listed("a", 3), listed("a", 4)];
    t.store.set_ai_models(t.session(ai), &back, now).unwrap();
    assert_eq!(t.store.ai_models(ai).unwrap(), [listed("a", 3)]);
    // It is forgotten with another choice, or with the connection.
    t.store
        .set_ai_models(t.session(ai), &[listed("c", 5)], now)
        .unwrap();
    assert_eq!(known(ai, "a"), Some(3));
    choose("c");
    assert_eq!(known(ai, "a"), None);
    t.store.set_ai_models(t.session(ai), &[], now).unwrap();
    assert_eq!(known(ai, "c"), Some(5));
    t.store.disconnect_ai(ai).unwrap();
    assert_eq!(known(ai, "c"), None);
    assert_eq!(t.connection(ai, now).models_at, None);
}

#[test]
fn a_job_has_a_model_or_auto() {
    let t = TestStore::new();
    let ai = t.openai();
    let s = &t.store;
    let choice = || s.ai_choice(JobKind::Labels).unwrap();
    assert_eq!(choice(), None);
    is_not_found(s.set_ai_automatic(JobKind::Labels, true));
    s.pick_ai(JobKind::Labels, ai, &ModelChoice::Auto).unwrap();
    let first = choice().unwrap();
    assert_eq!((first.connection, &first.model), (ai, &ModelChoice::Auto));
    assert_eq!((first.automatic, first.state), (false, ChoiceState::Ready));
    s.set_ai_automatic(JobKind::Labels, true).unwrap();
    let gone = ChoiceState::ModelGone;
    let session = t.session(ai);
    let auto = ModelChoice::Auto;
    assert!(
        s.set_ai_choice_state(JobKind::Labels, session, &auto, gone)
            .unwrap()
    );
    assert_eq!(choice().unwrap().state, ChoiceState::ModelGone);
    // Some providers have a model with this name, and it is not ours.
    for name in ["auto", "Auto", "null", "openrouter/auto", &"ñ".repeat(200)] {
        let model = ModelChoice::Named(name.into());
        s.pick_ai(JobKind::Labels, ai, &model).unwrap();
        let now = choice().unwrap();
        assert_eq!((now.model, now.automatic), (model, true));
        assert_eq!(now.state, ChoiceState::Ready);
    }
    for name in ["", " ", "a\nb", "a\u{202e}b", " a", &"ñ".repeat(201)] {
        let model = ModelChoice::Named(name.into());
        let result = s.pick_ai(JobKind::Labels, ai, &model);
        assert!(matches!(result, Err(StoreError::NotAllowed)), "{name:?}");
        let now = at("2026-12-29T12:00:00Z");
        let bad = Request {
            model: name,
            ..request(ai, dollars(1))
        };
        let result = s.reserve_ai(&bad, &Nowhere, &KEY, now);
        assert!(matches!(result, Err(StoreError::NotAllowed)), "{name:?}");
    }
    let unknown = s.pick_ai(JobKind::Labels, Uuid::now_v7(), &ModelChoice::Auto);
    is_not_found(unknown);
}

#[test]
fn connecting_again_gives_no_new_limit() {
    let t = TestStore::new();
    let now = at("2026-12-29T12:00:00Z");
    let address = "https://ai.example/v1";
    let ai = t.own(address, Reach::Public);
    t.store.set_ai_token_limit(ai, Some(10)).unwrap();
    let most = request(ai, tokens(10));
    assert_eq!(why_not(&t.store, &most, now), None);
    let models = [listed("a", 1)];
    t.store
        .set_ai_models(t.session(ai), &models, now.now)
        .unwrap();
    for state in [
        ConnectionState::KeyRefused,
        ConnectionState::KeyLocked,
        ConnectionState::NotAllowed,
    ] {
        t.store.set_ai_state(t.session(ai), state).unwrap();
        assert_eq!(t.connection(ai, now.now).state, state);
        assert_eq!(why_not(&t.store, &most, now), Some(NoRoom::NotConnected));
    }
    t.store.disconnect_ai(ai).unwrap();
    assert_eq!(why_not(&t.store, &most, now), Some(NoRoom::NotConnected));
    assert!(t.store.ai_models(ai).unwrap().is_empty());
    for spelling in [address, "https://AI.example:443/v1/"] {
        assert_eq!(t.own(spelling, Reach::Public), ai);
        assert_eq!(why_not(&t.store, &most, now), Some(NoRoom::Tokens));
    }
    // Another way of paying or another address is another connection.
    let paid = t.connect(Provider::Own, address, PaidBy::Key, Reach::Public);
    assert_ne!(paid, ai);
    assert_ne!(t.own("https://ai.example/v2", Reach::Public), ai);
    assert_eq!(t.connection(paid, now.now).token_limit, None);
}

#[test]
fn an_address_with_a_secret_is_not_stored() {
    let t = TestStore::new();
    let (own, openai) = (Provider::Own, Provider::OpenAi);
    let cases = [
        (own, "https://me:pw@ai.example/", PaidBy::Key, Reach::Public),
        (own, "https://me@ai.example/", PaidBy::Key, Reach::Public),
        (own, "https://ai.example/?key=1", PaidBy::Key, Reach::Public),
        (own, "https://ai.example/#key", PaidBy::Key, Reach::Public),
        // Ways that would have no limit.
        (own, "https://ai.example/", PaidBy::Plan, Reach::Public),
        (
            openai,
            "https://ai.example/",
            PaidBy::Nothing,
            Reach::Public,
        ),
        (openai, "https://ai.example/", PaidBy::Key, Reach::Home),
        (
            Provider::Anthropic,
            "https://ai.example/",
            PaidBy::Plan,
            Reach::Public,
        ),
    ];
    for (provider, address, paid_by, reach) in cases {
        let result = t.store.connect_ai(provider, &url(address), paid_by, reach);
        assert!(matches!(result, Err(StoreError::NotAllowed)), "{address}");
    }
    assert!(t.store.ai_connections(Timestamp::now()).unwrap().is_empty());
}

#[test]
fn a_list_of_models_is_replaced_whole() {
    let t = TestStore::new();
    let ai = t.openai();
    let now = Timestamp::now();
    let list = |names: &[&str]| -> Vec<_> {
        let one = |name: &&str| listed(name, 1);
        names.iter().map(one).collect()
    };
    let session = t.session(ai);
    let set = |models: &[Model]| t.store.set_ai_models(session, models, now);
    set(&list(&["z", "a"])).unwrap();
    set(&list(&["y", "b", "y"])).unwrap();
    assert_eq!(t.store.ai_models(ai).unwrap(), list(&["y", "b"]));
    assert_eq!(t.connection(ai, now).models_at, Some(now));
    let many: Vec<_> = (0..1001).map(|n| n.to_string()).collect();
    let many: Vec<_> = many.iter().map(String::as_str).collect();
    let mut long_name = list(&["a"]);
    long_name[0].name = "ñ".repeat(201);
    let mut two_lines = list(&["a"]);
    two_lines[0].name = "a\nb".into();
    for bad in [list(&many), list(&["a\nb"]), long_name, two_lines] {
        is_not_allowed(set(&bad));
    }
    assert_eq!(t.store.ai_models(ai).unwrap(), list(&["y", "b"]));
    set(&list(&many[..1000])).unwrap();
    assert_eq!(t.store.ai_models(ai).unwrap().len(), 1000);
    let unknown = AiSession {
        connection: Uuid::now_v7(),
        ..session
    };
    assert!(!t.store.set_ai_models(unknown, &[], now).unwrap());
}

#[test]
fn only_a_private_feed_or_one_at_home_is_asked_about() {
    let t = TestStore::new();
    let public = t.new_feed("public");
    let result = t.store.set_ai_allowed(public, true);
    is_not_allowed(result);
    let home = t.new_feed("nas");
    t.store.allow_host(home, "nas.example", 443).unwrap();
    t.store.set_ai_allowed(home, true).unwrap();
    assert!(t.allowed(home));
    t.store.set_ai_allowed(home, false).unwrap();
    assert!(!t.allowed(home));
    is_not_found(t.store.set_ai_allowed(Uuid::now_v7(), true));
}

#[test]
fn a_feed_that_could_be_private_needs_the_user() {
    let t = TestStore::new();
    let ask = |feed| t.store.ai_permission(feed).unwrap();
    let public = t.new_feed("public");
    assert_eq!(ask(public), AiPermission::NotNeeded);
    let link = url("https://a.example/3e2f1c8a-7f0b-4f3e-9d53-0b8f6d1f2a11");
    let feed = t.store.add_feed(&link, "A", None).unwrap();
    // Elsewhere in the app it is shown as before.
    assert!(!t.info(feed).private);
    assert_eq!(ask(feed), AiPermission::Missing);
    t.store.set_ai_allowed(feed, true).unwrap();
    assert_eq!(ask(feed), AiPermission::Given);
    t.store.set_feed_private(feed, true).unwrap();
    assert_eq!(ask(feed), AiPermission::Missing);
    // That is about what the app shows and exports, not about an AI.
    t.store.set_feed_private(feed, false).unwrap();
    assert_eq!(ask(feed), AiPermission::Missing);
    t.store.set_ai_allowed(feed, true).unwrap();
    assert_eq!(ask(feed), AiPermission::Given);
    t.store.set_feed_private(public, false).unwrap();
    assert_eq!(ask(public), AiPermission::NotNeeded);
    t.store.remove_feed(public).unwrap();
    assert_eq!(ask(public), AiPermission::Missing);
    assert_eq!(ask(Uuid::now_v7()), AiPermission::Missing);
    t.damage("UPDATE feed SET url = 'junk' WHERE url LIKE '%3e2f1c8a%'");
    assert_eq!(ask(feed), AiPermission::Missing);
}

#[test]
fn a_feed_that_is_made_private_is_not_allowed() {
    let t = TestStore::new();
    let feed = t.private_feed("a");
    t.store.set_feed_private(feed, false).unwrap();
    assert!(!t.allowed(feed));
    t.store.set_feed_private(feed, true).unwrap();
    assert!(!t.allowed(feed));
}

#[test]
fn a_text_comes_only_with_the_permission() {
    let t = TestStore::new();
    let (feed, public) = (t.new_feed("letters"), t.new_feed("public"));
    let (letter, open) = (t.save(item(feed, "letter")), t.save(item(public, "open")));
    let get = |article, reach| t.store.text_for_ai(article, reach);
    let outside = [Reach::Public, Reach::Home];
    let text = get(open, Reach::Public).unwrap();
    assert_eq!(text.title.as_deref(), Some("open"));
    assert_eq!(text.text, "Text of open");
    assert!(!text.is_private());
    t.store.set_feed_private(feed, true).unwrap();
    for reach in outside {
        is_not_allowed(get(letter, reach).map(drop));
    }
    assert!(get(letter, Reach::ThisComputer).unwrap().is_private());
    t.store.set_ai_allowed(feed, true).unwrap();
    for reach in outside {
        assert!(get(letter, reach).unwrap().is_private());
    }
    // Also when nobody follows the feed any more.
    t.store.remove_feed(feed).unwrap();
    is_not_allowed(get(letter, Reach::Public).map(drop));
    is_not_found(get(Uuid::now_v7(), Reach::Public).map(drop));
}

/// The page is that of a public newspaper, but only the user of this feed was meant to know that it is in it.
#[test]
fn a_page_loaded_for_a_private_feed_is_private() {
    let t = TestStore::new();
    let feed = t.new_feed("letters");
    let article = t.save(item(feed, "a"));
    let version = t.article(article).feed_version;
    let blocks = paragraph("The whole page".into());
    let page = NewPage {
        text: plain_text(&blocks),
        blocks,
        ..page(version)
    };
    assert!(t.store.save_page(article, page).unwrap());
    t.store.set_feed_full_page(feed, true).unwrap();
    let text = t.store.text_for_ai(article, Reach::Public).unwrap();
    assert_eq!(text.text, "The whole page");
    t.store.set_feed_private(feed, true).unwrap();
    is_not_allowed(t.store.text_for_ai(article, Reach::Public).map(drop));
}

/// What was allowed when the text was read can be over when it is sent.
#[test]
fn the_permission_is_asked_again_before_sending() {
    let t = TestStore::new();
    let now = at("2026-12-29T12:00:00Z");
    let (ai, home) = (
        t.openai(),
        t.own("http://localhost:1/v1", Reach::ThisComputer),
    );
    let feed = t.new_feed("letters");
    let article = t.save(item(feed, "a"));
    let ask = |ai, texts: &[TextForAi]| {
        let most = Request {
            job: JobKind::Labels,
            texts,
            ..request(ai, dollars(1))
        };
        why_not(&t.store, &most, now)
    };
    let get = |reach| [t.store.text_for_ai(article, reach).unwrap()];
    let public = get(Reach::Public);
    assert_eq!(ask(ai, &public), None);
    t.store.set_feed_private(feed, true).unwrap();
    assert_eq!(ask(ai, &public), Some(NoRoom::Private));
    // Its addresses are still whole.
    t.store.set_ai_allowed(feed, true).unwrap();
    assert_eq!(ask(ai, &public), Some(NoRoom::Private));
    let allowed = get(Reach::Public);
    assert_eq!(ask(ai, &allowed), None);
    t.store.set_ai_allowed(feed, false).unwrap();
    assert_eq!(ask(ai, &allowed), Some(NoRoom::Private));
    // What was read for this computer goes nowhere else.
    let here = get(Reach::ThisComputer);
    assert_eq!(ask(home, &here), None);
    assert_eq!(ask(ai, &here), Some(NoRoom::Private));
    t.own("http://localhost:1/v1", Reach::Home);
    assert_eq!(ask(home, &here), Some(NoRoom::Private));
    assert_eq!(t.number("SELECT count(*) FROM ai_usage"), 3);
    let without = Request {
        job: JobKind::Labels,
        ..request(ai, dollars(1))
    };
    is_not_allowed(t.store.reserve_ai(&without, &Nowhere, &KEY, now));
}

#[test]
fn followed_again_is_not_allowed() {
    let t = TestStore::new();
    let feed = t.private_feed("a");
    t.store.remove_feed(feed).unwrap();
    assert!(!t.allowed(feed));
    t.store.restore_feed(feed).unwrap();
    assert!(!t.allowed(feed));
    t.store.set_ai_allowed(feed, true).unwrap();
    t.store.remove_feed(feed).unwrap();
    assert_eq!(t.new_feed("a"), feed);
    assert!(!t.allowed(feed));
}

#[test]
fn a_replacement_is_not_allowed() {
    let t = TestStore::new();
    let old = t.private_feed("old");
    t.stop(old, Timestamp::now());
    let link = url("https://new.example/feed");
    let replaced = t.store.replace_feed(old, &link, "New", None).unwrap();
    assert!(t.info(replaced.new).private);
    assert!(!t.allowed(replaced.new) && !t.allowed(old));
    t.store.undo_replacement(&replaced).unwrap();
    assert!(!t.allowed(replaced.new) && !t.allowed(old));
}

#[test]
fn a_merge_keeps_the_stricter_one() {
    for allowed in [[true, true], [true, false], [false, true], [false, false]] {
        let t = TestStore::new();
        let feeds = t.addresses();
        for (feed, allowed) in feeds.into_iter().zip(allowed) {
            t.store.set_feed_private(feed, true).unwrap();
            t.store.set_ai_allowed(feed, allowed).unwrap();
        }
        t.merge(feeds);
        assert_eq!(t.allowed(feeds[1]), allowed == [true, true], "{allowed:?}");
    }
}

#[test]
fn nothing_of_the_ai_is_exported() {
    let t = TestStore::new();
    let feed = t.new_feed("a");
    t.store.set_feed_private(feed, true).unwrap();
    let export = || format!("{:?}", t.store.export(true).unwrap());
    let before = export();
    let ai = t.own("http://secret.local/v1", Reach::Home);
    t.store
        .pick_ai(JobKind::Labels, ai, &ModelChoice::Auto)
        .unwrap();
    t.store.set_ai_allowed(feed, true).unwrap();
    let most = Request {
        payer: Some(Payer { feed, most: 1 }),
        ..request(ai, tokens(1))
    };
    reserve(&t.store, &most, at("2026-12-29T12:00:00Z")).unwrap();
    assert_eq!(export(), before);
}

/// How many sequences are tried. More of them with this variable.
fn number(name: &str, usual: u64) -> u64 {
    std::env::var(name).map_or(usual, |number| number.parse().unwrap())
}

/// One request, as the rules see it.
#[derive(Clone, Debug)]
struct Sent {
    now: Timestamp,
    own_day: Date,
    /// The day in which it counts.
    day: Date,
    ai: usize,
    feed: Option<Uuid>,
    used: Use,
    /// Only its sum is left, which nothing changes any more.
    is_deleted: bool,
}

/// The rules of the ledger in a few lines, with a list in the place of tables.
#[derive(Default)]
struct Rules {
    sent: HashMap<u64, Sent>,
    limits: [Option<u64>; 4],
    dollars: u64,
    connected: [bool; 4],
}

/// The connections of the model.
const KEY_AI: usize = 0;
const PLAN: usize = 1;
const WEB: usize = 2;

fn month_of(day: Date) -> Date {
    day.first_of_month()
}

fn size(spent: &Use) -> u64 {
    spent.input + spent.output
}

impl Rules {
    fn correct(&mut self, at: Moment) {
        for one in self.sent.values_mut().filter(|one| !one.is_deleted) {
            let month = month_of(at.today);
            let is_of_this_month = one.day < month && month_of(one.own_day) == month;
            if one.now <= at.now || one.own_day <= at.today || is_of_this_month {
                one.day = one.own_day;
            }
            one.day = one.day.min(at.today);
        }
    }

    fn cost(&self, at: Moment) -> u64 {
        let this_month = |one: &&Sent| month_of(one.day) == month_of(at.today);
        let costs = self.sent.values().filter(this_month);
        costs.map(|one| one.used.cost.unwrap_or(0)).sum()
    }

    /// Of the month, and of today.
    fn used(&self, at: Moment) -> (Sum, Sum) {
        let mut used = (Sum::default(), Sum::default());
        for one in self.sent.values() {
            let add = |sum: &mut Sum| {
                sum.tokens += size(&one.used);
                sum.cost += one.used.cost.unwrap_or(0);
            };
            if month_of(one.day) == month_of(at.today) {
                add(&mut used.0);
            }
            if one.day == at.today {
                add(&mut used.1);
            }
        }
        used
    }

    fn answer(&self, ai: usize, most: &Use, payer: Option<Payer>, at: Moment) -> Option<NoRoom> {
        if !self.connected[ai] {
            return Some(NoRoom::NotConnected);
        }
        let needs_limit = match ai {
            KEY_AI => most.cost.is_none(),
            PLAN | WEB => true,
            _ => false,
        };
        if needs_limit && self.limits[ai].is_none() {
            return Some(NoRoom::NeedsLimit);
        }
        if let Some(payer) = payer {
            let same = self
                .sent
                .values()
                .filter(|one| one.feed == Some(payer.feed) && one.day == at.today);
            if same.count() >= payer.most as usize {
                return Some(NoRoom::Feed);
            }
        }
        if ai == KEY_AI
            && let Some(cost) = most.cost
            && self.cost(at) + cost > self.dollars
        {
            return Some(NoRoom::Dollars);
        }
        let counts = |one: &&Sent| {
            one.ai == ai
                && match ai {
                    PLAN => one.day == at.today,
                    _ => month_of(one.day) == month_of(at.today),
                }
        };
        let used: u64 = self
            .sent
            .values()
            .filter(counts)
            .map(|one| size(&one.used))
            .sum();
        let is_full = self.limits[ai].is_some_and(|limit| used + size(most) > limit);
        is_full.then_some(NoRoom::Tokens)
    }

    /// Those of a time that is too far away forget their feed.
    fn forget_feeds(&mut self, now: Timestamp) {
        let known = SignedDuration::from_hours(48);
        for one in self.sent.values_mut() {
            if one.now.duration_since(now).abs() > known {
                one.feed = None;
            }
        }
    }

    fn forget_old(&mut self, at: Moment) {
        let oldest = month_of(at.today).checked_sub(1.month()).unwrap();
        for one in self.sent.values_mut().filter(|one| one.day < oldest) {
            (one.is_deleted, one.feed, one.day) = (true, None, one.own_day);
        }
    }
}

/// Requests, answers, crashes, restarts, changed limits, travels and wrong clocks in any order. After each step the
/// ledger says what the rules say. And whatever the clock did, what was sent while it showed a month stays
/// within the limit of that month.
#[test]
fn any_order_of_steps_keeps_to_the_rules() {
    for seed in 1..=number("SEEDS", 6) {
        let mut dice = Dice(0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(seed));
        let mut t = TestStore::new();
        let ais = [
            t.openai(),
            t.plan(),
            t.own("https://ai.example/v1", Reach::Public),
            t.own("http://localhost:1/v1", Reach::ThisComputer),
        ];
        let feeds = [t.new_feed("a"), t.new_feed("b")];
        let mut rules = Rules {
            limits: [None, Some(500_000), None, None],
            dollars: 5 * DOLLAR,
            connected: [true; 4],
            ..Rules::default()
        };
        // All that was sent, also what is deleted since: by the month that the clock showed, right or wrong.
        let mut months: HashMap<Date, u64> = HashMap::new();
        let mut right: Timestamp = "2026-11-20T00:00:00Z".parse().unwrap();
        let (mut wrong_by, mut zone) = (SignedDuration::ZERO, 0);
        let mut open: Vec<(u64, Reservation)> = vec![];
        let mut next = 0;
        for step in 0..500 {
            right += SignedDuration::from_mins(dice.below(600) as i64);
            let now = right + wrong_by;
            let at = Moment {
                now,
                today: day_of(now, zone),
            };
            let case = format!("seed {seed}, step {step}, {at:?}");
            match dice.below(20) {
                0 if dice.one_in(2) => {
                    let days = [-9000, -50, -40, -19, -3, 2, 32, 35, 51, 400];
                    let days = days[dice.below(10) as usize];
                    wrong_by = SignedDuration::from_hours(24 * days);
                }
                0..3 => wrong_by = SignedDuration::ZERO,
                3 => zone = dice.below(27) as i64 - 12,
                // The app ends, and nobody knows what came of the open requests.
                4 => {
                    open.clear();
                    let folder = t.folder.join("test.db");
                    t.store = Store::open(&folder).unwrap();
                    rules.forget_feeds(Timestamp::now());
                }
                5 => {
                    let ai = dice.below(3) as usize;
                    let limit = 1000 * dice.below(400);
                    t.store.set_ai_token_limit(ais[ai], Some(limit)).unwrap();
                    rules.limits[ai] = Some(limit);
                }
                6 => {
                    let ai = dice.below(4) as usize;
                    let is_connected = dice.one_in(2);
                    let state = match is_connected {
                        true => ConnectionState::Connected,
                        false => ConnectionState::KeyRefused,
                    };
                    t.store.set_ai_state(t.session(ais[ai]), state).unwrap();
                    rules.connected[ai] = is_connected;
                }
                7..11 if !open.is_empty() => {
                    let (id, reservation) =
                        open.swap_remove(dice.below(open.len() as u64) as usize);
                    if dice.one_in(3) {
                        t.store
                            .give_back_ai(reservation, &Nowhere, &KEY, false)
                            .unwrap();
                        let is_left = |one: &Sent| !one.is_deleted;
                        if rules.sent.get(&id).is_some_and(is_left)
                            && let Some(one) = rules.sent.remove(&id)
                            && let Some(cost) = one.used.cost
                        {
                            *months.get_mut(&month_of(one.own_day)).unwrap() -= cost;
                        }
                    } else {
                        // Never more than was reserved, but sometimes without a word about the use.
                        let used = rules
                            .sent
                            .get_mut(&id)
                            .filter(|one| !one.is_deleted && !dice.one_in(4))
                            .map(|one| {
                                let before = one.used;
                                one.used.input = dice.below(before.input + 1);
                                one.used.output = dice.below(before.output + 1);
                                let cost = before.cost.map(|cost| dice.below(cost + 1));
                                let told = Use {
                                    cost: cost.filter(|_| !dice.one_in(4)),
                                    ..one.used
                                };
                                if let (Some(before), Some(cost)) = (before.cost, told.cost) {
                                    one.used.cost = Some(cost);
                                    let month = month_of(one.own_day);
                                    *months.get_mut(&month).unwrap() -= before - cost;
                                }
                                told
                            });
                        t.settle(reservation, used, at);
                        rules.correct(at);
                        rules.forget_old(at);
                    }
                }
                _ => {
                    let ai = dice.below(4) as usize;
                    let has_price = ai == KEY_AI && !dice.one_in(5);
                    let most = Use {
                        input: dice.below(90_000),
                        output: dice.below(4_000),
                        cost: has_price.then(|| dice.below(DOLLAR)),
                        ..NOTHING
                    };
                    let payer = dice.one_in(2).then(|| Payer {
                        feed: feeds[dice.below(2) as usize],
                        most: 2,
                    });
                    rules.forget_feeds(now);
                    rules.correct(at);
                    let expected = rules.answer(ai, &most, payer, at);
                    let asked = Request {
                        payer,
                        ..request(ais[ai], most)
                    };
                    match reserve(&t.store, &asked, at) {
                        Err(why) => assert_eq!(Some(why), expected, "{case}"),
                        Ok(reservation) => {
                            assert_eq!(expected, None, "{case}");
                            if let Some(cost) = most.cost {
                                *months.entry(month_of(at.today)).or_default() += cost;
                            }
                            let one = Sent {
                                now,
                                own_day: at.today,
                                day: at.today,
                                ai,
                                feed: payer.map(|payer| payer.feed),
                                used: most,
                                is_deleted: false,
                            };
                            rules.sent.insert(next, one);
                            open.push((next, reservation));
                            next += 1;
                        }
                    }
                }
            }
            rules.correct(at);
            assert_eq!(t.used(at), rules.used(at), "{case}");
            for (month, cost) in &months {
                assert!(*cost <= rules.dollars, "{case}: {month} has {cost}");
            }
        }
        assert!(next > 20, "{next} requests");
    }
}
