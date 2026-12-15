-- UIDs are monotonic per mailbox. EXAMINE observes this cursor without advancing it.
CREATE TABLE IF NOT EXISTS recent_cursor (
    box INTEGER PRIMARY KEY REFERENCES boxes(id) ON DELETE CASCADE,
    first_uid INTEGER NOT NULL
);
