//! Local management API and the authenticated, execution-scoped workflow MCP
//! bridge. Model input never supplies project/template/Session authority.
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use deployment::Deployment;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use ts_rs::TS;
use utils::response::ApiResponse;
use uuid::Uuid;

use crate::{
    DeploymentImpl,
    error::ApiError,
    workflow_runtime::{
        arena::{DeploymentWorkflowArenaCreator, DeploymentWorkflowArenaWinnerApplier},
        composition::{self, Confirm, DraftView, Edit, library},
        management::{
            self, AcceptedWorkflowSubmission, PrepareWorkflowMainSessionRequest,
            WorkflowContextView, WorkflowDispatchRequest, WorkflowInstanceView,
            WorkflowMainSessionView, WorkflowManagementCaller,
            WorkflowManagementInteractionRequest, WorkflowNotificationPage, WorkflowStopView,
            WorkflowSubmission,
        },
        runner::{DeploymentWorkflowAgentExecutor, DeploymentWorkflowRunCanceller},
        workspace::DeploymentWorkflowWorkspaceResolver,
    },
};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagementPageQuery {
    pub cursor: Option<i64>,
    pub limit: Option<u32>,
    pub run_id: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct StopWorkflowRequest {
    pub run_id: Uuid,
    pub request_id: String,
}

#[derive(Debug, Serialize, TS)]
pub struct WorkflowManagementError {
    pub code: String,
    pub message: String,
}

pub fn router() -> Router<DeploymentImpl> {
    Router::new()
        .nest(
            "/workflow-management/sessions/{session_id}/draft",
            Router::new()
                .route("/", get(read_draft))
                .route("/open", post(open_draft))
                .route("/edit", post(edit_draft))
                .route("/confirm", post(confirm_draft))
                .route("/cancel", post(cancel_draft))
                .route("/history", get(session_history))
                .route("/archive", post(archive_run))
                .route("/discard", post(discard_draft))
                .route("/template", post(save_template)),
        )
        .route(
            "/workflow-management/library/{workflow_id}",
            get(library_info).post(set_access),
        )
        .route("/workflow-management/prepare-main-session", post(prepare))
        .route(
            "/workflow-management/sessions/{session_id}/context",
            get(context),
        )
        .route(
            "/workflow-management/sessions/{session_id}/notifications",
            get(notifications),
        )
        .route(
            "/workflow-management/instances/{instance_id}",
            get(instance),
        )
        .route(
            "/workflow-management/instances/{instance_id}/submit",
            post(submit),
        )
        .route(
            "/workflow-management/instances/{instance_id}/dispatch",
            post(dispatch),
        )
        .route(
            "/workflow-management/instances/{instance_id}/stop",
            post(stop),
        )
        .route(
            "/workflow-management/instances/{instance_id}/respond",
            post(respond),
        )
        .route("/workflow-management/mcp/{tool}", post(mcp))
}

type DraftResponse = Result<Json<ApiResponse<DraftView>>, WorkflowManagementApiError>;

async fn read_draft(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
) -> Result<Json<ApiResponse<Option<DraftView>>>, WorkflowManagementApiError> {
    Ok(Json(ApiResponse::success(
        composition::read(&deployment.db().pool, session).await?,
    )))
}

async fn open_draft(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
) -> DraftResponse {
    deployment
        .agent_run_port()
        .validate_workflow_mcp_launch()
        .await
        .map_err(|error| ApiError::BadRequest(error.to_string()))?;
    Ok(Json(ApiResponse::success(
        composition::open(&deployment.db().pool, session).await?,
    )))
}

async fn edit_draft(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
    Json(request): Json<Edit>,
) -> DraftResponse {
    Ok(Json(ApiResponse::success(
        composition::edit(&deployment.db().pool, session, request, None).await?,
    )))
}

async fn confirm_draft(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
    Json(request): Json<Confirm>,
) -> DraftResponse {
    Ok(Json(ApiResponse::success(
        composition::confirm(&deployment.db().pool, session, request).await?,
    )))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CancelDraft {
    confirmation_id: Uuid,
}

async fn cancel_draft(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
    Json(request): Json<CancelDraft>,
) -> DraftResponse {
    Ok(Json(ApiResponse::success(
        composition::cancel(&deployment.db().pool, session, request.confirmation_id).await?,
    )))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SaveTemplate {
    draft_id: Uuid,
    confirmed_revision: i64,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    parameters: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    callable: bool,
}

async fn save_template(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
    Json(request): Json<SaveTemplate>,
) -> Result<Json<ApiResponse<Value>>, WorkflowManagementApiError> {
    let revision = Confirm {
        draft_id: request.draft_id,
        confirmed_revision: request.confirmed_revision,
    };
    let id = library::publish(
        &deployment.db().pool,
        session,
        revision,
        library::Proposal {
            name: request.name,
            description: request.description,
            parameters: request.parameters,
        },
        request.callable,
    )
    .await?;
    Ok(Json(ApiResponse::success(serde_json::json!({"id": id}))))
}

type LibraryResponse = Result<Json<ApiResponse<Value>>, WorkflowManagementApiError>;

async fn session_history(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
) -> LibraryResponse {
    let history = library::history(&deployment.db().pool, Some(session), None).await?;
    Ok(Json(ApiResponse::success(serde_json::json!(history))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ArchiveRun {
    run_id: Uuid,
}

async fn archive_run(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
    Json(request): Json<ArchiveRun>,
) -> LibraryResponse {
    library::archive(&deployment.db().pool, session, request.run_id).await?;
    Ok(Json(ApiResponse::success(
        serde_json::json!({"archived":true}),
    )))
}

async fn discard_draft(
    State(deployment): State<DeploymentImpl>,
    Path(session): Path<Uuid>,
    Json(request): Json<Confirm>,
) -> LibraryResponse {
    library::discard(&deployment.db().pool, session, request).await?;
    Ok(Json(ApiResponse::success(
        serde_json::json!({"discarded":true}),
    )))
}

async fn library_info(
    State(deployment): State<DeploymentImpl>,
    Path(id): Path<Uuid>,
) -> LibraryResponse {
    let pool = &deployment.db().pool;
    let callable = library::access(pool, id, None).await?;
    let history = library::history(pool, None, Some(id)).await?;
    Ok(Json(ApiResponse::success(
        serde_json::json!({"callable":callable,"history":history}),
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Access {
    callable: bool,
}

async fn set_access(
    State(deployment): State<DeploymentImpl>,
    Path(id): Path<Uuid>,
    Json(request): Json<Access>,
) -> LibraryResponse {
    let callable = library::access(&deployment.db().pool, id, Some(request.callable)).await?;
    Ok(Json(ApiResponse::success(
        serde_json::json!({"callable":callable}),
    )))
}

fn local_caller(instance_id: Uuid) -> WorkflowManagementCaller {
    WorkflowManagementCaller::Instance {
        instance_id,
        namespace: format!("page-instance:{instance_id}"),
        integration_id: None,
    }
}

async fn prepare(
    State(deployment): State<DeploymentImpl>,
    Json(request): Json<PrepareWorkflowMainSessionRequest>,
) -> Result<Json<ApiResponse<WorkflowMainSessionView>>, WorkflowManagementApiError> {
    let view = management::prepare_workflow_main_session(
        &deployment.db().pool,
        request,
        &DeploymentWorkflowWorkspaceResolver::new(deployment.clone()),
    )
    .await?;
    Ok(Json(ApiResponse::success(view)))
}
async fn context(
    State(deployment): State<DeploymentImpl>,
    Path(session_id): Path<Uuid>,
) -> Result<Json<ApiResponse<Option<WorkflowContextView>>>, WorkflowManagementApiError> {
    Ok(Json(ApiResponse::success(
        management::read_workflow_context(&deployment.db().pool, session_id).await?,
    )))
}
async fn notifications(
    State(deployment): State<DeploymentImpl>,
    Path(session_id): Path<Uuid>,
    Query(query): Query<ManagementPageQuery>,
) -> Result<Json<ApiResponse<WorkflowNotificationPage>>, WorkflowManagementApiError> {
    Ok(Json(ApiResponse::success(
        management::list_workflow_notifications(
            &deployment.db().pool,
            session_id,
            query.cursor.unwrap_or(0),
            query.limit.unwrap_or(50),
        )
        .await?,
    )))
}
async fn instance(
    State(deployment): State<DeploymentImpl>,
    Path(instance_id): Path<Uuid>,
    Query(query): Query<ManagementPageQuery>,
) -> Result<Json<ApiResponse<Option<WorkflowInstanceView>>>, WorkflowManagementApiError> {
    Ok(Json(ApiResponse::success(
        management::get_workflow_instance(
            &deployment.db().pool,
            &local_caller(instance_id),
            query.run_id,
            query.cursor,
            query.limit.unwrap_or(20),
        )
        .await?,
    )))
}
async fn submit(
    State(deployment): State<DeploymentImpl>,
    Path(instance_id): Path<Uuid>,
    Json(request): Json<WorkflowSubmission>,
) -> Result<(StatusCode, Json<ApiResponse<AcceptedWorkflowSubmission>>), WorkflowManagementApiError>
{
    let view = management::submit_workflow(
        &deployment.db().pool,
        &local_caller(instance_id),
        request,
        None,
        "manual",
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(ApiResponse::success(view))))
}
async fn dispatch(
    State(deployment): State<DeploymentImpl>,
    Path(instance_id): Path<Uuid>,
    Json(request): Json<WorkflowDispatchRequest>,
) -> Result<Json<ApiResponse<management::AcceptedWorkflowDispatch>>, WorkflowManagementApiError> {
    let view =
        management::dispatch_workflow(&deployment.db().pool, &local_caller(instance_id), request)
            .await?;
    Ok(Json(ApiResponse::success(view)))
}
async fn stop(
    State(deployment): State<DeploymentImpl>,
    Path(instance_id): Path<Uuid>,
    Json(request): Json<StopWorkflowRequest>,
) -> Result<Json<ApiResponse<WorkflowStopView>>, WorkflowManagementApiError> {
    let view = management::stop_workflow(
        &deployment.db().pool,
        &local_caller(instance_id),
        request.run_id,
        &request.request_id,
        &DeploymentWorkflowRunCanceller::new(deployment.clone()),
    )
    .await?;
    Ok(Json(ApiResponse::success(view)))
}
async fn respond(
    State(deployment): State<DeploymentImpl>,
    Path(instance_id): Path<Uuid>,
    Json(request): Json<WorkflowManagementInteractionRequest>,
) -> Result<
    Json<ApiResponse<crate::routes::workflows::WorkflowRunResponse>>,
    WorkflowManagementApiError,
> {
    let run = management::respond_to_workflow(
        &deployment.db().pool,
        &local_caller(instance_id),
        request,
        &DeploymentWorkflowAgentExecutor::new(deployment.clone()),
        &DeploymentWorkflowArenaCreator::new(deployment.clone()),
        &DeploymentWorkflowArenaWinnerApplier::new(deployment.clone()),
    )
    .await?;
    Ok(Json(ApiResponse::success(run)))
}

fn mcp_caller(headers: &HeaderMap) -> Result<WorkflowManagementCaller, ApiError> {
    let uuid_header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| Uuid::parse_str(value).ok())
            .ok_or(ApiError::Unauthorized)
    };
    let token = headers
        .get("Authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| !token.is_empty())
        .ok_or(ApiError::Unauthorized)?;
    Ok(WorkflowManagementCaller::MainSession {
        session_id: uuid_header("X-Workflow-Session-Id")?,
        agent_run_id: Some(uuid_header("X-Workflow-Agent-Run-Id")?),
        turn_id: Some(uuid_header("X-Workflow-Turn-Id")?),
        token_hash: Some(format!("{:x}", Sha256::digest(token.as_bytes()))),
    })
}

pub struct WorkflowManagementApiError(pub ApiError);
impl From<ApiError> for WorkflowManagementApiError {
    fn from(error: ApiError) -> Self {
        Self(error)
    }
}
impl IntoResponse for WorkflowManagementApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self.0 {
            ApiError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "workflow_context_unavailable",
                "Workflow launch authority is absent or no longer valid".into(),
            ),
            ApiError::Forbidden(message) => {
                (StatusCode::FORBIDDEN, "out_of_scope", message.clone())
            }
            ApiError::BadRequest(message) => {
                let code = if message.starts_with("INVALID_REWORK_SCOPE") {
                    "invalid_rework_scope"
                } else if message.starts_with("INVALID_RETRY_TARGET") {
                    "invalid_retry_target"
                } else if message.to_ascii_lowercase().contains("interaction") {
                    "interaction_conflict"
                } else {
                    "invalid_workflow_request"
                };
                (StatusCode::BAD_REQUEST, code, message.clone())
            }
            ApiError::Conflict(message) => {
                let code = if message.starts_with("IDEMPOTENCY_CONFLICT") {
                    "idempotency_conflict"
                } else if message.starts_with("STALE_EXECUTION_BASIS") {
                    "stale_execution_basis"
                } else if message.starts_with("REUSE_UNAVAILABLE") {
                    "reuse_unavailable"
                } else if message.starts_with("INVALID_RETRY_TARGET") {
                    "invalid_retry_target"
                } else if message.starts_with("INSTANCE_DEFINITION_LOCKED") {
                    "instance_definition_locked"
                } else if message.starts_with("INSTANCE_BINDING_CONFLICT") {
                    "instance_binding_conflict"
                } else if message.to_ascii_lowercase().contains("interaction") {
                    "interaction_conflict"
                } else if message.contains("Session")
                    && (message.contains("deleted")
                        || message.contains("unavailable")
                        || message.contains("binding"))
                {
                    "workflow_context_unavailable"
                } else {
                    "workflow_conflict"
                };
                (StatusCode::CONFLICT, code, message.clone())
            }
            _ => {
                tracing::warn!(error=%self.0,"Workflow MCP operation failed");
                (StatusCode::INTERNAL_SERVER_ERROR,"workflow_unavailable","Workflow service could not complete this operation; inspect the service log and retry with the same request_id".into())
            }
        };
        (
            status,
            Json(
                ApiResponse::<Value, WorkflowManagementError>::error_with_data(
                    WorkflowManagementError {
                        code: code.into(),
                        message,
                    },
                ),
            ),
        )
            .into_response()
    }
}

async fn mcp(
    State(deployment): State<DeploymentImpl>,
    Path(tool): Path<String>,
    headers: HeaderMap,
    Json(params): Json<Value>,
) -> Result<Json<ApiResponse<Value>>, WorkflowManagementApiError> {
    let caller = mcp_caller(&headers)?;
    let pool = &deployment.db().pool;
    if let Some(result) = composition::mcp(pool, &caller, &tool, &params).await? {
        return Ok(Json(ApiResponse::success(result)));
    }
    management::verify_management_caller(pool, &caller).await?;
    let parse =
        |value: Value| ApiError::BadRequest(format!("Invalid workflow tool parameters: {value}"));
    let encode = |value: Result<Value, serde_json::Error>| {
        value.map_err(|_| ApiError::Conflict("Workflow response could not be encoded".into()))
    };
    let result =
        match tool.as_str() {
            "workflow_context" => {
                if !params.as_object().is_some_and(|object| object.is_empty()) {
                    return Err(ApiError::BadRequest(
                        "workflow_context has no identity parameters".into(),
                    )
                    .into());
                }
                let WorkflowManagementCaller::MainSession { session_id, .. } = &caller else {
                    return Err(ApiError::Unauthorized.into());
                };
                encode(serde_json::to_value(
                    management::read_workflow_context(pool, *session_id).await?,
                ))?
            }
            "workflow_list" => {
                let query: ManagementPageQuery = serde_json::from_value(params)
                    .map_err(|error| parse(Value::String(error.to_string())))?;
                if query.run_id.is_some() {
                    return Err(ApiError::BadRequest(
                        "workflow_list does not accept a Run identity".into(),
                    )
                    .into());
                }
                encode(serde_json::to_value(
                    management::list_callable_workflows(
                        pool,
                        &caller,
                        query.cursor.unwrap_or(0),
                        query.limit.unwrap_or(20),
                    )
                    .await?,
                ))?
            }
            "workflow_get" => {
                let query: ManagementPageQuery = serde_json::from_value(params)
                    .map_err(|error| parse(Value::String(error.to_string())))?;
                encode(serde_json::to_value(
                    management::get_workflow_instance(
                        pool,
                        &caller,
                        query.run_id,
                        query.cursor,
                        query.limit.unwrap_or(20),
                    )
                    .await?,
                ))?
            }
            "workflow_submit" => {
                let request: WorkflowSubmission = serde_json::from_value(params)
                    .map_err(|error| parse(Value::String(error.to_string())))?;
                encode(serde_json::to_value(
                    management::submit_workflow(pool, &caller, request, None, "main_agent").await?,
                ))?
            }
            "workflow_dispatch" => {
                let request: WorkflowDispatchRequest = serde_json::from_value(params)
                    .map_err(|error| parse(Value::String(error.to_string())))?;
                encode(serde_json::to_value(
                    management::dispatch_workflow(pool, &caller, request).await?,
                ))?
            }
            "workflow_stop" => {
                let request: StopWorkflowRequest = serde_json::from_value(params)
                    .map_err(|error| parse(Value::String(error.to_string())))?;
                encode(serde_json::to_value(
                    management::stop_workflow(
                        pool,
                        &caller,
                        request.run_id,
                        &request.request_id,
                        &DeploymentWorkflowRunCanceller::new(deployment.clone()),
                    )
                    .await?,
                ))?
            }
            "workflow_respond" => {
                let request: WorkflowManagementInteractionRequest = serde_json::from_value(params)
                    .map_err(|error| parse(Value::String(error.to_string())))?;
                encode(serde_json::to_value(
                    management::respond_to_workflow(
                        pool,
                        &caller,
                        request,
                        &DeploymentWorkflowAgentExecutor::new(deployment.clone()),
                        &DeploymentWorkflowArenaCreator::new(deployment.clone()),
                        &DeploymentWorkflowArenaWinnerApplier::new(deployment.clone()),
                    )
                    .await?,
                ))?
            }
            _ => return Err(ApiError::BadRequest(
                "Unknown workflow tool; arbitrary Session dispatch is unavailable in workflow mode"
                    .into(),
            )
            .into()),
        };
    Ok(Json(ApiResponse::success(result)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn shared_page_and_mcp_errors_keep_contract_codes() {
        for (error, status, code) in [
            (
                ApiError::Unauthorized,
                StatusCode::UNAUTHORIZED,
                "workflow_context_unavailable",
            ),
            (
                ApiError::Conflict("STALE_EXECUTION_BASIS: source changed".into()),
                StatusCode::CONFLICT,
                "stale_execution_basis",
            ),
            (
                ApiError::Conflict("REUSE_UNAVAILABLE: no upstream result".into()),
                StatusCode::CONFLICT,
                "reuse_unavailable",
            ),
            (
                ApiError::BadRequest("INVALID_REWORK_SCOPE: unknown frozen Node".into()),
                StatusCode::BAD_REQUEST,
                "invalid_rework_scope",
            ),
            (
                ApiError::Conflict("INVALID_RETRY_TARGET: source is active".into()),
                StatusCode::CONFLICT,
                "invalid_retry_target",
            ),
            (
                ApiError::Conflict("INSTANCE_BINDING_CONFLICT: publication changed".into()),
                StatusCode::CONFLICT,
                "instance_binding_conflict",
            ),
            (
                ApiError::Conflict("INSTANCE_DEFINITION_LOCKED: accepted definition".into()),
                StatusCode::CONFLICT,
                "instance_definition_locked",
            ),
            (
                ApiError::Conflict("Workflow interaction is stale".into()),
                StatusCode::CONFLICT,
                "interaction_conflict",
            ),
            (
                ApiError::Conflict("IDEMPOTENCY_CONFLICT: changed payload".into()),
                StatusCode::CONFLICT,
                "idempotency_conflict",
            ),
        ] {
            let response = WorkflowManagementApiError(error).into_response();
            assert_eq!(response.status(), status);
            let bytes = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(body["error_data"]["code"], code);
            assert!(body["error_data"]["message"].is_string());
        }
    }
}
