CREATE TABLE IF NOT EXISTS searches (
    search_id BLOB PRIMARY KEY NOT NULL,
    session_id BLOB NOT NULL REFERENCES search_sessions(session_id) ON DELETE CASCADE,
    summary TEXT NOT NULL,
    query TEXT NOT NULL
);
-- Crossref can reveal the other DOI only after the request returns.
-- Retain the deletion guard until all committed rows have been checked.
CREATE INDEX IF NOT EXISTS active_crossref ON searches(search_id)
    WHERE json_extract(summary,'$.state')='running' AND json_extract(summary,'$.provider')='crossref';
CREATE TABLE IF NOT EXISTS withdrawn_revisions (
    search_id BLOB NOT NULL REFERENCES searches(search_id) ON DELETE CASCADE,
    -- Legacy name. SHA-256 of the canonical, namespaced Identifier JSON, including non-DOI keys.
    doi_hash BLOB NOT NULL,
    PRIMARY KEY(search_id,doi_hash)
);
CREATE TABLE IF NOT EXISTS search_groups (
    search_id BLOB NOT NULL REFERENCES searches(search_id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    progress TEXT NOT NULL,
    PRIMARY KEY(search_id,position)
);
CREATE INDEX IF NOT EXISTS session_searches ON searches(session_id);
CREATE TABLE IF NOT EXISTS candidates (
    candidate_id BLOB PRIMARY KEY NOT NULL,
    session_id BLOB NOT NULL REFERENCES search_sessions(session_id) ON DELETE CASCADE,
    current_id BLOB NOT NULL,
    decision TEXT NOT NULL,
    latest_result BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS current_candidates ON candidates(current_id);
CREATE INDEX IF NOT EXISTS session_candidates ON candidates(session_id);
CREATE TABLE IF NOT EXISTS candidate_identities (
    session_id BLOB NOT NULL,
    identity TEXT NOT NULL,
    candidate_id BLOB NOT NULL REFERENCES candidates(candidate_id) ON DELETE CASCADE,
    PRIMARY KEY(session_id, identity)
);
CREATE INDEX IF NOT EXISTS candidate_keys ON candidate_identities(candidate_id);
CREATE TABLE IF NOT EXISTS search_results (
    result_id BLOB PRIMARY KEY NOT NULL,
    search_id BLOB NOT NULL REFERENCES searches(search_id) ON DELETE CASCADE,
    candidate_id BLOB REFERENCES candidates(candidate_id),
    first INTEGER NOT NULL,
    paper_id BLOB,
    summary TEXT NOT NULL,
    evidence TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS search_order ON search_results(search_id);
CREATE INDEX IF NOT EXISTS pending_crossref ON search_results(search_id)
    WHERE json_extract(summary,'$.pending_identity');
CREATE INDEX IF NOT EXISTS candidate_occurrences ON search_results(candidate_id);
CREATE TABLE IF NOT EXISTS screening_decisions (
    candidate_id BLOB NOT NULL REFERENCES candidates(candidate_id) ON DELETE CASCADE,
    requested_id BLOB NOT NULL,
    result_id BLOB NOT NULL,
    decided_at_ms INTEGER NOT NULL,
    decision TEXT NOT NULL,
    paper_id BLOB
);
CREATE INDEX IF NOT EXISTS decision_history ON screening_decisions(candidate_id);
CREATE INDEX IF NOT EXISTS candidates_by_identity ON candidate_identities(identity);
CREATE TABLE IF NOT EXISTS candidate_versions (
    session_id BLOB NOT NULL,
    target TEXT NOT NULL,
    toward_preprint INTEGER NOT NULL,
    candidate_id BLOB NOT NULL REFERENCES candidates(candidate_id) ON DELETE CASCADE,
    disputed INTEGER NOT NULL,
    PRIMARY KEY(session_id,target,toward_preprint,candidate_id)
);
CREATE INDEX IF NOT EXISTS declarations_by_candidate ON candidate_versions(candidate_id);
-- A revision declaration is a lookup clue, never an identity binding.
CREATE TABLE IF NOT EXISTS revision_links (
    paper_id BLOB REFERENCES papers(paper_id) ON DELETE CASCADE,
    candidate_id BLOB REFERENCES candidates(candidate_id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    target TEXT NOT NULL,
    evidence TEXT,
    CHECK ((paper_id IS NULL) <> (candidate_id IS NULL)),
    UNIQUE(paper_id,source,target),
    UNIQUE(candidate_id,source,target)
);
CREATE INDEX IF NOT EXISTS revision_targets ON revision_links(target);
CREATE INDEX IF NOT EXISTS revision_sources ON revision_links(source) WHERE paper_id IS NOT NULL;
CREATE TABLE IF NOT EXISTS search_relations (
    search_id BLOB NOT NULL REFERENCES searches(search_id) ON DELETE CASCADE,
    source_group INTEGER NOT NULL,
    source_page INTEGER NOT NULL,
    position INTEGER NOT NULL,
    resolved INTEGER NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY(search_id,source_group,source_page,position)
);
CREATE TABLE IF NOT EXISTS candidate_verifications (
    result_id BLOB PRIMARY KEY NOT NULL REFERENCES search_results(result_id) ON DELETE CASCADE,
    evidence TEXT NOT NULL
);
-- Confirmed version declarations that joined records in this investigation.
-- They outlive Library membership, but never the Candidate.
CREATE TABLE IF NOT EXISTS candidate_bindings (
    candidate_id BLOB NOT NULL REFERENCES candidates(candidate_id) ON DELETE CASCADE,
    source TEXT NOT NULL,
    target TEXT NOT NULL,
    toward_preprint INTEGER NOT NULL,
    PRIMARY KEY(candidate_id,source,target)
);

-- Only native conference evidence, addressable by title without scanning past searches.
CREATE TABLE IF NOT EXISTS conference_records (
    paper_id BLOB REFERENCES papers(paper_id) ON DELETE CASCADE,
    candidate_id BLOB REFERENCES candidates(candidate_id) ON DELETE CASCADE,
    identity TEXT NOT NULL,
    title TEXT NOT NULL,
    evidence TEXT NOT NULL,
    CHECK ((paper_id IS NULL) <> (candidate_id IS NULL)),
    UNIQUE(paper_id,evidence),
    UNIQUE(candidate_id,evidence)
);
CREATE INDEX IF NOT EXISTS conference_titles ON conference_records(title);
CREATE INDEX IF NOT EXISTS conference_keys ON conference_records(identity);
CREATE TABLE IF NOT EXISTS conference_checks (
    result_id BLOB PRIMARY KEY NOT NULL REFERENCES search_results(result_id) ON DELETE CASCADE,
    evidence TEXT NOT NULL
);

-- A normalized title only selects potential DOI/PMID pairs for native verification.
CREATE TABLE IF NOT EXISTS publication_clues (
    paper_id BLOB REFERENCES papers(paper_id) ON DELETE CASCADE,
    candidate_id BLOB REFERENCES candidates(candidate_id) ON DELETE CASCADE,
    title TEXT NOT NULL,
    source TEXT NOT NULL,
    target TEXT NOT NULL,
    CHECK ((paper_id IS NULL) <> (candidate_id IS NULL)),
    UNIQUE(paper_id,title,source,target),
    UNIQUE(candidate_id,title,source,target)
);
CREATE INDEX IF NOT EXISTS publication_titles ON publication_clues(title);
CREATE INDEX IF NOT EXISTS publication_sources ON publication_clues(source);
CREATE TABLE IF NOT EXISTS publication_checks (
    result_id BLOB PRIMARY KEY NOT NULL REFERENCES search_results(result_id) ON DELETE CASCADE,
    evidence TEXT NOT NULL
);

-- Immutable source descriptions are independent of sessions and subscriptions.
CREATE TABLE IF NOT EXISTS source_facts (
    fact_id INTEGER PRIMARY KEY,
    source_id TEXT NOT NULL,
    description TEXT NOT NULL,
    record_id TEXT NOT NULL,
    observed_at INTEGER NOT NULL,
    registry_release TEXT NOT NULL,
    UNIQUE(source_id, description, registry_release, record_id)
);
CREATE TABLE IF NOT EXISTS source_keys (
    lookup TEXT NOT NULL,
    fact_id INTEGER NOT NULL REFERENCES source_facts(fact_id),
    PRIMARY KEY(lookup,fact_id)
);

-- A Source ID or a partial list does not prove that the number was checked.
CREATE TABLE IF NOT EXISTS source_checks (
    issn TEXT PRIMARY KEY NOT NULL,
    observed_at INTEGER NOT NULL,
    receipt TEXT NOT NULL
);

-- Non-bibliographic rows have no link to screening or the Library.
CREATE TABLE IF NOT EXISTS discovery_results (
    search_id BLOB NOT NULL REFERENCES searches(search_id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY(search_id,position)
);

-- Group pages keep their request evidence in discovery_results. The
-- corresponding top-level buckets can be read at an independent page size.
CREATE TABLE IF NOT EXISTS aggregate_groups (
    search_id BLOB NOT NULL REFERENCES searches(search_id) ON DELETE CASCADE,
    part INTEGER NOT NULL,
    position INTEGER NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY(search_id,part,position)
);
