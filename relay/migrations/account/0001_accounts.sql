-- Who signs in, with what, and on which computers. No page, memory, rule or
-- key: those stay with the person.
CREATE TABLE accounts (
  id TEXT PRIMARY KEY,
  -- Where the person keeps their library, as "github:alex/wenlan".
  library TEXT
) STRICT;

CREATE TABLE identities (
  provider TEXT NOT NULL,
  -- The provider's own number for the person. A name can change hands.
  subject TEXT NOT NULL,
  account_id TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  login TEXT NOT NULL,
  PRIMARY KEY (provider, subject),
  UNIQUE (account_id, provider)
) STRICT;

CREATE TABLE devices (
  account_id TEXT NOT NULL REFERENCES accounts (id) ON DELETE CASCADE,
  id TEXT NOT NULL,
  name TEXT NOT NULL,
  -- SHA-256 of the session. The session itself is only on that computer.
  session_hash TEXT NOT NULL UNIQUE,
  seen_at INTEGER NOT NULL,
  PRIMARY KEY (account_id, id)
) STRICT;

-- Sessions the person ended on purpose, from another computer or with the
-- account, so that the computer stops instead of signing in again. A hash that
-- leads to nobody.
CREATE TABLE ended (
  session_hash TEXT PRIMARY KEY,
  at INTEGER NOT NULL
) STRICT;
