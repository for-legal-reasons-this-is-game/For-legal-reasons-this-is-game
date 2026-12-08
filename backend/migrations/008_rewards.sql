-- what each day of the streak pays, set by admins
CREATE TABLE IF NOT EXISTS daily_rewards (
  day SMALLINT PRIMARY KEY CHECK (day BETWEEN 1 AND 7),
  ledger_id INTEGER NOT NULL REFERENCES ledgers(ledger_id),
  amount NUMERIC(39, 0) NOT NULL CHECK (amount > 0) -- smallest units
);

-- one row per user and UTC day. It is saved before the money moves, paid_at says it did.
CREATE TABLE IF NOT EXISTS daily_claims (
  user_id UUID NOT NULL REFERENCES users(user_id),
  claim_date DATE NOT NULL,
  streak_day SMALLINT NOT NULL CHECK (streak_day BETWEEN 1 AND 7),
  ledger_id INTEGER NOT NULL REFERENCES ledgers(ledger_id),
  amount NUMERIC(39, 0) NOT NULL CHECK (amount > 0),
  account_id UUID NOT NULL REFERENCES accounts(account_id),
  transfer_id UUID NOT NULL UNIQUE, -- the TigerBeetle transfer, so a retry can't pay twice
  paid_at TIMESTAMPTZ,
  PRIMARY KEY (user_id, claim_date)
);

CREATE TABLE IF NOT EXISTS quests (
  quest_id UUID PRIMARY KEY,
  user_id UUID NOT NULL REFERENCES users(user_id),
  quest_key TEXT NOT NULL, -- which of the quests in quest_rules.rs
  reward_eur SMALLINT NOT NULL CHECK (reward_eur > 0),
  assigned_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  completed_at TIMESTAMPTZ,
  account_id UUID REFERENCES accounts(account_id), -- set when claimed
  transfer_id UUID UNIQUE,                         -- set when claimed
  paid_at TIMESTAMPTZ
);

CREATE INDEX IF NOT EXISTS quests_user_time ON quests(user_id, assigned_at DESC);
