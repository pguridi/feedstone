-- The name that the feed has there, as plain text. The user can change it there, so it tells one feed better than ours.
ALTER TABLE server_feed ADD COLUMN there_title TEXT;
