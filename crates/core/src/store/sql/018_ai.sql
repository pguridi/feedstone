-- All of this is local only: never synced, and in no export. Amounts of money are whole billionths of a dollar.

-- An AI that the user connected. One for each provider, address and way of paying. It stays after disconnecting,
-- with its limit and its use, or connecting again would give a new limit.
CREATE TABLE ai_connection (
    id           BLOB PRIMARY KEY,
    provider     TEXT NOT NULL,
    -- Without a login, a query and a last slash.
    address      TEXT NOT NULL,
    -- 'key', 'plan' or 'nothing'.
    paid_by      TEXT NOT NULL,
    -- 'public', 'home' or 'this_computer'.
    reach        TEXT NOT NULL,
    state        TEXT NOT NULL,
    -- Whether the system may have a key for it. Set before one is stored, and 0 only after it was deleted.
    has_key      INTEGER NOT NULL DEFAULT 0 CHECK (has_key IN (0, 1)),
    -- Counts how often it was connected, so that late news of an earlier key or account changes nothing.
    session      INTEGER NOT NULL DEFAULT 1,
    -- Until when automatic work waits, and why. One of more than a day was set by a wrong clock.
    paused_until TEXT,
    paused_why   TEXT,
    -- Pauses since the last success, because each is longer than the one before.
    failures     INTEGER NOT NULL DEFAULT 0,
    -- For a day when a plan pays, otherwise for a month. Null: none was set.
    token_limit  INTEGER CHECK (token_limit BETWEEN 0 AND 10000000000000),
    -- When its list of models was read.
    models_at    TEXT,
    UNIQUE (provider, address, paid_by)
) STRICT;

-- The last list of models of a connection, in the order of the provider. A request needs the prices and limits of
-- its model also after a restart, and "Auto" needs something to pick from.
CREATE TABLE ai_model (
    connection_id BLOB NOT NULL REFERENCES ai_connection (id) ON DELETE CASCADE,
    model         TEXT NOT NULL,
    -- Null: it left the list, but a job still has it as its choice.
    position      INTEGER,
    -- What is known of it, as JSON.
    about         TEXT NOT NULL,
    PRIMARY KEY (connection_id, model)
) STRICT, WITHOUT ROWID;

-- Who does a type of task. No row: nobody yet.
CREATE TABLE ai_choice (
    job           TEXT PRIMARY KEY,
    connection_id BLOB NOT NULL REFERENCES ai_connection (id),
    -- Null: "Auto", so no name of a model can be mistaken for it.
    model         TEXT CHECK (length(model) BETWEEN 1 AND 200),
    -- Whether it may work without being asked.
    automatic     INTEGER NOT NULL DEFAULT 0 CHECK (automatic IN (0, 1)),
    state         TEXT NOT NULL DEFAULT 'ready'
) STRICT;

-- One row for each request, written before it is sent. It names no article.
CREATE TABLE ai_usage (
    -- A number is never used again, or a late answer could change the row of another request.
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    -- The day in which it counts. Another one than own_day only while or after the clock was wrong, or when the
    -- user went to a time zone where that day has not begun.
    day           TEXT NOT NULL CHECK (day GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    -- When it was sent, and the day where the user was then.
    time          TEXT NOT NULL,
    own_day       TEXT NOT NULL CHECK (own_day GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    connection_id BLOB NOT NULL REFERENCES ai_connection (id),
    job           TEXT NOT NULL,
    -- The one that was asked, also when "Auto" picked it.
    model         TEXT NOT NULL CHECK (length(model) BETWEEN 1 AND 200),
    -- The feed that pays with its share of a day. Null for none, and after two days.
    feed_id       BLOB REFERENCES feed (id) ON DELETE SET NULL,
    -- Tokens. input has cached and written in it. Until an answer tells, all are the most that was expected.
    input         INTEGER NOT NULL CHECK (input BETWEEN 0 AND 10000000000000),
    cached        INTEGER NOT NULL CHECK (cached BETWEEN 0 AND 10000000000000),
    written       INTEGER NOT NULL CHECK (written BETWEEN 0 AND 10000000000000),
    output        INTEGER NOT NULL CHECK (output BETWEEN 0 AND 10000000000000),
    -- Null when nobody knows the price, or when it does not count towards the limit in dollars.
    cost          INTEGER CHECK (cost BETWEEN 0 AND 10000000000000)
) STRICT;

-- Has all that the limits need, so that no row is read.
CREATE INDEX ai_usage_by_day ON ai_usage (day, connection_id, job, input, output, cost);
CREATE INDEX ai_usage_moved ON ai_usage (time) WHERE day <> own_day;
CREATE INDEX ai_usage_with_feed ON ai_usage (time) WHERE feed_id IS NOT NULL;
CREATE INDEX ai_usage_by_feed ON ai_usage (feed_id, job, day) WHERE feed_id IS NOT NULL;

-- What the rows of ai_usage that were deleted had used, for the day on which each was sent. Both limits count it, because
-- a clock that is ahead makes rows old that are not. At most 365 rows in a year for each connection, and they stay.
CREATE TABLE ai_day (
    day           TEXT NOT NULL CHECK (day GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'),
    connection_id BLOB NOT NULL REFERENCES ai_connection (id),
    tokens        INTEGER NOT NULL CHECK (tokens BETWEEN 0 AND 10000000000000),
    cost          INTEGER NOT NULL CHECK (cost BETWEEN 0 AND 10000000000000),
    PRIMARY KEY (day, connection_id)
) STRICT, WITHOUT ROWID;

-- One row. Without it, nothing may cost money.
CREATE TABLE ai_budget (
    only_row           INTEGER PRIMARY KEY CHECK (only_row = 1),
    -- For all connections with a key at a known provider together. 5 dollars at first.
    month_limit        INTEGER NOT NULL CHECK (month_limit BETWEEN 0 AND 10000000000000),
    -- Whether automatic work may use the ChatGPT plan.
    plan_in_background INTEGER NOT NULL DEFAULT 0 CHECK (plan_in_background IN (0, 1))
) STRICT;
INSERT INTO ai_budget (only_row, month_limit) VALUES (1, 5000000000);

-- Whether the articles of a feed that is private, could be, or is at home, may go to an AI outside this computer.
ALTER TABLE subscription ADD COLUMN ai_allowed INTEGER NOT NULL DEFAULT 0 CHECK (ai_allowed IN (0, 1));
