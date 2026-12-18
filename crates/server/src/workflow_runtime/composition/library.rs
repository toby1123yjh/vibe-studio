use workflow::{
    WorkflowEdgeKind, WorkflowGraph, WorkflowNodeKind,
    composition::{DraftEdge, DraftNode},
};

use super::*;

#[derive(Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Proposal {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub parameters: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Suggest {
    draft_id: Uuid,
    base_revision: i64,
    proposal: Proposal,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Prepare {
    draft_id: Uuid,
    base_revision: i64,
    request_id: String,
    workflow_id: Uuid,
    revision: i64,
    goal: String,
    parameters: BTreeMap<String, String>,
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
struct Definition {
    id: Uuid,
    name: String,
    description: Option<String>,
    revision: i64,
    #[serde(skip)]
    graph_json: Json<WorkflowGraph>,
    #[serde(skip)]
    session_recipe: Option<Json<Draft>>,
}

fn invalid(message: &str) -> ApiError {
    ApiError::BadRequest(message.to_owned())
}

fn map_text(draft: &mut Draft, mut replace: impl FnMut(&str) -> String) {
    draft.goal = replace(&draft.goal);
    for node in &mut draft.nodes {
        node.name = replace(&node.name);
        node.prompt = replace(&node.prompt);
        for text in node.checks.iter_mut().chain(node.materials.iter_mut()) {
            *text = replace(text);
        }
    }
}

fn parameter(name: &str) -> String {
    format!("{{{{param:{name}}}}}")
}

fn substitute_samples(
    mut text: &str,
    parameters: &BTreeMap<String, String>,
    found: &mut BTreeSet<String>,
) -> String {
    let mut output = String::new();
    while !text.is_empty() {
        if text.starts_with("{{") {
            let end = text.find("}}").map_or(text.len(), |index| index + 2);
            output.push_str(&text[..end]);
            text = &text[end..];
        } else if let Some((key, value)) = parameters
            .iter()
            .find(|(_, value)| text.starts_with(value.as_str()))
        {
            found.insert(key.clone());
            output.push_str(&parameter(key));
            text = &text[value.len()..];
        } else {
            let next = text.chars().next().unwrap();
            output.push(next);
            text = &text[next.len_utf8()..];
        }
    }
    output
}

fn recipe(record: &Record, proposal: &Proposal) -> Result<Draft, ApiError> {
    if proposal.name.trim().is_empty() || proposal.parameters.len() > 32 {
        return Err(invalid("Provide a workflow name and at most 32 parameters"));
    }
    let mut draft = record.draft_json.0.clone();
    draft.manual_requirements.clear();
    let mut samples = Vec::<&str>::new();
    for (key, value) in &proposal.parameters {
        if key.is_empty()
            || key.len() > 100
            || !key
                .chars()
                .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-'))
            || value.trim().is_empty()
            || value.contains(['{', '}'])
            || samples
                .iter()
                .any(|other| other.contains(value) || value.contains(other))
        {
            return Err(invalid(
                "Use unique parameter names and non-overlapping, nonempty source text",
            ));
        }
        samples.push(value);
    }
    if !parameter_names(&draft).is_empty() {
        return Err(invalid("Resolve existing parameter markers before saving"));
    }
    let mut found = BTreeSet::new();
    map_text(&mut draft, |text| {
        substitute_samples(text, &proposal.parameters, &mut found)
    });
    if found.len() != proposal.parameters.len() {
        return Err(invalid(
            "Parameter source text does not occur outside template markers in this draft",
        ));
    }
    Ok(draft)
}

fn parameter_names(draft: &Draft) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    map_text(&mut draft.clone(), |text| {
        for tail in text.split("{{param:").skip(1) {
            if let Some((key, _)) = tail.split_once("}}") {
                names.insert(key.to_owned());
            }
        }
        String::new()
    });
    names
}

fn apply_inputs(draft: &mut Draft, values: &BTreeMap<String, String>) -> Result<(), ApiError> {
    if parameter_names(draft) != values.keys().cloned().collect()
        || values
            .values()
            .any(|value| value.trim().is_empty() || value.contains("{{"))
    {
        return Err(invalid(
            "Provide an exact nonempty value for every workflow parameter",
        ));
    }
    map_text(draft, |text| {
        values.iter().fold(text.to_owned(), |output, (key, value)| {
            output.replace(&parameter(key), value)
        })
    });
    Ok(())
}

fn input_marker(key: &str) -> String {
    format!("[{key}: {{{{input}}}}]")
}

fn standalone(draft: &Draft) -> Result<WorkflowGraph, ApiError> {
    let mut copy = draft.clone();
    let names = parameter_names(&copy);
    for node in &mut copy.nodes {
        let mut static_files = Vec::new();
        for file in node.materials.drain(..) {
            if file.contains("{{param:") {
                node.prompt.push_str(&format!("\nInput file: {file}"));
            } else {
                static_files.push(file);
            }
        }
        node.materials = static_files;
    }
    map_text(&mut copy, |text| {
        names.iter().fold(text.to_owned(), |output, key| {
            output.replace(&parameter(key), &input_marker(key))
        })
    });
    copy.graph().map_err(ApiError::BadRequest)
}

pub async fn publish(
    pool: &SqlitePool,
    session: Uuid,
    version: Confirm,
    proposal: Proposal,
    callable: bool,
) -> Result<Uuid, ApiError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let record:Record=sqlx::query_as("SELECT d.* FROM workflow_drafts d JOIN session_project_memberships m ON m.session_id=d.session_id AND m.project_id=d.project_id WHERE d.session_id=? AND d.id=? AND (d.archived_at IS NULL OR d.run_id IS NOT NULL)")
        .bind(session).bind(version.draft_id).fetch_optional(&mut *tx).await?.ok_or(ApiError::Unauthorized)?;
    record.check(version.draft_id, version.confirmed_revision)?;
    graph_json(&record)?;
    let draft = recipe(&record, &proposal)?;
    let graph = standalone(&draft)?;
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO workflows(id,source,project_id,name,description,graph_json,main_agent_config_json,session_recipe,session_callable) VALUES(?,'project',?,?,?,?,?,?,?)")
        .bind(id).bind(record.project_id).bind(proposal.name.trim()).bind(proposal.description.trim())
        .bind(Json(graph)).bind(record.main_agent_config_json).bind(Json(draft)).bind(callable).execute(&mut *tx).await?;
    sqlx::query("UPDATE workflow_drafts SET proposal_json=NULL WHERE id=?")
        .bind(record.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

impl Definition {
    fn draft(&self) -> Result<Draft, ApiError> {
        let graph = &self.graph_json.0;
        let original = self.session_recipe.as_deref();
        let names = original.map(parameter_names).unwrap_or_default();
        let projected = original.map(standalone).transpose()?;
        let restore = |text: &str| {
            names.iter().fold(text.to_owned(), |output, key| {
                output.replace(&input_marker(key), &parameter(key))
            })
        };
        let mut draft = Draft {
            goal: original.map_or_else(|| self.name.clone(), |recipe| recipe.goal.clone()),
            ..Default::default()
        };
        let mut ids = BTreeMap::new();
        for node in &graph.nodes {
            let id = match node.kind {
                WorkflowNodeKind::Start => "Start",
                WorkflowNodeKind::End => "End",
                WorkflowNodeKind::Agent
                    if node.data.session_id.is_none()
                        && node.data.role_template_id.is_none()
                        && node.data.output_capture.is_none()
                        && node.data.include_workflow_context != Some(false) =>
                {
                    let id = &node.id;
                    let mut work = DraftNode {
                        id: id.clone(),
                        name: restore(node.data.display_name.as_deref().unwrap_or(id)),
                        prompt: restore(node.data.prompt_template.as_deref().unwrap_or_default()),
                        executor: node.data.executor_config.clone(),
                        manual: false,
                        materials: vec![],
                        checks: vec![],
                    };
                    if let Some(prior) = original
                        .and_then(|recipe| recipe.nodes.iter().find(|prior| prior.id == *id))
                    {
                        work.manual = prior.manual;
                        work.materials.clone_from(&prior.materials);
                        work.checks.clone_from(&prior.checks);
                        let rendered = projected
                            .as_ref()
                            .and_then(|graph| graph.nodes.iter().find(|item| item.id == *id))
                            .and_then(|item| item.data.prompt_template.as_deref())
                            .ok_or_else(|| invalid("Missing saved workflow node"))?;
                        let restored = restore(rendered);
                        let suffix = restored.strip_prefix(&prior.prompt).ok_or_else(|| {
                            invalid("Ambiguous parameter marker in the saved prompt")
                        })?;
                        if !suffix.is_empty() {
                            let start=work.prompt.rfind(suffix).ok_or_else(||invalid("The generated input files or checks changed. Edit these in a conversation and save a new workflow"))?;
                            work.prompt.replace_range(start..start + suffix.len(), "");
                        }
                    }
                    draft.nodes.push(work);
                    id.as_str()
                }
                _ => {
                    return Err(invalid(
                        "This canvas requires runtime nodes not supported by the conversation editor",
                    ));
                }
            };
            ids.insert(&node.id, id.to_string());
        }
        for edge in &graph.edges {
            if edge.kind != WorkflowEdgeKind::Default {
                return Err(invalid("This edge requires the full workflow editor"));
            }
            let endpoint =
                |key: &String| ids.get(key).cloned().ok_or_else(|| invalid("Invalid edge"));
            draft.edges.push(DraftEdge {
                source: endpoint(&edge.source)?,
                target: endpoint(&edge.target)?,
            });
        }
        standalone(&draft)?;
        validate_executors(&draft)?;
        Ok(draft)
    }
}

async fn definition(
    conn: &mut SqliteConnection,
    project: Uuid,
    id: Uuid,
) -> Result<Definition, ApiError> {
    sqlx::query_as("SELECT id,name,description,revision,graph_json,session_recipe FROM workflows w WHERE id=? AND project_id=? AND source='project' AND conversation_private=0 AND session_callable=1 AND NOT EXISTS(SELECT 1 FROM workflow_attempts a WHERE a.workflow_id=w.id)")
        .bind(id).bind(project).fetch_optional(conn).await?.ok_or_else(||ApiError::Conflict("Workflow unavailable in this project or session access disabled".into()))
}

pub(super) async fn check_origin(
    conn: &mut SqliteConnection,
    record: &Record,
) -> Result<(), ApiError> {
    if let Some(id) = record.source_workflow_id {
        let source = definition(conn, record.project_id, id).await?;
        if Some(source.revision) != record.source_revision {
            return Err(ApiError::Conflict(
                "The saved workflow changed. Prepare a new copy before confirming".into(),
            ));
        }
    }
    Ok(())
}

pub(super) async fn archive_run(
    conn: &mut SqliteConnection,
    session: Uuid,
    run: Uuid,
) -> Result<(), ApiError> {
    let (draft,instance,publication):(Uuid,Uuid,Uuid)=sqlx::query_as("SELECT draft_id,instance_id,confirmation_id FROM finished_session_workflows WHERE session_id=? AND run_id=?")
        .bind(session).bind(run).fetch_optional(&mut *conn).await?.ok_or_else(||ApiError::Conflict("The current workflow is still active or has changed".into()))?;
    let runs: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM workflow_runs WHERE attempt_id=?")
        .bind(instance)
        .fetch_all(&mut *conn)
        .await?;
    for id in runs {
        if !management::source_boundary_settled_in(conn, id).await? {
            return Err(ApiError::Conflict(
                "Waiting for workflow processes and handovers to finish".into(),
            ));
        }
    }
    sqlx::query("UPDATE workflow_drafts SET archived_at=datetime('now','subsec') WHERE id=?")
        .bind(draft)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE workflow_attempts SET main_session_id=NULL WHERE id=? AND main_session_id=?",
    )
    .bind(instance)
    .bind(session)
    .execute(&mut *conn)
    .await?;
    sqlx::query("DELETE FROM workflow_main_session_bindings WHERE session_id=? AND workflow_id=?")
        .bind(session)
        .bind(publication)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn archive(pool: &SqlitePool, session: Uuid, run: Uuid) -> Result<(), ApiError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    archive_run(&mut tx, session, run).await?;
    sqlx::query("DELETE FROM workflow_draft_launches WHERE session_id=?")
        .bind(session)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn discard(pool: &SqlitePool, session: Uuid, version: Confirm) -> Result<(), ApiError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let record = require(&mut tx, session).await?;
    record.check(version.draft_id, version.confirmed_revision)?;
    if record.confirmation_id.is_some() {
        return Err(ApiError::Conflict(
            "Cannot discard a confirmed workflow".into(),
        ));
    }
    sqlx::query("DELETE FROM workflow_drafts WHERE id=?")
        .bind(record.id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM workflow_draft_launches WHERE session_id=?")
        .bind(session)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    run_id: Uuid,
    project_id: Uuid,
    name: String,
    status: String,
    created_at: chrono::DateTime<chrono::Utc>,
    draft_id: Option<Uuid>,
    revision: Option<i64>,
}

pub async fn history(
    pool: &SqlitePool,
    session: Option<Uuid>,
    workflow: Option<Uuid>,
) -> Result<Vec<History>, ApiError> {
    Ok(sqlx::query_as("SELECT r.id AS run_id,t.project_id,t.title AS name,r.status,r.created_at,d.id AS draft_id,d.revision
        FROM workflow_runs r JOIN workflow_attempts a ON a.id=r.attempt_id JOIN tasks t ON t.id=a.task_id
        LEFT JOIN workflow_drafts d ON d.instance_id=a.id
        LEFT JOIN workflow_attempt_sources src ON src.attempt_id=a.id
        WHERE (d.session_id=?1 AND d.archived_at IS NOT NULL AND EXISTS(SELECT 1 FROM session_project_memberships m WHERE m.session_id=d.session_id AND m.project_id=d.project_id)) OR d.source_workflow_id=?2 OR (src.template_id=?2 AND d.id IS NULL)
        ORDER BY r.created_at DESC,r.id DESC").bind(session).bind(workflow).fetch_all(pool).await?)
}

pub async fn access(pool: &SqlitePool, id: Uuid, enabled: Option<bool>) -> Result<bool, ApiError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let current:bool=sqlx::query_scalar("SELECT session_callable FROM workflows w WHERE id=? AND source='project' AND conversation_private=0 AND NOT EXISTS (SELECT 1 FROM workflow_attempts a WHERE a.workflow_id=w.id)")
        .bind(id).fetch_optional(&mut *tx).await?.ok_or(ApiError::Unauthorized)?;
    if let Some(value) = enabled {
        sqlx::query("UPDATE workflows SET session_callable=? WHERE id=?")
            .bind(value)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        if value {
            let row:Definition=sqlx::query_as("SELECT id,name,description,revision,graph_json,session_recipe FROM workflows WHERE id=?").bind(id).fetch_one(&mut *tx).await?;
            row.draft()?;
        }
    }
    tx.commit().await?;
    Ok(enabled.unwrap_or(current))
}

pub(super) async fn mcp(
    pool: &SqlitePool,
    caller: &WorkflowManagementCaller,
    session: Uuid,
    tool: &str,
    params: &Value,
) -> Result<Value, ApiError> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let message = draft_message(&mut tx, caller).await?;
    let project: Uuid =
        sqlx::query_scalar("SELECT project_id FROM workflow_draft_launches WHERE session_id=?")
            .bind(session)
            .fetch_one(&mut *tx)
            .await?;
    let parse = |err: serde_json::Error| ApiError::BadRequest(err.to_string());
    let result = match tool {
        "listWorkflows" if params == &json!({}) => {
            let definitions:Vec<Definition>=sqlx::query_as("SELECT id,name,description,revision,graph_json,session_recipe FROM workflows w WHERE project_id=? AND source='project' AND conversation_private=0 AND session_callable=1 AND NOT EXISTS(SELECT 1 FROM workflow_attempts a WHERE a.workflow_id=w.id) ORDER BY name,id")
                .bind(project).fetch_all(&mut *tx).await?;
            json!({"workflows":definitions.iter().filter(|item|item.draft().is_ok()).collect::<Vec<_>>()})
        }
        "getWorkflow" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct Get {
                workflow_id: Uuid,
            }
            let get: Get = serde_json::from_value(params.clone()).map_err(parse)?;
            let workflow = definition(&mut tx, project, get.workflow_id).await?;
            let draft = workflow.draft()?;
            json!({"workflow":workflow,"draft":draft,"parameters":parameter_names(&draft)})
        }
        "saveWorkflow" => {
            let suggest: Suggest = serde_json::from_value(params.clone()).map_err(parse)?;
            let record = require(&mut tx, session).await?;
            record.check(suggest.draft_id, suggest.base_revision)?;
            let preview = recipe(&record, &suggest.proposal)?;
            standalone(&preview)?;
            sqlx::query("UPDATE workflow_drafts SET proposal_json=? WHERE id=?")
                .bind(Json(&suggest.proposal))
                .bind(record.id)
                .execute(&mut *tx)
                .await?;
            json!({"pendingUserConfirmation":true,"preview":preview})
        }
        "prepareWorkflow" => {
            let request: Prepare = serde_json::from_value(params.clone()).map_err(parse)?;
            let mut record = require(&mut tx, session).await?;
            management::validate_request_id(&request.request_id)?;
            let hash = request_hash(&("prepareWorkflow", &request))?;
            let old: Option<String> = sqlx::query_scalar(
                "SELECT request_hash FROM workflow_draft_edits WHERE draft_id=? AND request_id=?",
            )
            .bind(record.id)
            .bind(&request.request_id)
            .fetch_optional(&mut *tx)
            .await?;
            if let Some(previous) = old {
                if previous != hash {
                    return Err(ApiError::Conflict("IDEMPOTENCY_CONFLICT".into()));
                }
                return Ok(json!(record.view()));
            }
            record.check(request.draft_id, request.base_revision)?;
            if record.revision != 0
                || record.confirmation_id.is_some()
                || !record.draft_json.nodes.is_empty()
            {
                return Err(ApiError::Conflict(
                    "Cannot replace an existing draft or an active workflow".into(),
                ));
            }
            let workflow = definition(&mut tx, project, request.workflow_id).await?;
            if workflow.revision != request.revision {
                return Err(ApiError::Conflict("Workflow changed; read it again".into()));
            }
            let mut draft = workflow.draft()?;
            apply_inputs(&mut draft, &request.parameters)?;
            draft.goal = request.goal;
            validate_executors(&draft)?;
            draft.graph().map_err(ApiError::BadRequest)?;
            let hashes = material_hashes(&mut tx, record.workspace_id, &draft).await?;
            let config:Json<ExecutorConfig>=sqlx::query_scalar("SELECT l.main_agent_config_json FROM workflow_draft_launches l JOIN workflow_composable_sessions c ON c.session_id=l.session_id WHERE l.session_id=?")
                .bind(session).fetch_optional(&mut *tx).await?.ok_or(ApiError::Unauthorized)?;
            sqlx::query("UPDATE workflow_drafts SET draft_json=?,revision=1,source_message_id=?,main_agent_config_json=?,material_hashes=?,source_workflow_id=?,source_revision=? WHERE id=?")
                .bind(Json(&draft)).bind(message).bind(&config).bind(Json(hashes)).bind(workflow.id).bind(workflow.revision).bind(record.id).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO workflow_draft_edits(draft_id,request_id,request_hash,revision,human,source_message_id,draft_json) VALUES (?,?,?,1,0,?,?)")
                .bind(record.id).bind(request.request_id).bind(hash).bind(message).bind(Json(&draft)).execute(&mut *tx).await?;
            record = require(&mut tx, session).await?;
            json!(record.view())
        }
        _ => return Err(invalid("Invalid session workflow request")),
    };
    tx.commit().await?;
    Ok(result)
}
