ALTER TABLE workflows ADD COLUMN session_callable INTEGER NOT NULL DEFAULT 0;
ALTER TABLE workflows ADD COLUMN conversation_private INTEGER NOT NULL DEFAULT 0;
ALTER TABLE workflows ADD COLUMN session_recipe TEXT;
UPDATE workflows SET conversation_private=1 WHERE id IN (
    SELECT confirmation_id FROM workflow_drafts WHERE confirmation_id IS NOT NULL
);

ALTER TABLE workflow_draft_edits RENAME TO previous_workflow_draft_edits;
ALTER TABLE workflow_drafts RENAME TO previous_workflow_drafts;
CREATE TABLE workflow_drafts (
    id BLOB PRIMARY KEY NOT NULL,
    session_id BLOB NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    project_id BLOB NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    workspace_id BLOB NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL DEFAULT 0,
    draft_json TEXT NOT NULL,
    material_hashes TEXT NOT NULL DEFAULT '{}',
    confirmation_id BLOB UNIQUE REFERENCES workflows(id) ON DELETE RESTRICT,
    run_id BLOB,
    instance_id BLOB,
    source_message_id BLOB,
    main_agent_config_json TEXT,
    token_hash TEXT,
    agent_run_id BLOB,
    turn_id BLOB,
    run_attempt_id BLOB,
    message_id BLOB,
    updated_at TEXT NOT NULL DEFAULT (datetime('now','subsec')),
    archived_at TEXT,
    source_workflow_id BLOB,
    source_revision INTEGER,
    proposal_json TEXT,
    CHECK ((run_id IS NULL) = (instance_id IS NULL)),
    CHECK (run_id IS NULL OR confirmation_id IS NOT NULL)
);
INSERT INTO workflow_drafts SELECT *,NULL,NULL,NULL,NULL FROM previous_workflow_drafts;
CREATE UNIQUE INDEX idx_current_session_draft ON workflow_drafts(session_id) WHERE archived_at IS NULL;
CREATE INDEX idx_session_draft_history ON workflow_drafts(session_id,archived_at);
CREATE UNIQUE INDEX idx_session_draft_instance ON workflow_drafts(instance_id);
CREATE INDEX idx_session_draft_source ON workflow_drafts(source_workflow_id);
CREATE TABLE workflow_draft_edits (
    draft_id BLOB NOT NULL REFERENCES workflow_drafts(id) ON DELETE CASCADE,
    request_id TEXT NOT NULL,
    request_hash TEXT NOT NULL,
    revision INTEGER NOT NULL,
    human INTEGER NOT NULL,
    source_message_id BLOB,
    draft_json TEXT NOT NULL,
    PRIMARY KEY (draft_id, request_id),
    UNIQUE (draft_id, revision)
);
INSERT INTO workflow_draft_edits SELECT * FROM previous_workflow_draft_edits;
DROP TABLE previous_workflow_draft_edits;
DROP TABLE previous_workflow_drafts;

CREATE VIEW finished_session_workflows AS
SELECT d.session_id,d.id AS draft_id,d.instance_id,d.confirmation_id,r.id AS run_id,r.status
FROM workflow_drafts d
JOIN workflow_attempts a ON a.id=d.instance_id AND a.main_session_id=d.session_id
JOIN workflow_main_session_bindings b ON b.session_id=d.session_id AND b.workflow_id=d.confirmation_id
JOIN workflow_runs r ON r.id=a.latest_run_id AND r.attempt_id=a.id
WHERE d.archived_at IS NULL AND r.status IN ('succeeded','failed','canceled')
  AND NOT EXISTS (SELECT 1 FROM workflow_runs other WHERE other.attempt_id=a.id AND
      (other.status NOT IN ('succeeded','failed','canceled')
       OR EXISTS (SELECT 1 FROM workflow_project_slots p WHERE p.run_id=other.id)
       OR EXISTS (SELECT 1 FROM workflow_run_queue q WHERE q.run_id=other.id AND q.phase!='finished')));

CREATE VIEW workflow_draft_candidates AS
SELECT * FROM workflow_composable_sessions
UNION ALL
SELECT f.session_id, s.workspace_id, m.project_id
FROM finished_session_workflows f
JOIN sessions s ON s.id=f.session_id
JOIN session_project_memberships m ON m.session_id=s.id
JOIN workflow_drafts d ON d.id=f.draft_id AND d.project_id=m.project_id AND d.workspace_id=s.workspace_id
WHERE f.status IN ('succeeded','canceled');
