-- How a user arranges instances. No row means the defaults. `own` is a JSON list of groups.
CREATE TABLE user_groups (
  user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  source TEXT NOT NULL CHECK (source IN ('ldmulti', 'own')),
  own TEXT NOT NULL
) STRICT;
