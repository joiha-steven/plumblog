-- One row per day, release version and door (cron, admin, update): how many times it asked.
-- Nothing else is stored: no address, user agent, site name or time of day.
CREATE TABLE IF NOT EXISTS hits (
  day TEXT NOT NULL,
  version TEXT NOT NULL,
  via TEXT NOT NULL,
  n INTEGER NOT NULL,
  PRIMARY KEY (day, version, via)
) WITHOUT ROWID;
