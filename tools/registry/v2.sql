CREATE TABLE metadata(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE publishers(id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE sources(id INTEGER PRIMARY KEY, type TEXT NOT NULL, title TEXT NOT NULL, issn_l TEXT,
    publisher_id INTEGER REFERENCES publishers(id));
CREATE TABLE identifiers(issn TEXT NOT NULL, source_id INTEGER NOT NULL REFERENCES sources(id),
    PRIMARY KEY(issn, source_id)) WITHOUT ROWID;
CREATE TABLE aliases(source_id INTEGER NOT NULL REFERENCES sources(id),
    role TEXT NOT NULL CHECK(role IN ('alias', 'abbreviation')), name TEXT NOT NULL,
    PRIMARY KEY(source_id, role, name)) WITHOUT ROWID;
CREATE TABLE name_keys(norm TEXT NOT NULL, source_id INTEGER NOT NULL REFERENCES sources(id),
    PRIMARY KEY(norm, source_id)) WITHOUT ROWID;
CREATE INDEX identifiers_by_source ON identifiers(source_id);
