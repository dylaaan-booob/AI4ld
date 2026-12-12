CREATE TABLE IF NOT EXISTS searches (
    search_id BLOB PRIMARY KEY NOT NULL,
    session_id BLOB NOT NULL REFERENCES search_sessions(session_id) ON DELETE CASCADE,
    summary TEXT NOT NULL,
    query TEXT NOT NULL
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
    PRIMARY KEY(session_id,target,toward_preprint,candidate_id)
);
CREATE INDEX IF NOT EXISTS declarations_by_candidate ON candidate_versions(candidate_id);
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
