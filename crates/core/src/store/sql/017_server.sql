-- Local only: never synced. The server that the marks and feeds are shared with, such as FreshRSS: one at most.
-- Its password is in the store of the system for secrets. Neither that nor a token ever stands here.
CREATE TABLE server (
    only_row         INTEGER PRIMARY KEY CHECK (only_row = 1),
    -- A new one each time the user connects, also to the same server. What an older one still brings is
    -- not written any more.
    id               BLOB NOT NULL,
    -- 'freshrss' or 'miniflux': the IDs below are those of this program.
    kind             TEXT NOT NULL,
    -- The whole address, and who logs in there. Together they are the name of the password.
    address          TEXT NOT NULL,
    name             TEXT NOT NULL,
    -- Whether the user confirmed it as one at home.
    is_home          INTEGER NOT NULL,
    connected_at     TEXT NOT NULL,
    -- Why nothing is asked until the user acts: 'no_password', 'no_access' or 'refused'.
    stopped          TEXT,
    -- What the last login showed, when it is not `kind`. The user has to choose anew.
    new_kind         TEXT,
    -- Whether the articles there are not those that were known. The user has to choose anew.
    was_restored     INTEGER NOT NULL DEFAULT 0,
    -- What the user chose for the first connection: 'both' or 'take'. Null until then.
    choice           TEXT,
    chosen_at        TEXT,
    -- The number of the form of the hashes of links and titles. With another one all of them are made anew.
    print_form       INTEGER NOT NULL,
    -- Whether the last list of unread articles was whole. Null before the first. Without it "read" does not
    -- arrive.
    unread_was_whole INTEGER,
    last_success_at  TEXT,
    -- In a row, logins too.
    failures         INTEGER NOT NULL DEFAULT 0,
    paused_until     TEXT,
    -- A code of ours, never what the server said.
    last_error       TEXT,
    -- The same address with `https`, when the server says that it is there now.
    moved_to         TEXT,
    -- When the user last let new feeds in. Those that came before do not count for the limit of 7 days.
    feeds_allowed_at TEXT
) STRICT;

-- The feeds that are there, and what was decided about those that are not. One of ours without a row is still
-- to be sent.
CREATE TABLE server_feed (
    id            INTEGER PRIMARY KEY,
    -- Such as 'feed/5'. Null when the server does not have it, or not yet.
    there_id      TEXT UNIQUE,
    -- Its address as the server writes it. An ID with another address is another feed. It may hold a token.
    there_url     TEXT,
    -- Null for one that is only there. Two of theirs can be one of ours. The row outlives the feed, or one
    -- that was removed here would come back.
    feed_id       BLOB REFERENCES feed (id) ON DELETE SET NULL,
    -- 'there': the server has it. 'sending': it does not have it yet. 'stays': the user keeps it only here.
    -- 'gone': it was removed there, and the user has not said what to do. 'left': it stays only there.
    state         TEXT NOT NULL,
    -- When it was first seen there.
    seen_at       TEXT,
    -- When it came from there to here, for the limit of 7 days.
    taken_at      TEXT,
    -- When it was last sent. The answer may have been lost, so the list of feeds tells whether it worked.
    sent_at       TEXT,
    -- In a row, and until when it is not sent again.
    failures      INTEGER NOT NULL DEFAULT 0,
    next_at       TEXT,
    -- Whether what was read and saved here before the server had the feed is still to be sent.
    brings_marks  INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX server_feed_by_feed ON server_feed (feed_id);

-- Under which address and name a password may be stored. Noted before it is stored, and gone after it was deleted.
-- So one that a crash or a locked store left behind is found and deleted, unless it is that of `server`.
CREATE TABLE server_password (
    address TEXT NOT NULL,
    name    TEXT NOT NULL,
    PRIMARY KEY (address, name)
) STRICT, WITHOUT ROWID;
