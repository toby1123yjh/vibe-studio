use std::{
    collections::{BTreeSet, HashSet},
    path::Path,
};

use serde::{Deserialize, Deserializer, Serialize, de::Error};
use serde_json::Value;

use crate::{
    WorkflowEdge, WorkflowEdgeKind, WorkflowGraph, WorkflowNode, WorkflowNodeData,
    WorkflowNodeKind, files::relative_control_path, validation::validate_graph_for_run,
};

const START: &str = "Start";
const END: &str = "End";

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub goal: String,
    pub nodes: Vec<DraftNode>,
    pub edges: Vec<DraftEdge>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub manual_requirements: BTreeSet<ManualRequirement>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum ManualRequirement {
    Goal,
    Prompt(String),
    InputsOrChecks(String),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DraftNode {
    pub id: String,
    pub name: String,
    pub prompt: String,
    pub executor: Option<Value>,
    pub manual: bool,
    pub materials: Vec<String>,
    pub checks: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DraftEdge {
    pub source: String,
    pub target: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "op",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Operation {
    SetGoal {
        text: String,
    },
    AddNode {
        node_id: String,
        name: String,
        prompt: String,
        #[serde(
            default,
            deserialize_with = "optional_executor",
            skip_serializing_if = "Option::is_none"
        )]
        executor: Option<Value>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        materials: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        checks: Vec<String>,
    },
    SetExecutor {
        node_id: String,
        #[serde(deserialize_with = "executor_object")]
        executor: Value,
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

fn executor_object<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Value, D::Error> {
    let value = Value::deserialize(deserializer)?;
    if !value.is_object() {
        return Err(D::Error::custom("executor must be an object"));
    }
    Ok(value)
}

fn optional_executor<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Value>, D::Error> {
    executor_object(deserializer).map(Some)
}

impl Draft {
    pub fn apply(&self, operations: &[Operation], human: bool) -> Result<Draft, String> {
        if operations.is_empty() {
            return Err("operations cannot be empty".into());
        }
        let mut draft = self.clone();
        for operation in operations {
            draft.edit(operation, human)?;
        }
        draft.validated_graph()?;
        Ok(draft)
    }

    fn node_mut(&mut self, id: &str) -> Result<&mut DraftNode, String> {
        self.nodes
            .iter_mut()
            .find(|node| node.id == id)
            .ok_or_else(|| format!("unknown work node `{id}`"))
    }

    fn edit(&mut self, operation: &Operation, human: bool) -> Result<(), String> {
        match operation {
            Operation::SetGoal { text } => {
                if !human && self.manual_requirements.contains(&ManualRequirement::Goal) {
                    return Err("cannot overwrite the manually edited goal".into());
                }
                if text.trim().is_empty() {
                    return Err("goal cannot be blank".into());
                }
                self.goal.clone_from(text);
                if human {
                    self.manual_requirements.insert(ManualRequirement::Goal);
                }
            }
            Operation::AddNode {
                node_id,
                name,
                prompt,
                executor,
                materials,
                checks,
            } => {
                if self.nodes.iter().any(|node| node.id == *node_id) {
                    return Err(format!("duplicate node `{node_id}`"));
                }
                let node = DraftNode {
                    id: node_id.clone(),
                    name: name.clone(),
                    prompt: prompt.clone(),
                    executor: executor.clone(),
                    manual: human && executor.is_some(),
                    materials: materials.clone(),
                    checks: checks.clone(),
                };
                node.validate()?;
                self.nodes.push(node);
                if human {
                    self.manual_requirements
                        .insert(ManualRequirement::Prompt(node_id.clone()));
                }
            }
            Operation::SetExecutor { node_id, executor } => {
                let node = self.node_mut(node_id)?;
                if node.manual && !human {
                    return Err(format!("node `{node_id}` has a manually selected executor"));
                }
                if !executor.is_object() {
                    return Err(format!("executor of `{node_id}` must be an object"));
                }
                node.executor = Some(executor.clone());
                node.manual = human;
            }
            Operation::SetPrompt { node_id, prompt } => {
                let field = ManualRequirement::Prompt(node_id.clone());
                if !human && self.manual_requirements.contains(&field) {
                    return Err(format!("node `{node_id}` has a manually edited prompt"));
                }
                if prompt.trim().is_empty() {
                    return Err(format!("prompt of `{node_id}` cannot be blank"));
                }
                self.node_mut(node_id)?.prompt.clone_from(prompt);
                if human {
                    self.manual_requirements.insert(field);
                }
            }
            Operation::Connect { source, target } => {
                self.edges.push(DraftEdge {
                    source: source.clone(),
                    target: target.clone(),
                });
            }
            Operation::Disconnect { source, target } => {
                let index = self
                    .edges
                    .iter()
                    .position(|edge| edge.source == *source && edge.target == *target)
                    .ok_or_else(|| format!("unknown edge `{source}` -> `{target}`"))?;
                self.edges.remove(index);
            }
            Operation::RemoveNode { node_id } => {
                let index = self
                    .nodes
                    .iter()
                    .position(|node| node.id == *node_id)
                    .ok_or_else(|| format!("unknown work node `{node_id}`"))?;
                let prompt = ManualRequirement::Prompt(node_id.clone());
                let inputs = ManualRequirement::InputsOrChecks(node_id.clone());
                if !human
                    && (self.nodes[index].manual
                        || self.manual_requirements.contains(&prompt)
                        || self.manual_requirements.contains(&inputs))
                {
                    return Err(format!("cannot remove manually edited node `{node_id}`"));
                }
                self.nodes.remove(index);
                self.manual_requirements.remove(&prompt);
                self.manual_requirements.remove(&inputs);
            }
            Operation::ReplaceInput {
                node_id,
                from_node,
                file,
            } => {
                if !self.nodes.iter().any(|node| node.id == *from_node)
                    || !self
                        .edges
                        .iter()
                        .any(|edge| edge.source == *from_node && edge.target == *node_id)
                {
                    return Err(format!("`{from_node}` is not an input of `{node_id}`"));
                }
                let node = self.node_mut(node_id)?;
                if !node.materials.contains(file) {
                    node.materials.push(file.clone());
                }
                if human {
                    self.manual_requirements
                        .insert(ManualRequirement::InputsOrChecks(node_id.clone()));
                }
            }
            Operation::AddCheck { node_id, case } => {
                let node = self.node_mut(node_id)?;
                if !node.checks.contains(case) {
                    node.checks.push(case.clone());
                }
                if human {
                    self.manual_requirements
                        .insert(ManualRequirement::InputsOrChecks(node_id.clone()));
                }
            }
        }
        Ok(())
    }

    pub fn missing(&self) -> Vec<String> {
        let mut missing = Vec::new();
        if self.goal.trim().is_empty() {
            missing.push("missing goal".into());
        }
        if self.nodes.is_empty() {
            missing.push("missing work nodes".into());
        }
        for node in &self.nodes {
            if node.prompt.trim().is_empty() {
                missing.push(format!("node `{}` is missing a prompt", node.id));
            }
            if node.executor.is_none() {
                missing.push(format!("node `{}` is missing an executor", node.id));
            }
        }
        missing
    }

    pub fn graph(&self) -> Result<WorkflowGraph, String> {
        let missing = self.missing();
        if !missing.is_empty() {
            return Err(missing.join(", "));
        }
        self.validated_graph()
    }

    fn validated_graph(&self) -> Result<WorkflowGraph, String> {
        if self.nodes.is_empty() {
            return Err("workflow requires at least one work node".into());
        }
        let mut nodes = vec![endpoint(START, WorkflowNodeKind::Start)];
        for node in &self.nodes {
            node.validate()?;
            nodes.push(WorkflowNode {
                id: node.id.clone(),
                kind: WorkflowNodeKind::Agent,
                data: WorkflowNodeData {
                    display_name: Some(node.name.clone()),
                    executor_config: node.executor.clone(),
                    prompt_template: Some(node.prompt_template()),
                    ..Default::default()
                },
                position: None,
            });
        }
        nodes.push(endpoint(END, WorkflowNodeKind::End));

        let mut edges = Vec::with_capacity(self.edges.len());
        let mut pairs = HashSet::new();
        let mut sources = HashSet::new();
        for edge in &self.edges {
            let source = edge.source.as_str();
            let target = edge.target.as_str();
            if source == END || target == START || !pairs.insert((source, target)) {
                return Err(format!(
                    "invalid or duplicate edge `{source}` -> `{target}`"
                ));
            }
            sources.insert(source);
            edges.push(WorkflowEdge {
                id: format!("e{}", edges.len() + 1),
                source: edge.source.clone(),
                target: edge.target.clone(),
                source_handle: Some("output-right".into()),
                target_handle: Some("input-left".into()),
                kind: WorkflowEdgeKind::Default,
                data: None,
            });
        }
        let graph = WorkflowGraph {
            version: 2,
            nodes,
            edges,
            router_executor_config: None,
            canvas: None,
        };
        validate_graph_for_run(&graph).map_err(|error| error.to_string())?;
        for node in &self.nodes {
            if !sources.contains(node.id.as_str()) {
                return Err(format!("node `{}` has no path to End", node.id));
            }
        }
        Ok(graph)
    }
}

fn endpoint(id: &str, kind: WorkflowNodeKind) -> WorkflowNode {
    WorkflowNode {
        id: id.into(),
        kind,
        data: WorkflowNodeData {
            display_name: Some(id.into()),
            ..Default::default()
        },
        position: None,
    }
}

impl DraftNode {
    fn validate(&self) -> Result<(), String> {
        if self.id.is_empty()
            || self.id.trim() != self.id
            || self.id.chars().any(char::is_control)
            || matches!(self.id.as_str(), START | END)
        {
            return Err(format!("invalid work node id `{}`", self.id));
        }
        if self.name.trim().is_empty() || self.checks.iter().any(|case| case.trim().is_empty()) {
            return Err(format!("blank name or check on node `{}`", self.id));
        }
        if self
            .executor
            .as_ref()
            .is_some_and(|value| !value.is_object())
        {
            return Err(format!("executor of `{}` must be an object", self.id));
        }
        for file in &self.materials {
            if relative_control_path(Path::new(""), file).is_err()
                || file.chars().any(char::is_control)
                || file.contains("{{")
                || file
                    .split(['/', '\\'])
                    .any(|part| part.is_empty() || part.ends_with(['.', ' ']))
            {
                return Err(format!("invalid material `{file}` on node `{}`", self.id));
            }
        }
        Ok(())
    }

    fn prompt_template(&self) -> String {
        let mut prompt = self.prompt.clone();
        for (heading, items) in [
            ("Input files", &self.materials),
            ("Required checks", &self.checks),
        ] {
            if !items.is_empty() {
                prompt.push_str(&format!("\n\n{heading}:\n- {}", items.join("\n- ")));
            }
        }
        prompt
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn apply(draft: &Draft, operations: Value, human: bool) -> Result<Draft, String> {
        let operations: Vec<Operation> = serde_json::from_value(operations).unwrap();
        draft.apply(&operations, human)
    }

    fn refund() -> Draft {
        apply(&Draft::default(), json!([
            {"op":"setGoal","text":"Implement refunds"},
            {"op":"addNode","nodeId":"API","name":"API","prompt":"Implement API","executor":{"executor":"CODEX"}},
            {"op":"addNode","nodeId":"A","name":"Orders","prompt":"Add refund button","executor":{"executor":"CODEX"},"materials":["docs/orders.md"]},
            {"op":"addNode","nodeId":"B","name":"Support","prompt":"Add refund form","executor":{"executor":"CODEX"}},
            {"op":"addNode","nodeId":"T","name":"Integration","prompt":"Test both pages","executor":{"executor":"CODEX"},"checks":["Full refund"]},
            {"op":"connect","source":"Start","target":"API"},
            {"op":"connect","source":"API","target":"A"},
            {"op":"connect","source":"API","target":"B"},
            {"op":"connect","source":"A","target":"T"},
            {"op":"connect","source":"B","target":"T"},
            {"op":"connect","source":"T","target":"End"}
        ]), false).unwrap()
    }

    #[test]
    fn refund_rewrite_preserves_manual_executor_and_fan_in_in_both_orders() {
        let manual = json!([{"op":"setExecutor","nodeId":"B","executor":{"executor":"OPENCODE"}}]);
        let rewrite = json!([
            {"op":"setGoal","text":"Use existing API"},
            {"op":"replaceInput","nodeId":"A","fromNode":"API","file":"docs/refund.yaml"},
            {"op":"replaceInput","nodeId":"B","fromNode":"API","file":"docs/refund.yaml"},
            {"op":"disconnect","source":"Start","target":"API"},
            {"op":"disconnect","source":"API","target":"A"},
            {"op":"disconnect","source":"API","target":"B"},
            {"op":"connect","source":"Start","target":"A"},
            {"op":"connect","source":"Start","target":"B"},
            {"op":"removeNode","nodeId":"API"},
            {"op":"addCheck","nodeId":"T","case":"Partial refund"}
        ]);
        let human_first = apply(&refund(), manual.clone(), true).unwrap();
        let agent_first = apply(&refund(), rewrite.clone(), false).unwrap();
        let draft = apply(&human_first, rewrite, false).unwrap();
        assert_eq!(draft, apply(&agent_first, manual, true).unwrap());
        assert_eq!(draft.goal, "Use existing API");
        assert!(draft.nodes[1].manual);
        assert!(draft.missing().is_empty());
        let graph = draft.graph().unwrap();
        assert_eq!(graph.version, 2);
        assert_eq!(graph.nodes[0].kind, WorkflowNodeKind::Start);
        assert_eq!(graph.nodes[4].kind, WorkflowNodeKind::End);
        assert!(
            graph
                .nodes
                .iter()
                .all(|node| node.data.session_id.is_none())
        );
        assert_eq!(
            graph
                .edges
                .iter()
                .map(|edge| (edge.source.as_str(), edge.target.as_str()))
                .collect::<Vec<_>>(),
            [
                ("A", "T"),
                ("B", "T"),
                ("T", "End"),
                ("Start", "A"),
                ("Start", "B")
            ]
        );
        let support = &graph.nodes[2];
        assert_eq!(support.id, "B");
        assert_eq!(support.kind, WorkflowNodeKind::Agent);
        assert_eq!(support.data.display_name.as_deref(), Some("Support"));
        assert_eq!(
            support.data.executor_config,
            Some(json!({"executor":"OPENCODE"}))
        );
        assert_eq!(
            graph.nodes[1].data.prompt_template.as_deref(),
            Some("Add refund button\n\nInput files:\n- docs/orders.md\n- docs/refund.yaml")
        );
        assert_eq!(
            support.data.prompt_template.as_deref(),
            Some("Add refund form\n\nInput files:\n- docs/refund.yaml")
        );
        assert_eq!(
            graph.nodes[3].data.prompt_template.as_deref(),
            Some("Test both pages\n\nRequired checks:\n- Full refund\n- Partial refund")
        );
    }

    #[test]
    fn missing_configuration_blocks_execution_but_not_editing() {
        let draft = apply(
            &Draft::default(),
            json!([
                {"op":"addNode","nodeId":"A","name":"Orders","prompt":""},
                {"op":"connect","source":"Start","target":"A"},
                {"op":"connect","source":"A","target":"End"}
            ]),
            false,
        )
        .unwrap();
        let missing = draft.missing();
        assert_eq!(missing.len(), 3);
        assert!(
            missing
                .iter()
                .any(|item| item.contains('A') && item.contains("executor"))
        );
        assert!(draft.graph().is_err());
        let ready = apply(
            &draft,
            json!([
                {"op":"setGoal","text":"Refunds"},
                {"op":"setPrompt","nodeId":"A","prompt":"Handle refunds"},
                {"op":"setExecutor","nodeId":"A","executor":{"executor":"CODEX"}}
            ]),
            false,
        )
        .unwrap();
        assert!(ready.graph().is_ok());
    }

    #[test]
    fn operations_require_exact_wire_fields_and_object_executors() {
        let valid = json!([
            {"op":"addNode","nodeId":"A","name":"Orders","prompt":"Edit"},
            {"op":"setPrompt","nodeId":"A","prompt":"Test"},
            {"op":"replaceInput","nodeId":"A","fromNode":"API","file":"docs/order.md"}
        ]);
        let operations: Vec<Operation> = serde_json::from_value(valid.clone()).unwrap();
        assert_eq!(serde_json::to_value(operations).unwrap(), valid);
        for invalid in [
            json!({"op":"set_goal","text":"Refunds"}),
            json!({"op":"setGoal","text":"Refunds","human":true}),
            json!({"op":"removeNode","node_id":"A"}),
            json!({"op":"addNode","nodeId":"A","name":"Orders","prompt":"Edit","manual":true}),
            json!({"op":"addNode","nodeId":"A","name":"Orders","prompt":"Edit","executor":null}),
            json!({"op":"setExecutor","nodeId":"A","executor":[]}),
            json!({"op":"setExecutor","nodeId":"A","executor":"CODEX"}),
            json!({"op":"replaceInput","nodeId":"A","from_node":"API","file":"a"}),
            json!({"op":"addCheck","nodeId":"A","case":"Test","other":1}),
        ] {
            assert!(
                serde_json::from_value::<Operation>(invalid.clone()).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn protected_fields_survive_storage_and_cannot_be_removed_by_recreation() {
        let draft = apply(
            &refund(),
            json!([
                {"op":"setGoal","text":"Manual goal"},
                {"op":"setExecutor","nodeId":"B","executor":{"executor":"OPENCODE"}},
                {"op":"setPrompt","nodeId":"A","prompt":"Manual prompt"},
                {"op":"addCheck","nodeId":"T","case":"Partial refund"}
            ]),
            true,
        )
        .unwrap();
        let stored: Draft = serde_json::from_str(&serde_json::to_string(&draft).unwrap()).unwrap();
        assert_eq!(stored, draft);
        for operation in [
            json!({"op":"setGoal","text":"Override"}),
            json!({"op":"setExecutor","nodeId":"B","executor":{"executor":"CODEX"}}),
            json!({"op":"setPrompt","nodeId":"A","prompt":"Override"}),
        ] {
            assert!(apply(&stored, json!([operation]), false).is_err());
            assert!(apply(&stored, json!([operation]), true).is_ok());
        }
        for id in ["A", "B", "T"] {
            let recreate = json!([
                {"op":"removeNode","nodeId":id},
                {"op":"addNode","nodeId":id,"name":"New","prompt":"Changed"}
            ]);
            assert!(apply(&stored, recreate.clone(), false).is_err());
            assert!(apply(&stored, recreate, true).is_ok());
        }
        let edited = apply(
            &stored,
            json!([
                {"op":"setPrompt","nodeId":"B","prompt":"Update the form"},
                {"op":"setExecutor","nodeId":"A","executor":{"executor":"OPENCODE"}},
                {"op":"addCheck","nodeId":"T","case":"Rejected refund"}
            ]),
            false,
        )
        .unwrap();
        assert!(edited.nodes[2].manual);
        assert_eq!(edited.nodes[3].checks.len(), 3);
    }

    #[test]
    fn manual_material_survives_agent_edits_and_prevents_node_removal() {
        let draft = apply(
            &refund(),
            json!([{"op":"replaceInput","nodeId":"A","fromNode":"API","file":"docs/manual.yaml"}]),
            true,
        )
        .unwrap();
        let edited = apply(
            &draft,
            json!([
                {"op":"setPrompt","nodeId":"A","prompt":"Update orders"},
                {"op":"replaceInput","nodeId":"A","fromNode":"API","file":"docs/extra.yaml"}
            ]),
            false,
        )
        .unwrap();
        assert_eq!(
            edited.nodes[1].materials,
            ["docs/orders.md", "docs/manual.yaml", "docs/extra.yaml"]
        );
        let remove = json!([
            {"op":"disconnect","source":"API","target":"A"},
            {"op":"disconnect","source":"A","target":"T"},
            {"op":"removeNode","nodeId":"A"}
        ]);
        assert!(apply(&edited, remove.clone(), false).is_err());
        assert!(
            apply(&edited, remove, true)
                .unwrap()
                .manual_requirements
                .is_empty()
        );
    }

    #[test]
    fn rejects_incomplete_first_writes_and_invalid_final_graphs_atomically() {
        for operations in [
            json!([]),
            json!([{"op":"setGoal","text":"Refunds"}]),
            json!([{"op":"connect","source":"Start","target":"End"}]),
            json!([
                {"op":"addNode","nodeId":"A","name":"Orders","prompt":"Edit"},
                {"op":"connect","source":"Start","target":"A"}
            ]),
        ] {
            assert!(apply(&Draft::default(), operations, false).is_err());
        }
        let original = refund();
        for invalid in [
            json!({"op":"disconnect","source":"API","target":"A"}),
            json!({"op":"disconnect","source":"A","target":"T"}),
            json!({"op":"connect","source":"T","target":"API"}),
            json!({"op":"connect","source":"End","target":"B"}),
            json!({"op":"connect","source":"T","target":"Start"}),
            json!({"op":"connect","source":"A","target":"T"}),
            json!({"op":"connect","source":"A","target":"unknown"}),
            json!({"op":"removeNode","nodeId":"API"}),
            json!({"op":"addNode","nodeId":"Start","name":"Start","prompt":"Edit"}),
            json!({"op":"addNode","nodeId":"A","name":"Other","prompt":"Edit"}),
            json!({"op":"replaceInput","nodeId":"A","fromNode":"B","file":"docs/test.md"}),
        ] {
            let batch = json!([{"op":"setGoal","text":"Changed"},invalid]);
            assert!(apply(&original, batch, false).is_err(), "{invalid}");
            assert_eq!(original, refund());
        }
    }

    #[test]
    fn material_paths_are_checked_for_both_operations_and_stored_drafts() {
        let draft = refund();
        for file in [
            "",
            ".",
            "..",
            "../a",
            "docs/../a",
            r"docs\..\a",
            "/a",
            r"C:\a",
            r"\\host\a",
            "a\0b",
            "a\nb",
            "{{input}}",
        ] {
            let replace = json!([{"op":"replaceInput","nodeId":"A","fromNode":"API","file":file}]);
            assert!(apply(&draft, replace, false).is_err(), "{file}");
            let add = json!([
                {"op":"addNode","nodeId":"C","name":"C","prompt":"Read","materials":[file]},
                {"op":"connect","source":"Start","target":"C"},
                {"op":"connect","source":"C","target":"End"}
            ]);
            assert!(apply(&draft, add, false).is_err(), "{file}");
            let mut stored = draft.clone();
            stored.nodes[0].materials.push(file.into());
            assert!(stored.graph().is_err(), "{file}");
        }
        let updated = apply(
            &draft,
            json!([
                {"op":"replaceInput","nodeId":"A","fromNode":"API","file":"docs/refund.yaml"}
            ]),
            false,
        )
        .unwrap();
        assert_eq!(updated.edges, draft.edges);
        assert_eq!(
            updated.nodes[1].materials,
            ["docs/orders.md", "docs/refund.yaml"]
        );
    }
}
