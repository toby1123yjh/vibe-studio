use std::collections::{BTreeMap, BTreeSet};

use executors::{
    executors::provider_adapter::DirectProvider,
    profile::{ExecutorConfig, ExecutorConfigs},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Digest;
use sqlx::{FromRow, SqliteConnection, SqlitePool, types::Json};
use tokio::io::AsyncReadExt;
use uuid::Uuid;
use workflow::composition::{Draft, Operation};

use super::{
    management::{self, WorkflowManagementCaller, WorkflowSubmission, WorkflowSubmissionAction},
    runner::workflow_control_root_in,
};
use crate::{error::ApiError, routes::integrations::request_hash};

pub mod library;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Edit {
    pub draft_id: Uuid,
    pub base_revision: i64,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_message_id: Option<Uuid>,
    pub operations: Vec<Operation>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Confirm {
    pub draft_id: Uuid,
    pub confirmed_revision: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftView {
    pub draft_id: Uuid,
    pub revision: i64,
    #[serde(flatten)]
    pub draft: Draft,
    executors: Vec<ExecutorConfig>,
    missing: Vec<String>,
    pub confirmation_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub instance_id: Option<Uuid>,
    pub proposal: Option<Value>,
    pub source_workflow_id: Option<Uuid>,
    pub source_revision: Option<i64>,
}

#[derive(FromRow)]
struct Record {
    id: Uuid,
    session_id: Uuid,
    project_id: Uuid,
    workspace_id: Uuid,
    revision: i64,
    draft_json: Json<Draft>,
    material_hashes: Json<BTreeMap<String, String>>,
    confirmation_id: Option<Uuid>,
    run_id: Option<Uuid>,
    instance_id: Option<Uuid>,
    main_agent_config_json: Option<Json<ExecutorConfig>>,
    source_message_id: Option<Uuid>,
    proposal_json: Option<Json<Value>>,
    source_workflow_id: Option<Uuid>,
    source_revision: Option<i64>,
}

fn executors() -> Vec<ExecutorConfig> {
    let mut options = Vec::new();
    for (executor, profile) in ExecutorConfigs::get_cached().executors {
        if DirectProvider::from_base_agent(executor).is_none() {
            continue;
        }
        for variant in profile.configurations.into_keys() {
            options.push(ExecutorConfig {
                variant: (variant != "DEFAULT").then_some(variant),
                ..ExecutorConfig::new(executor)
            });
        }
    }
    options.sort_by_key(ToString::to_string);
    options
}

fn validate_executors(draft: &Draft) -> Result<(), ApiError> {
    let options = executors();
    for node in &draft.nodes {
        if let Some(executor) = &node.executor
            && !options.iter().any(|config| json!(config) == *executor)
        {
            return Err(ApiError::BadRequest(format!(
                "Select a configured executor for {}",
                node.name
            )));
        }
    }
    Ok(())
}

impl Record {
    fn check(&self, draft_id: Uuid, revision: i64) -> Result<(), ApiError> {
        if self.id != draft_id || self.revision != revision {
            return Err(ApiError::Conflict(format!(
                "Draft changed to revision {}. Reload the draft and compare the changed fields before editing or confirming.",
                self.revision
            )));
        }
        Ok(())
    }

    fn view(self) -> DraftView {
        let mut missing = self.draft_json.missing();
        if self.main_agent_config_json.is_none() {
            missing.push("Send a message in this conversation to select the main agent".into());
        }
        DraftView {
            draft_id: self.id,
            revision: self.revision,
            draft: self.draft_json.0,
            executors: executors(),
            missing,
            confirmation_id: self.confirmation_id,
            run_id: self.run_id,
            instance_id: self.instance_id,
            proposal: self.proposal_json.map(|data| data.0),
            source_workflow_id: self.source_workflow_id,
            source_revision: self.source_revision,
        }
    }
}

async fn find(conn: &mut SqliteConnection, session: Uuid) -> Result<Option<Record>, ApiError> {
    Ok(sqlx::query_as(
        "SELECT d.* FROM workflow_drafts d
         JOIN sessions s ON s.id=d.session_id AND s.workspace_id=d.workspace_id
         JOIN session_project_memberships m ON m.session_id=s.id AND m.project_id=d.project_id
         WHERE d.session_id=? AND d.archived_at IS NULL",
    )
    .bind(session)
    .fetch_optional(conn)
    .await?)
}

async fn require(conn: &mut SqliteConnection, session: Uuid) -> Result<Record, ApiError> {
    find(conn, session).await?.ok_or_else(|| {
        ApiError::Conflict("Read the workflow draft in this conversation first".into())
    })
}

pub async fn read(pool: &SqlitePool, session: Uuid) -> Result<Option<DraftView>, ApiError> {
    let mut conn = pool.acquire().await?;
    Ok(find(&mut conn, session).await?.map(Record::view))
}

pub(crate) async fn ensure_reusable(pool: &SqlitePool, workflow_id: Uuid) -> Result<(), ApiError> {
    let private: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflows WHERE id=? AND conversation_private=1)",
    )
    .bind(workflow_id)
    .fetch_one(pool)
    .await?;
    if private {
        return Err(ApiError::Conflict(
            "Save this conversation's workflow as a template before using it in another session"
                .into(),
        ));
    }
    Ok(())
}

pub async fn open(pool: &SqlitePool, session: Uuid) -> Result<DraftView, ApiError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let record = open_in(&mut tx, session).await?;
    tx.commit().await?;
    Ok(record.view())
}

async fn open_in(conn: &mut SqliteConnection, session: Uuid) -> Result<Record, ApiError> {
    let eligible: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_composable_sessions WHERE session_id=?)",
    )
    .bind(session)
    .fetch_one(&mut *conn)
    .await?;
    if !eligible {
        return Err(ApiError::Conflict(
            "Choose a project conversation that is not already part of another workflow".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO workflow_drafts(id,session_id,project_id,workspace_id,draft_json)
         SELECT ?,s.id,m.project_id,s.workspace_id,? FROM sessions s
         JOIN session_project_memberships m ON m.session_id=s.id
         WHERE s.id=? ON CONFLICT(session_id) WHERE archived_at IS NULL DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(Json(Draft::default()))
    .bind(session)
    .execute(&mut *conn)
    .await?;
    require(conn, session).await
}

async fn material_hashes(
    conn: &mut SqliteConnection,
    workspace: Uuid,
    draft: &Draft,
) -> Result<BTreeMap<String, String>, ApiError> {
    let mut hashes = BTreeMap::new();
    let paths: BTreeSet<String> = draft
        .nodes
        .iter()
        .flat_map(|node| node.materials.iter().cloned())
        .collect();
    if paths.is_empty() {
        return Ok(hashes);
    }
    let root = workflow_control_root_in(conn, workspace).await?;
    let mut bytes = vec![0; 65536];
    for relative in paths {
        let file = management::checked_workflow_file(&root, &relative).await?;
        let mut source = tokio::fs::File::open(file).await?;
        let mut digest = sha2::Sha256::default();
        loop {
            let count = source.read(&mut bytes).await?;
            if count == 0 {
                break;
            }
            digest.update(&bytes[..count]);
        }
        hashes.insert(relative, format!("{:x}", digest.finalize()));
    }
    Ok(hashes)
}

async fn draft_message(
    conn: &mut SqliteConnection,
    caller: &WorkflowManagementCaller,
) -> Result<Uuid, ApiError> {
    let WorkflowManagementCaller::MainSession {
        session_id,
        agent_run_id: Some(run),
        turn_id: Some(turn),
        token_hash: Some(hash),
    } = caller
    else {
        return Err(ApiError::Unauthorized);
    };
    sqlx::query_scalar(
        "SELECT d.message_id FROM workflow_draft_launches d
         JOIN sessions s ON s.id=d.session_id AND s.workspace_id=d.workspace_id
         JOIN session_project_memberships m ON m.session_id=s.id AND m.project_id=d.project_id
         JOIN agent_runs r ON r.id=d.agent_run_id AND r.session_id=d.session_id AND r.workspace_id=d.workspace_id
         JOIN agent_turns t ON t.id=d.turn_id AND t.agent_run_id=r.id
         JOIN agent_run_attempts a ON a.id=d.run_attempt_id AND a.agent_run_id=r.id AND a.turn_id=t.id
         WHERE d.session_id=? AND d.agent_run_id=? AND d.turn_id=? AND d.token_hash=?
           AND json_extract(t.input_message,'$.role')='user' AND t.intent <> 'review'
           AND r.status NOT IN ('succeeded','failed','cancelled','crashed','audit_failed')
           AND a.status NOT IN ('succeeded','failed','cancelled','crashed','audit_failed')",
    ).bind(session_id).bind(run).bind(turn).bind(hash).fetch_optional(conn).await?.ok_or(ApiError::Unauthorized)
}

pub async fn edit(
    pool: &SqlitePool,
    session: Uuid,
    request: Edit,
    agent: Option<&WorkflowManagementCaller>,
) -> Result<DraftView, ApiError> {
    management::validate_request_id(&request.request_id)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let message = match agent {
        Some(caller @ WorkflowManagementCaller::MainSession { session_id, .. })
            if *session_id == session =>
        {
            Some(draft_message(&mut tx, caller).await?)
        }
        Some(_) => return Err(ApiError::Unauthorized),
        None => None,
    };
    if request.source_message_id.is_some() && request.source_message_id != message {
        return Err(ApiError::BadRequest(
            "The edit must reference the current user message".into(),
        ));
    }
    let mut record = require(&mut tx, session).await?;
    let human = agent.is_none();
    let hash = request_hash(&(&request, human))?;
    let previous: Option<(String,i64,Json<Draft>)> = sqlx::query_as(
        "SELECT request_hash,revision,draft_json FROM workflow_draft_edits WHERE draft_id=? AND request_id=?"
    ).bind(record.id).bind(&request.request_id).fetch_optional(&mut *tx).await?;
    if let Some((old_hash, revision, draft)) = previous {
        if old_hash != hash {
            return Err(ApiError::Conflict(
                "IDEMPOTENCY_CONFLICT: edit request changed".into(),
            ));
        }
        record.revision = revision;
        record.draft_json = draft;
        tx.commit().await?;
        return Ok(record.view());
    }
    record.check(request.draft_id, request.base_revision)?;
    if record.confirmation_id.is_some() {
        return Err(ApiError::Conflict(
            "This version has already been confirmed".into(),
        ));
    }
    let next = record
        .draft_json
        .apply(&request.operations, human)
        .map_err(ApiError::BadRequest)?;
    validate_executors(&next)?;
    let hashes = material_hashes(&mut tx, record.workspace_id, &next).await?;
    let revision = record.revision + 1;
    if !human {
        record.main_agent_config_json = Some(
            sqlx::query_scalar(
                "SELECT l.main_agent_config_json FROM workflow_draft_launches l
             JOIN workflow_composable_sessions s ON s.session_id=l.session_id
             WHERE l.session_id=?",
            )
            .bind(session)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(ApiError::Unauthorized)?,
        );
    }
    sqlx::query("UPDATE workflow_drafts SET draft_json=?,revision=?,proposal_json=NULL,source_message_id=COALESCE(?,source_message_id),material_hashes=?,main_agent_config_json=?,updated_at=datetime('now','subsec') WHERE id=?")
        .bind(Json(&next)).bind(revision).bind(message).bind(Json(hashes)).bind(&record.main_agent_config_json).bind(record.id)
        .execute(&mut *tx).await?;
    sqlx::query("INSERT INTO workflow_draft_edits(draft_id,request_id,request_hash,revision,human,source_message_id,draft_json) VALUES(?,?,?,?,?,?,?)")
        .bind(record.id).bind(&request.request_id).bind(hash).bind(revision).bind(human).bind(message).bind(Json(&next)).execute(&mut *tx).await?;
    tx.commit().await?;
    record.revision = revision;
    record.proposal_json = None;
    record.draft_json = Json(next);
    Ok(record.view())
}

fn graph_json(record: &Record) -> Result<String, ApiError> {
    validate_executors(&record.draft_json)?;
    let graph = record.draft_json.graph().map_err(ApiError::BadRequest)?;
    serde_json::to_string(&graph).map_err(|_| ApiError::BadRequest("Invalid draft graph".into()))
}

async fn check_files(conn: &mut SqliteConnection, record: &Record) -> Result<(), ApiError> {
    if material_hashes(conn, record.workspace_id, &record.draft_json).await?
        != record.material_hashes.0
    {
        return Err(ApiError::Conflict("Input files changed. Review their contents and update the draft before confirming again".into()));
    }
    Ok(())
}

pub async fn save_template(
    pool: &SqlitePool,
    session: Uuid,
    request: Confirm,
    name: &str,
) -> Result<Uuid, ApiError> {
    library::publish(
        pool,
        session,
        request,
        library::Proposal {
            name: name.to_owned(),
            ..Default::default()
        },
        false,
    )
    .await
}

pub async fn bind(pool: &SqlitePool, session: Uuid, request: &Confirm) -> Result<Uuid, ApiError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let record = require(&mut tx, session).await?;
    record.check(request.draft_id, request.confirmed_revision)?;
    if let Some(id) = record.confirmation_id {
        tx.commit().await?;
        return Ok(id);
    }
    let config = record.main_agent_config_json.as_ref().ok_or_else(|| {
        ApiError::BadRequest(
            "Send the requirements in the project conversation before confirmation".into(),
        )
    })?;
    let eligible: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_composable_sessions WHERE session_id=?)",
    )
    .bind(session)
    .fetch_one(&mut *tx)
    .await?;
    if !eligible {
        return Err(ApiError::Conflict(
            "INSTANCE_BINDING_CONFLICT: This conversation already manages another workflow".into(),
        ));
    }
    config
        .validate_provider_options()
        .map_err(ApiError::BadRequest)?;
    let graph = graph_json(&record)?;
    library::check_origin(&mut tx, &record).await?;
    check_files(&mut tx, &record).await?;
    let id = Uuid::new_v4();
    let name: String = record.draft_json.goal.chars().take(100).collect();
    let prompt = format!(
        "Manage the confirmed workflow in this conversation. Confirmed goal: {}",
        record.draft_json.goal
    );
    sqlx::query("INSERT INTO workflows(id,source,project_id,name,graph_json,main_agent_config_json,main_agent_prompt,conversation_private) VALUES(?,'project',?,?,?,?,?,1)")
        .bind(id).bind(record.project_id).bind(name).bind(graph).bind(config).bind(&prompt).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO workflow_main_session_bindings(session_id,workflow_id,main_agent_config_json,main_agent_prompt,source_message_id) VALUES(?,?,?,?,?)")
        .bind(session).bind(id).bind(config).bind(prompt).bind(record.source_message_id)
        .execute(&mut *tx).await?;
    sqlx::query("UPDATE workflow_drafts SET confirmation_id=? WHERE id=?")
        .bind(id)
        .bind(record.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

pub async fn cancel(
    pool: &SqlitePool,
    session: Uuid,
    confirmation: Uuid,
) -> Result<DraftView, ApiError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let mut record = require(&mut tx, session).await?;
    if record.confirmation_id != Some(confirmation) || record.run_id.is_some() {
        return Err(ApiError::Conflict(
            "Only a pending confirmation can be cancelled".into(),
        ));
    }
    let removed = sqlx::query(
        "DELETE FROM workflow_main_session_bindings WHERE session_id=? AND workflow_id=?
         AND NOT EXISTS(SELECT 1 FROM workflow_attempts WHERE main_session_id=?)",
    )
    .bind(session)
    .bind(confirmation)
    .bind(session)
    .execute(&mut *tx)
    .await?;
    if removed.rows_affected() != 1 {
        return Err(ApiError::Conflict(
            "The workflow was already accepted or the binding changed".into(),
        ));
    }
    sqlx::query("DELETE FROM workflow_draft_launches WHERE session_id=?")
        .bind(session)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE workflow_drafts SET confirmation_id=NULL,revision=revision+1 WHERE id=?")
        .bind(record.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM workflows WHERE id=?")
        .bind(confirmation)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    record.confirmation_id = None;
    record.revision += 1;
    Ok(record.view())
}

fn submission(confirmation: Uuid, goal: &str) -> WorkflowSubmission {
    WorkflowSubmission {
        request_id: format!("composition:{confirmation}"),
        action: WorkflowSubmissionAction::Start,
        input_text: Some(goal.to_owned()),
        instruction_path: None,
        material_paths: Vec::new(),
        source_run_id: None,
        source_node_execution_id: None,
        scope: Default::default(),
        active_policy: None,
        source_message_id: None,
        delivery_intent: None,
        source_batch_id: None,
    }
}

pub async fn confirm(
    pool: &SqlitePool,
    session: Uuid,
    request: Confirm,
) -> Result<DraftView, ApiError> {
    let confirmation = bind(pool, session, &request).await?;
    let record = require(&mut *pool.acquire().await?, session).await?;
    if record.confirmation_id != Some(confirmation) {
        return Err(ApiError::Conflict("Confirmation was cancelled".into()));
    }
    if record.run_id.is_some() {
        return Ok(record.view());
    }
    let caller = WorkflowManagementCaller::MainSession {
        session_id: session,
        agent_run_id: None,
        turn_id: None,
        token_hash: None,
    };
    management::submit_workflow(
        pool,
        &caller,
        submission(confirmation, &record.draft_json.goal),
        None,
        "main_agent",
    )
    .await?;
    Ok(require(&mut *pool.acquire().await?, session).await?.view())
}

pub(super) async fn accept_in(
    conn: &mut SqliteConnection,
    session: Uuid,
    publication: Uuid,
    request: &WorkflowSubmission,
    graph: &str,
    run: Uuid,
    instance: Uuid,
) -> Result<Option<Uuid>, ApiError> {
    let Some(record) = find(conn, session).await? else {
        if request.request_id.starts_with("composition:") {
            return Err(ApiError::Conflict(
                "The confirmed draft is no longer available".into(),
            ));
        }
        return Ok(None);
    };
    if record.confirmation_id.is_none() && !request.request_id.starts_with("composition:") {
        return Ok(None);
    }
    if record.confirmation_id != Some(publication)
        || record.run_id.is_some()
        || request_hash(request)?
            != request_hash(&submission(publication, &record.draft_json.goal))?
        || graph_json(&record)? != graph
    {
        return Err(ApiError::Conflict(
            "The submission does not match the confirmed draft".into(),
        ));
    }
    check_files(conn, &record).await?;
    library::check_origin(conn, &record).await?;
    sqlx::query("UPDATE workflow_drafts SET run_id=?,instance_id=? WHERE id=?")
        .bind(run)
        .bind(instance)
        .bind(record.id)
        .execute(conn)
        .await?;
    Ok(record.source_message_id)
}

pub async fn mcp(
    pool: &SqlitePool,
    caller: &WorkflowManagementCaller,
    tool: &str,
    params: &Value,
) -> Result<Option<Value>, ApiError> {
    let WorkflowManagementCaller::MainSession { session_id, .. } = caller else {
        return Ok(None);
    };
    let parse = |error: serde_json::Error| ApiError::BadRequest(error.to_string());
    if matches!(
        tool,
        "listWorkflows" | "getWorkflow" | "saveWorkflow" | "prepareWorkflow"
    ) {
        return library::mcp(pool, caller, *session_id, tool, params)
            .await
            .map(Some);
    }
    if tool == "composeWorkflow" {
        let request = serde_json::from_value(params.clone()).map_err(parse)?;
        return Ok(Some(json!(
            edit(pool, *session_id, request, Some(caller)).await?
        )));
    }
    if !matches!(
        tool,
        "workflow_context" | "getWorkflowDraft" | "bindWorkflowSession"
    ) {
        return Ok(None);
    }
    if tool == "getWorkflowDraft" {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Get {
            draft_id: Option<Uuid>,
            new_after_run_id: Option<Uuid>,
        }
        let get: Get = serde_json::from_value(params.clone()).map_err(parse)?;
        let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
        draft_message(&mut tx, caller).await?;
        if let Some(run) = get.new_after_run_id {
            library::archive_run(&mut tx, *session_id, run).await?;
        }
        let record = match find(&mut tx, *session_id).await? {
            Some(record) => record,
            None => open_in(&mut tx, *session_id).await?,
        };
        if get.draft_id.is_some_and(|id| id != record.id) {
            return Err(ApiError::Unauthorized);
        }
        let mut result = json!(record.view());
        if let Some(run) = sqlx::query_scalar::<_, Uuid>(
            "SELECT run_id FROM finished_session_workflows WHERE session_id=?",
        )
        .bind(session_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            result["finishedRunId"] = json!(run);
        }
        tx.commit().await?;
        return Ok(Some(result));
    }
    let mut conn = pool.acquire().await?;
    match draft_message(&mut conn, caller).await {
        Err(ApiError::Unauthorized) if tool == "workflow_context" => return Ok(None),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    let value = match tool {
        "workflow_context" if params == &json!({}) => json!({"mode":"draft"}),
        "bindWorkflowSession" => {
            let record = require(&mut conn, *session_id).await?;
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct Binding {
                draft_id: Uuid,
                confirmed_revision: i64,
                confirmation_id: Uuid,
            }
            let binding: Binding = serde_json::from_value(params.clone()).map_err(parse)?;
            record.check(binding.draft_id, binding.confirmed_revision)?;
            if record.confirmation_id != Some(binding.confirmation_id) {
                return Err(ApiError::Conflict(
                    "The user must confirm this version on the canvas first".into(),
                ));
            }
            json!({"workflowId":binding.confirmation_id,"mainSessionId":record.session_id,"confirmedRevision":record.revision,"runId":record.run_id})
        }
        _ => return Err(ApiError::BadRequest("Invalid draft context request".into())),
    };
    Ok(Some(value))
}
