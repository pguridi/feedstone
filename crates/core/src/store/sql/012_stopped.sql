-- When a feed that fails counts as dead. All of this is local and never synced: another computer may reach
-- the feed. Nobody knows on how many days a feed failed before, so every one starts to count from now.

-- The first day of this row of failures that was counted.
ALTER TABLE fetch_state ADD COLUMN failing_since TEXT;
-- On how many days it failed while another feed worked.
ALTER TABLE fetch_state ADD COLUMN failing_days INTEGER NOT NULL DEFAULT 0;
-- How many of them, the last ones in a row, said that the feed is gone for good.
ALTER TABLE fetch_state ADD COLUMN gone_days INTEGER NOT NULL DEFAULT 0;
-- When a day was last counted.
ALTER TABLE fetch_state ADD COLUMN counted_at TEXT;
-- Since when it is asked only once a month.
ALTER TABLE fetch_state ADD COLUMN stopped_at TEXT;
