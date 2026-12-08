-- Marks the house (admins and the `house` realm role), set at every login. The leaderboard leaves
-- these users out.
ALTER TABLE users ADD COLUMN IF NOT EXISTS is_house BOOLEAN NOT NULL DEFAULT FALSE;
