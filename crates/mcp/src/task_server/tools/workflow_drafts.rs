use rmcp::{handler::server::wrapper::Parameters, schemars, tool, tool_router};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::{McpServer, ToolCallResult};

type Executor = Map<String, Value>;

fn non_null<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetWorkflowDraft {
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "Uuid")]
    draft_id: Option<Uuid>,
    #[serde(
        default,
        deserialize_with = "non_null",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(
        with = "Uuid",
        description = "Only for a new task: archive the finishedRunId returned by the last read and start a fresh draft. Omit draftId when doing this."
    )]
    new_after_run_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListWorkflows {}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GetWorkflow {
    workflow_id: Uuid,
}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PrepareWorkflow {
    draft_id: Uuid,
    base_revision: i64,
    request_id: String,
    workflow_id: Uuid,
    revision: i64,
    goal: String,
    parameters: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Proposal {
    name: String,
    description: String,
    #[schemars(
        description = "Map each reusable parameter name to its exact original text in this draft. Do not include credentials or overlapping values."
    )]
    parameters: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SaveWorkflow {
    draft_id: Uuid,
    base_revision: i64,
    proposal: Proposal,
}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ComposeWorkflow {
    draft_id: Uuid,
    base_revision: i64,
    #[schemars(description = "Reuse this ID only when retrying the exact same edit.")]
    request_id: String,
    operations: Vec<DraftOperation>,
}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum DraftOperation {
    SetGoal {
        text: String,
    },
    AddNode {
        node_id: String,
        name: String,
        prompt: String,
        #[serde(
            default,
            deserialize_with = "non_null",
            skip_serializing_if = "Option::is_none"
        )]
        #[schemars(with = "Executor")]
        executor: Option<Executor>,
        #[serde(
            default,
            deserialize_with = "non_null",
            skip_serializing_if = "Option::is_none"
        )]
        #[schemars(with = "Vec<String>")]
        materials: Option<Vec<String>>,
        #[serde(
            default,
            deserialize_with = "non_null",
            skip_serializing_if = "Option::is_none"
        )]
        #[schemars(with = "Vec<String>")]
        checks: Option<Vec<String>>,
    },
    SetExecutor {
        node_id: String,
        executor: Executor,
    },
    SetPrompt {
        node_id: String,
        prompt: String,
    },
    Connect {
        source: String,
        target: String,
    },
    Disconnect {
        source: String,
        target: String,
    },
    RemoveNode {
        node_id: String,
    },
    ReplaceInput {
        node_id: String,
        from_node: String,
        file: String,
    },
    AddCheck {
        node_id: String,
        case: String,
    },
}

#[derive(Debug, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BindWorkflowSession {
    draft_id: Uuid,
    confirmed_revision: i64,
    #[schemars(
        description = "Server-issued ID from the user's confirmation click. Never invent one."
    )]
    confirmation_id: Uuid,
}

#[tool_router(router = workflow_draft_tools_router, vis = "pub(crate)")]
impl McpServer {
    #[tool(
        name = "listWorkflows",
        description = "List reusable workflows enabled for conversations in this project. No execution."
    )]
    async fn list_workflows(
        &self,
        Parameters(request): Parameters<ListWorkflows>,
    ) -> ToolCallResult {
        self.workflow_tool("listWorkflows", &request).await
    }

    #[tool(
        name = "getWorkflow",
        description = "Read a listed workflow's revision, work nodes and required input parameter names."
    )]
    async fn get_workflow(&self, Parameters(request): Parameters<GetWorkflow>) -> ToolCallResult {
        self.workflow_tool("getWorkflow", &request).await
    }

    #[tool(
        name = "prepareWorkflow",
        description = "Copy a listed revision into this session's empty draft. Provide this task's goal, each parameter from getWorkflow (or {}), and a fresh requestId. The user must click to execute."
    )]
    async fn prepare_workflow(
        &self,
        Parameters(request): Parameters<PrepareWorkflow>,
    ) -> ToolCallResult {
        self.workflow_tool("prepareWorkflow", &request).await
    }

    #[tool(
        name = "saveWorkflow",
        description = "Propose saving this session's draft as a reusable project workflow. Extract task-specific inputs into parameters. Only a user click saves the definition, never this call."
    )]
    async fn save_workflow(&self, Parameters(request): Parameters<SaveWorkflow>) -> ToolCallResult {
        self.workflow_tool("saveWorkflow", &request).await
    }

    #[tool(
        name = "getWorkflowDraft",
        description = "Read this session's workflow draft, revision, user choices and executors. Omit draftId on first access. Use an exact object from executors when assigning a node."
    )]
    async fn get_workflow_draft(
        &self,
        Parameters(request): Parameters<GetWorkflowDraft>,
    ) -> ToolCallResult {
        self.workflow_tool("getWorkflowDraft", &request).await
    }

    #[tool(
        name = "composeWorkflow",
        description = "Edit the draft atomically at baseRevision without starting work. Start and End are implicit. Connect every work node on a path from Start to End. Copy executor objects from getWorkflowDraft.executors and preserve user choices. On revision conflict, reread the draft and use a new requestId for the revised edit."
    )]
    async fn compose_workflow(
        &self,
        Parameters(request): Parameters<ComposeWorkflow>,
    ) -> ToolCallResult {
        self.workflow_tool("composeWorkflow", &request).await
    }

    #[tool(
        name = "bindWorkflowSession",
        description = "Only read or retry a binding after the user clicks confirm. Use the exact draftId, confirmedRevision and confirmationId from that confirmation. The server binds and dispatches automatically. This tool cannot confirm for the user."
    )]
    async fn bind_workflow_session(
        &self,
        Parameters(request): Parameters<BindWorkflowSession>,
    ) -> ToolCallResult {
        self.workflow_tool("bindWorkflowSession", &request).await
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, sync::Arc};

    use executors::workflow_mcp::WorkflowMcpReadyReporter;
    use rmcp::ServerHandler;
    use serde_json::json;
    use tokio::{
        io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
        net::TcpListener,
    };

    use super::*;
    use crate::task_server::{WorkflowLaunchContext, tools::tests::install_rustls_provider};

    #[test]
    fn draft_schemas_expose_only_the_expected_arguments() {
        let router = McpServer::workflow_draft_tools_router();
        for (tool, fields) in [
            ("getWorkflowDraft", vec!["draftId", "newAfterRunId"]),
            ("listWorkflows", vec![]),
            ("getWorkflow", vec!["workflowId"]),
            (
                "prepareWorkflow",
                vec![
                    "draftId",
                    "baseRevision",
                    "requestId",
                    "workflowId",
                    "revision",
                    "goal",
                    "parameters",
                ],
            ),
            ("saveWorkflow", vec!["draftId", "baseRevision", "proposal"]),
            (
                "composeWorkflow",
                vec!["draftId", "baseRevision", "requestId", "operations"],
            ),
            (
                "bindWorkflowSession",
                vec!["draftId", "confirmedRevision", "confirmationId"],
            ),
        ] {
            let schema = &router.get(tool).unwrap().input_schema;
            let properties = schema.get("properties").and_then(Value::as_object);
            let expected = fields.into_iter().collect::<BTreeSet<_>>();
            assert_eq!(
                properties
                    .into_iter()
                    .flat_map(|fields| fields.keys())
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>(),
                expected
            );
            assert_eq!(schema["additionalProperties"], false);
            let required = schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|field| field.as_str().unwrap())
                .collect::<BTreeSet<_>>();
            if tool == "getWorkflowDraft" {
                assert!(required.is_empty());
            } else {
                assert_eq!(required, expected);
            }
        }
    }

    #[test]
    fn draft_operations_round_trip_without_adding_optional_fields() {
        let payload = json!({
            "draftId": Uuid::new_v4(), "baseRevision": 2, "requestId": "edit-03",
            "operations": [
                {"op":"setGoal","text":"Test refunds"},
                {"op":"addNode","nodeId":"A","name":"UI","prompt":"Add entry"},
                {"op":"addNode","nodeId":"B","name":"Test","prompt":"Verify",
                 "executor":{"profile":{"id":"test"}},"materials":["docs/api"],"checks":["full"]},
                {"op":"setExecutor","nodeId":"A","executor":{"id":"dev"}},
                {"op":"setPrompt","nodeId":"A","prompt":"Update UI"},
                {"op":"connect","source":"Start","target":"A"},
                {"op":"disconnect","source":"API","target":"A"},
                {"op":"replaceInput","nodeId":"A","fromNode":"API","file":"docs/api"},
                {"op":"removeNode","nodeId":"API"},
                {"op":"addCheck","nodeId":"B","case":"partial"},
                {"op":"connect","source":"B","target":"End"}
            ]
        });
        let request: ComposeWorkflow = serde_json::from_value(payload.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), payload);
    }

    #[test]
    fn operations_reject_unknown_tags_fields_and_wrong_types() {
        for operation in [
            json!({"op":"set_goal","text":"bad tag"}),
            json!({"op":"removeNode","node_id":"A"}),
            json!({"op":"connect","source":"Start","target":"A","sessionId":"other"}),
            json!({"op":"setExecutor","nodeId":"A","executor":"CODEX"}),
            json!({"op":"addNode","nodeId":"A","name":"A","prompt":"do","executor":null}),
            json!({"op":"addNode","nodeId":"A","name":"A","prompt":"do","checks":[1]}),
            json!({"op":"replaceInput","nodeId":"A","file":"docs/api"}),
            json!({"op":"addCheck","nodeId":"A","check":"full"}),
            json!({"op":"confirm"}),
        ] {
            assert!(
                serde_json::from_value::<DraftOperation>(operation.clone()).is_err(),
                "{operation}"
            );
        }
    }

    #[test]
    fn draft_requests_cannot_set_scope_message_or_confirmation_authority() {
        let draft = Uuid::new_v4();
        let get: GetWorkflowDraft = serde_json::from_value(json!({"draftId":draft})).unwrap();
        assert_eq!(get.draft_id, Some(draft));
        assert!(serde_json::from_value::<GetWorkflowDraft>(json!({"sessionId":draft})).is_err());
        assert!(
            serde_json::from_value::<ComposeWorkflow>(json!({
                "draftId":draft, "baseRevision":1, "requestId":"edit", "operations":[],
                "sourceMessageId":Uuid::new_v4()
            }))
            .is_err()
        );
        let binding =
            json!({"draftId":draft, "confirmedRevision":1, "confirmationId":Uuid::new_v4()});
        for field in ["draftId", "confirmedRevision", "confirmationId"] {
            let mut incomplete = binding.clone();
            incomplete.as_object_mut().unwrap().remove(field);
            assert!(serde_json::from_value::<BindWorkflowSession>(incomplete).is_err());
        }
        let mut supplied = binding;
        supplied["confirmed"] = json!(true);
        assert!(serde_json::from_value::<BindWorkflowSession>(supplied).is_err());
    }

    fn scoped_server(listener: &TcpListener) -> McpServer {
        install_rustls_provider();
        let session_id = Uuid::new_v4();
        let agent_run_id = Uuid::new_v4();
        let turn_id = Uuid::new_v4();
        let token = "abcde123".repeat(8);
        let address = listener.local_addr().unwrap().to_string();
        let readiness = WorkflowMcpReadyReporter::new(
            &address,
            session_id,
            agent_run_id,
            turn_id,
            token.clone(),
        )
        .unwrap();
        McpServer::new_workflow(
            &format!("http://{address}"),
            WorkflowLaunchContext {
                session_id,
                agent_run_id,
                turn_id,
                token,
                readiness: Arc::new(readiness),
            },
        )
        .unwrap()
    }

    async fn expect_post(listener: &TcpListener, tool: &str, body: Value, data: Value) {
        let (stream, _) =
            tokio::time::timeout(std::time::Duration::from_secs(5), listener.accept())
                .await
                .expect("expected a workflow request")
                .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(
            line.trim(),
            format!("POST /api/workflow-management/mcp/{tool} HTTP/1.1")
        );
        let mut length = None;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
        let mut bytes = vec![0; length.unwrap()];
        reader.read_exact(&mut bytes).await.unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), body);
        let reply = json!({"success":true, "data":data}).to_string();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        );
        reader
            .get_mut()
            .write_all(response.as_bytes())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn draft_context_selects_only_composition_tools_and_forwards_exact_payloads() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = scoped_server(&listener);
        let draft = Uuid::new_v4();
        let edit = json!({
            "draftId":draft, "baseRevision":0, "requestId":"first",
            "operations":[{"op":"setGoal","text":"Test refunds"}]
        });
        let binding =
            json!({"draftId":draft, "confirmedRevision":1, "confirmationId":Uuid::new_v4()});
        let backend = async {
            expect_post(
                &listener,
                "workflow_context",
                json!({}),
                json!({"mode":"draft"}),
            )
            .await;
            expect_post(
                &listener,
                "getWorkflowDraft",
                json!({}),
                json!({"draftId":draft}),
            )
            .await;
            expect_post(
                &listener,
                "composeWorkflow",
                edit.clone(),
                json!({"revision":1}),
            )
            .await;
            expect_post(
                &listener,
                "bindWorkflowSession",
                binding.clone(),
                json!({"bound":true}),
            )
            .await;
        };
        let client = async {
            let server = server.init().await.unwrap();
            let tools = server.tool_router.list_all();
            let names = tools
                .iter()
                .map(|tool| tool.name.as_ref())
                .collect::<BTreeSet<_>>();
            assert_eq!(
                names,
                BTreeSet::from(executors::workflow_mcp::DRAFT_TOOL_NAMES)
            );
            let instructions = server.get_info().instructions.unwrap();
            assert!(!instructions.contains("workflow_context"));
            assert!(instructions.contains("confirmation click"));
            let get = Parameters(serde_json::from_value(json!({})).unwrap());
            let compose = Parameters(serde_json::from_value(edit.clone()).unwrap());
            let bind = Parameters(serde_json::from_value(binding.clone()).unwrap());
            for result in [
                server.get_workflow_draft(get).await,
                server.compose_workflow(compose).await,
                server.bind_workflow_session(bind).await,
            ] {
                assert_ne!(result.unwrap().is_error, Some(true));
            }
        };
        tokio::join!(backend, client);
    }

    #[tokio::test]
    async fn existing_workflow_context_keeps_management_routes() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        for context in [json!({}), json!({"mode":"bound"})] {
            let server = scoped_server(&listener);
            let backend = expect_post(&listener, "workflow_context", json!({}), context);
            let (_, result) = tokio::join!(backend, server.init());
            let server = result.unwrap();
            assert!(server.tool_router.has_route("workflow_submit"));
            assert!(!server.tool_router.has_route("getWorkflowDraft"));
            assert!(
                server
                    .get_info()
                    .instructions
                    .unwrap()
                    .contains("workflow_context")
            );
        }
    }
}
