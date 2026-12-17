CREATE TABLE workflow_draft_launches (
    session_id BLOB PRIMARY KEY NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    project_id BLOB NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    workspace_id BLOB NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    agent_run_id BLOB NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
    turn_id BLOB NOT NULL REFERENCES agent_turns(id) ON DELETE CASCADE,
    run_attempt_id BLOB NOT NULL REFERENCES agent_run_attempts(id) ON DELETE CASCADE,
    message_id BLOB NOT NULL,
    token_hash TEXT NOT NULL,
    main_agent_config_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_node_executions_session ON node_executions(session_id);
CREATE INDEX IF NOT EXISTS idx_split_subtasks_session ON workflow_split_subtasks(session_id);

CREATE VIEW workflow_composable_sessions AS
SELECT s.id AS session_id, s.workspace_id, m.project_id
FROM sessions s
JOIN session_project_memberships m ON m.session_id = s.id
WHERE NOT EXISTS (SELECT 1 FROM workflow_main_session_bindings WHERE session_id = s.id)
  AND NOT EXISTS (SELECT 1 FROM workflow_attempts WHERE main_session_id = s.id)
  AND NOT EXISTS (SELECT 1 FROM node_executions WHERE session_id = s.id)
  AND NOT EXISTS (SELECT 1 FROM workflow_split_subtasks WHERE session_id = s.id)
  AND NOT EXISTS (
      SELECT 1 FROM agent_task_bindings b JOIN tasks t ON t.id = b.task_id
      WHERE b.session_id = s.id AND t.parent_task_id IS NOT NULL
  )
  AND NOT EXISTS (
      SELECT 1 FROM agent_runs r JOIN orchestration_agent_run_links l ON l.agent_run_id = r.id
      WHERE r.session_id = s.id
  )
  AND NOT EXISTS (
      SELECT 1 FROM workflow_attempts a JOIN workflows w ON w.id = a.workflow_id,
           json_each(w.graph_json, '$.nodes') n
      WHERE a.workspace_id = s.workspace_id
        AND upper(replace(json_extract(n.value, '$.data.session_id'), '-', '')) = hex(s.id)
  );
