-- Local only: never synced. Until when the server asked not to be asked again.
ALTER TABLE fetch_state ADD COLUMN paused_until TEXT;
