CREATE TABLE workflow_drafts (
    id BLOB PRIMARY KEY NOT NULL,
    session_id BLOB NOT NULL UNIQUE REFERENCES sessions(id) ON DELETE CASCADE,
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
    CHECK ((run_id IS NULL) = (instance_id IS NULL)),
    CHECK (run_id IS NULL OR confirmation_id IS NOT NULL)
);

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
