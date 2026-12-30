use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;

pub const NODE_GRAPH_METHOD: &str = "node.graph";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NodeGraphRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_uuid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree_uuid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_capability: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_generation: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordinator_token: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct NodeGraphResult {
    pub root_node_uuids: Vec<String>,
    #[serde(default)]
    pub selected_node_uuid: Option<String>,
    pub nodes: Vec<NodeGraphNodeView>,
    pub edges: Vec<RuntimeEdge>,
    pub omitted_edge_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct NodeGraphNodeView {
    pub node_uuid: String,
    pub handle: String,
    // Kept as String until Core's full NodeKind and NodeState enum variants are verified.
    pub node_kind: String,
    pub title: String,
    pub summary: String,
    pub state: String,
    pub attempt: u32,
    pub revision: u64,
    #[serde(default)]
    pub worktree_uuid: Option<String>,
    #[serde(default)]
    pub parent_node_uuids: Vec<String>,
    #[serde(default)]
    pub agent_uuid: Option<String>,
    #[serde(default)]
    pub agent_parent_uuid: Option<String>,
    #[serde(default)]
    pub command: Option<NodeGraphCommandView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct NodeGraphCommandView {
    pub ended: bool,
    #[serde(default)]
    pub termination_reason: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub output_summary: Option<String>,
    #[serde(default)]
    pub failure_reason: Option<String>,
    #[serde(default)]
    pub stdout_summary: Option<String>,
    #[serde(default)]
    pub stderr_summary: Option<String>,
    #[serde(default)]
    pub stdout_truncated: Option<bool>,
    #[serde(default)]
    pub stderr_truncated: Option<bool>,
    #[serde(default)]
    pub env_keys: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    Spawned,
    Verifies,
    RetryOf,
    Supersedes,
    DependsOn,
    HandedOffTo,
}

// Matches torcho-core RuntimeEdge, which enforces deny_unknown_fields.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeEdge {
    pub edge_uuid: String,
    pub kind: EdgeKind,
    pub from_node_uuid: String,
    pub to_node_uuid: String,
    pub created_ms: u64,
    pub origin: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedNodeGraph {
    pub root_node_uuids: Vec<String>,
    pub selected_node_uuid: Option<String>,
    pub nodes: Vec<NodeGraphNodeView>,
    pub spawned_edges: Vec<RuntimeEdge>,
    pub cross_edges: Vec<RuntimeEdge>,
    pub core_omitted_edge_count: usize,
    pub hidden_cross_edge_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NodeGraphExpectation {
    pub root_node_uuids: Vec<String>,
    pub focus_node_uuid: Option<String>,
    pub worktree_uuid: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeGraphError {
    EmptyNodeUuid,
    DuplicateNodeUuid(String),
    EmptyEdgeUuid,
    DuplicateEdgeUuid(String),
    EmptyRoots,
    MissingRootNode(String),
    MissingSelectedNode(String),
    MissingSpawnedParent {
        node_uuid: String,
        parent_node_uuid: String,
    },
    DanglingSpawnedEdge {
        edge_uuid: String,
        from_node_uuid: String,
        to_node_uuid: String,
    },
    MultipleSpawnedParents {
        node_uuid: String,
    },
    SpawnedCycle {
        node_uuid: String,
    },
    MissingExpectedRoot(String),
    SelectedNodeMismatch {
        expected: String,
        actual: Option<String>,
    },
    ParentListMismatch {
        node_uuid: String,
    },
    RootListMismatch {
        node_uuid: String,
    },
    WorktreeMismatch {
        node_uuid: String,
        expected: String,
        actual: String,
    },
    FocusOutsideExpectedRoot {
        focus_node_uuid: String,
        expected_root_node_uuids: Vec<String>,
    },
}

impl fmt::Display for NodeGraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyNodeUuid => write!(f, "node.graph response contains an empty node_uuid"),
            Self::DuplicateNodeUuid(uuid) => write!(f, "node.graph response contains duplicate node_uuid {uuid}"),
            Self::EmptyEdgeUuid => write!(f, "node.graph response contains an empty edge_uuid"),
            Self::DuplicateEdgeUuid(uuid) => write!(f, "node.graph response contains duplicate edge_uuid {uuid}"),
            Self::EmptyRoots => write!(f, "node.graph response returned nodes without root_node_uuids"),
            Self::MissingRootNode(uuid) => write!(f, "node.graph root_node_uuid {uuid} is missing from nodes"),
            Self::MissingSelectedNode(uuid) => write!(f, "node.graph selected_node_uuid {uuid} is missing from nodes"),
            Self::MissingSpawnedParent {
                node_uuid,
                parent_node_uuid,
            } => write!(
                f,
                "node.graph node {node_uuid} references missing spawned parent {parent_node_uuid}"
            ),
            Self::DanglingSpawnedEdge {
                edge_uuid,
                from_node_uuid,
                to_node_uuid,
            } => write!(
                f,
                "node.graph spawned edge {edge_uuid} ({from_node_uuid} -> {to_node_uuid}) has missing endpoint"
            ),
            Self::MultipleSpawnedParents { node_uuid } => {
                write!(f, "node.graph node {node_uuid} has multiple spawned parent edges")
            }
            Self::SpawnedCycle { node_uuid } => {
                write!(f, "node.graph spawned edges form a cycle at {node_uuid}")
            }
            Self::MissingExpectedRoot(uuid) => {
                write!(f, "node.graph response is missing the requested Session root {uuid}")
            }
            Self::SelectedNodeMismatch { expected, actual } => match actual {
                Some(actual) => write!(
                    f,
                    "node.graph selected node is {actual}, but the request focused {expected}"
                ),
                None => write!(
                    f,
                    "node.graph response has no selected node, but the request focused {expected}"
                ),
            },
            Self::ParentListMismatch { node_uuid } => write!(
                f,
                "node.graph node {node_uuid} has parent_node_uuids that disagree with spawned edges"
            ),
            Self::RootListMismatch { node_uuid } => write!(
                f,
                "node.graph node {node_uuid} has a root status that disagrees with root_node_uuids"
            ),
            Self::WorktreeMismatch {
                node_uuid,
                expected,
                actual,
            } => write!(
                f,
                "node.graph node {node_uuid} belongs to worktree {actual}, outside the authorized {expected}"
            ),
            Self::FocusOutsideExpectedRoot {
                focus_node_uuid,
                expected_root_node_uuids,
            } => write!(
                f,
                "node.graph focus {focus_node_uuid} does not descend from expected Session root(s) {expected_root_node_uuids:?}"
            ),
        }
    }
}

impl std::error::Error for NodeGraphError {}

pub fn fetch(
    core: &crate::hc::Core,
    request: &NodeGraphRequest,
    expectation: &NodeGraphExpectation,
) -> Result<ValidatedNodeGraph> {
    let params = serde_json::to_value(request).context("cannot encode node.graph request")?;
    let response = core.call(NODE_GRAPH_METHOD, params)?;
    let raw: NodeGraphResult =
        serde_json::from_value(response).context("cannot decode node.graph response")?;
    validate_snapshot(raw, expectation).map_err(anyhow::Error::new)
}

pub fn validate_snapshot(
    raw: NodeGraphResult,
    expectation: &NodeGraphExpectation,
) -> std::result::Result<ValidatedNodeGraph, NodeGraphError> {
    let mut node_uuids: HashSet<&str> = HashSet::with_capacity(raw.nodes.len());
    for node in &raw.nodes {
        if node.node_uuid.trim().is_empty() {
            return Err(NodeGraphError::EmptyNodeUuid);
        }
        if !node_uuids.insert(node.node_uuid.as_str()) {
            return Err(NodeGraphError::DuplicateNodeUuid(node.node_uuid.clone()));
        }
    }

    if !raw.nodes.is_empty() && raw.root_node_uuids.is_empty() {
        return Err(NodeGraphError::EmptyRoots);
    }
    for root in &raw.root_node_uuids {
        if !node_uuids.contains(root.as_str()) {
            return Err(NodeGraphError::MissingRootNode(root.clone()));
        }
    }
    for root in &expectation.root_node_uuids {
        if !raw.root_node_uuids.contains(root) {
            return Err(NodeGraphError::MissingExpectedRoot(root.clone()));
        }
    }
    if let Some(selected) = raw.selected_node_uuid.as_deref()
        && !node_uuids.contains(selected)
    {
        return Err(NodeGraphError::MissingSelectedNode(selected.to_owned()));
    }
    if let Some(expected) = expectation.focus_node_uuid.as_deref()
        && raw.selected_node_uuid.as_deref() != Some(expected)
    {
        return Err(NodeGraphError::SelectedNodeMismatch {
            expected: expected.to_owned(),
            actual: raw.selected_node_uuid.clone(),
        });
    }

    for node in &raw.nodes {
        if let Some(expected) = expectation.worktree_uuid.as_deref()
            && let Some(actual) = node.worktree_uuid.as_deref()
            && actual != expected
        {
            return Err(NodeGraphError::WorktreeMismatch {
                node_uuid: node.node_uuid.clone(),
                expected: expected.to_owned(),
                actual: actual.to_owned(),
            });
        }
        for parent in &node.parent_node_uuids {
            if !node_uuids.contains(parent.as_str()) {
                return Err(NodeGraphError::MissingSpawnedParent {
                    node_uuid: node.node_uuid.clone(),
                    parent_node_uuid: parent.clone(),
                });
            }
        }
    }

    let spawned_parent: HashMap<&str, &str>;
    {
        let mut edge_uuids: HashSet<&str> = HashSet::with_capacity(raw.edges.len());
        let mut parents: HashMap<&str, &str> = HashMap::new();
        for edge in &raw.edges {
            if edge.edge_uuid.trim().is_empty() {
                return Err(NodeGraphError::EmptyEdgeUuid);
            }
            if !edge_uuids.insert(edge.edge_uuid.as_str()) {
                return Err(NodeGraphError::DuplicateEdgeUuid(edge.edge_uuid.clone()));
            }
            if edge.kind == EdgeKind::Spawned {
                if !node_uuids.contains(edge.from_node_uuid.as_str())
                    || !node_uuids.contains(edge.to_node_uuid.as_str())
                {
                    return Err(NodeGraphError::DanglingSpawnedEdge {
                        edge_uuid: edge.edge_uuid.clone(),
                        from_node_uuid: edge.from_node_uuid.clone(),
                        to_node_uuid: edge.to_node_uuid.clone(),
                    });
                }
                if parents
                    .insert(edge.to_node_uuid.as_str(), edge.from_node_uuid.as_str())
                    .is_some()
                {
                    return Err(NodeGraphError::MultipleSpawnedParents {
                        node_uuid: edge.to_node_uuid.clone(),
                    });
                }
            }
        }

        let mut verified_acyclic: HashSet<&str> = HashSet::with_capacity(raw.nodes.len());
        for node in &raw.nodes {
            let mut current = node.node_uuid.as_str();
            let mut path: HashSet<&str> = HashSet::new();
            while !verified_acyclic.contains(current) {
                if !path.insert(current) {
                    return Err(NodeGraphError::SpawnedCycle {
                        node_uuid: current.to_owned(),
                    });
                }
                match parents.get(current) {
                    Some(&parent) => current = parent,
                    None => break,
                }
            }
            verified_acyclic.extend(path);
        }
        spawned_parent = parents;
    }

    for node in &raw.nodes {
        let mut declared: Vec<&str> = node.parent_node_uuids.iter().map(String::as_str).collect();
        let mut actual: Vec<&str> = spawned_parent
            .iter()
            .filter_map(|(child, parent)| (*child == node.node_uuid.as_str()).then_some(*parent))
            .collect();
        declared.sort_unstable();
        actual.sort_unstable();
        if declared != actual {
            return Err(NodeGraphError::ParentListMismatch {
                node_uuid: node.node_uuid.clone(),
            });
        }
        let is_root = !spawned_parent.contains_key(node.node_uuid.as_str());
        let is_listed_root = raw.root_node_uuids.iter().any(|root| root == &node.node_uuid);
        if is_root != is_listed_root {
            return Err(NodeGraphError::RootListMismatch {
                node_uuid: node.node_uuid.clone(),
            });
        }
    }

    if let Some(focus) = expectation.focus_node_uuid.as_deref()
        && !expectation.root_node_uuids.is_empty()
    {
        let expected_roots: HashSet<&str> =
            expectation.root_node_uuids.iter().map(String::as_str).collect();
        let mut cursor = focus;
        let mut visited: HashSet<&str> = HashSet::new();
        loop {
            if expected_roots.contains(cursor) {
                break;
            }
            if !visited.insert(cursor) {
                return Err(NodeGraphError::FocusOutsideExpectedRoot {
                    focus_node_uuid: focus.to_owned(),
                    expected_root_node_uuids: expectation.root_node_uuids.clone(),
                });
            }
            match spawned_parent.get(cursor) {
                Some(parent) => cursor = parent,
                None => {
                    return Err(NodeGraphError::FocusOutsideExpectedRoot {
                        focus_node_uuid: focus.to_owned(),
                        expected_root_node_uuids: expectation.root_node_uuids.clone(),
                    });
                }
            }
        }
    }

    let mut spawned_edges = Vec::new();
    let mut cross_edges = Vec::new();
    let mut hidden_cross_edge_count = 0usize;
    for edge in raw.edges {
        if edge.kind == EdgeKind::Spawned {
            spawned_edges.push(edge);
        } else if node_uuids.contains(edge.from_node_uuid.as_str())
            && node_uuids.contains(edge.to_node_uuid.as_str())
        {
            cross_edges.push(edge);
        } else {
            hidden_cross_edge_count += 1;
        }
    }
    drop(node_uuids);

    Ok(ValidatedNodeGraph {
        root_node_uuids: raw.root_node_uuids,
        selected_node_uuid: raw.selected_node_uuid,
        nodes: raw.nodes,
        spawned_edges,
        cross_edges,
        core_omitted_edge_count: raw.omitted_edge_count,
        hidden_cross_edge_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn node(uuid: &str, kind: &str, parents: &[&str], command: Option<NodeGraphCommandView>) -> NodeGraphNodeView {
        NodeGraphNodeView {
            node_uuid: uuid.to_owned(),
            handle: format!("h-{uuid}"),
            node_kind: kind.to_owned(),
            title: format!("title {uuid}"),
            summary: String::new(),
            state: "running".to_owned(),
            attempt: 1,
            revision: 1,
            worktree_uuid: None,
            parent_node_uuids: parents.iter().map(|parent| (*parent).to_owned()).collect(),
            agent_uuid: None,
            agent_parent_uuid: None,
            command,
        }
    }

    fn edge(uuid: &str, kind: EdgeKind, from: &str, to: &str) -> RuntimeEdge {
        RuntimeEdge {
            edge_uuid: uuid.to_owned(),
            kind,
            from_node_uuid: from.to_owned(),
            to_node_uuid: to.to_owned(),
            created_ms: 1,
            origin: "core".to_owned(),
        }
    }

    fn validate(raw: NodeGraphResult) -> std::result::Result<ValidatedNodeGraph, NodeGraphError> {
        validate_snapshot(raw, &NodeGraphExpectation::default())
    }

    fn sample_payload() -> Value {
        json!({
            "root_node_uuids": ["r1"],
            "selected_node_uuid": "c1",
            "nodes": [
                {
                    "node_uuid": "r1",
                    "handle": "root-1",
                    "node_kind": "prompt",
                    "title": "Root prompt",
                    "summary": "",
                    "state": "active",
                    "attempt": 1,
                    "revision": 2
                },
                {
                    "node_uuid": "c1",
                    "handle": "cmd-1",
                    "node_kind": "command",
                    "title": "Run check",
                    "summary": "exit 1",
                    "state": "failed",
                    "attempt": 1,
                    "revision": 3,
                    "worktree_uuid": "wt-1",
                    "parent_node_uuids": ["r1"],
                    "agent_uuid": "ag-1",
                    "agent_parent_uuid": "ag-0",
                    "command": {
                        "ended": true,
                        "termination_reason": "failed",
                        "exit_code": 1,
                        "duration_ms": 42,
                        "output_summary": null,
                        "failure_reason": "non-zero exit",
                        "stdout_summary": null,
                        "stderr_summary": "boom",
                        "stdout_truncated": false,
                        "stderr_truncated": false,
                        "env_keys": ["PATH"]
                    }
                }
            ],
            "edges": [
                {
                    "edge_uuid": "e-spawn",
                    "kind": "spawned",
                    "from_node_uuid": "r1",
                    "to_node_uuid": "c1",
                    "created_ms": 10,
                    "origin": "core"
                },
                {
                    "edge_uuid": "e-retry",
                    "kind": "retry_of",
                    "from_node_uuid": "c1",
                    "to_node_uuid": "filtered-out",
                    "created_ms": 11,
                    "origin": "core"
                }
            ],
            "omitted_edge_count": 2
        })
    }

    #[test]
    fn validates_snapshot_and_separates_core_and_consumer_omissions() {
        let raw: NodeGraphResult = serde_json::from_value(sample_payload()).unwrap();
        let graph = validate(raw).unwrap();
        assert_eq!(graph.root_node_uuids, vec!["r1"]);
        assert_eq!(graph.selected_node_uuid.as_deref(), Some("c1"));
        assert_eq!(graph.nodes[0].worktree_uuid, None);
        assert_eq!(graph.nodes[0].command, None);
        assert_eq!(graph.nodes[1].command.as_ref().unwrap().exit_code, Some(1));
        assert_eq!(graph.spawned_edges.len(), 1);
        assert!(graph.cross_edges.is_empty());
        assert_eq!(graph.core_omitted_edge_count, 2);
        assert_eq!(graph.hidden_cross_edge_count, 1);
    }

    #[test]
    fn rejects_unknown_fields_on_runtime_edge() {
        let value = json!({
            "edge_uuid": "e1",
            "kind": "depends_on",
            "from_node_uuid": "a",
            "to_node_uuid": "b",
            "created_ms": 1,
            "origin": "core",
            "unexpected": true
        });
        assert!(serde_json::from_value::<RuntimeEdge>(value).is_err());
    }

    #[test]
    fn rejects_empty_and_duplicate_node_uuids() {
        let empty = NodeGraphResult {
            root_node_uuids: vec![],
            selected_node_uuid: None,
            nodes: vec![node(" ", "prompt", &[], None)],
            edges: vec![],
            omitted_edge_count: 0,
        };
        assert_eq!(validate(empty), Err(NodeGraphError::EmptyNodeUuid));

        let dup = NodeGraphResult {
            root_node_uuids: vec!["a".to_owned()],
            selected_node_uuid: None,
            nodes: vec![node("a", "prompt", &[], None), node("a", "prompt", &[], None)],
            edges: vec![],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate(dup),
            Err(NodeGraphError::DuplicateNodeUuid("a".to_owned()))
        );
    }

    #[test]
    fn rejects_missing_roots_selected_and_spawned_parent_chain() {
        let no_roots = NodeGraphResult {
            root_node_uuids: vec![],
            selected_node_uuid: None,
            nodes: vec![node("a", "prompt", &[], None)],
            edges: vec![],
            omitted_edge_count: 0,
        };
        assert_eq!(validate(no_roots), Err(NodeGraphError::EmptyRoots));

        let missing_root = NodeGraphResult {
            root_node_uuids: vec!["r-missing".to_owned()],
            selected_node_uuid: None,
            nodes: vec![node("a", "prompt", &[], None)],
            edges: vec![],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate(missing_root),
            Err(NodeGraphError::MissingRootNode("r-missing".to_owned()))
        );

        let missing_selected = NodeGraphResult {
            root_node_uuids: vec!["a".to_owned()],
            selected_node_uuid: Some("s-missing".to_owned()),
            nodes: vec![node("a", "prompt", &[], None)],
            edges: vec![],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate(missing_selected),
            Err(NodeGraphError::MissingSelectedNode("s-missing".to_owned()))
        );

        let missing_parent = NodeGraphResult {
            root_node_uuids: vec!["a".to_owned()],
            selected_node_uuid: None,
            nodes: vec![node("a", "prompt", &["p-missing"], None)],
            edges: vec![],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate(missing_parent),
            Err(NodeGraphError::MissingSpawnedParent {
                node_uuid: "a".to_owned(),
                parent_node_uuid: "p-missing".to_owned(),
            })
        );
    }

    #[test]
    fn rejects_dangling_multiple_and_cyclic_spawned_edges() {
        let dangling = NodeGraphResult {
            root_node_uuids: vec!["a".to_owned()],
            selected_node_uuid: None,
            nodes: vec![node("a", "prompt", &[], None)],
            edges: vec![edge("e1", EdgeKind::Spawned, "missing", "a")],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate(dangling),
            Err(NodeGraphError::DanglingSpawnedEdge {
                edge_uuid: "e1".to_owned(),
                from_node_uuid: "missing".to_owned(),
                to_node_uuid: "a".to_owned(),
            })
        );

        let multi = NodeGraphResult {
            root_node_uuids: vec!["r1".to_owned(), "r2".to_owned()],
            selected_node_uuid: None,
            nodes: vec![
                node("r1", "prompt", &[], None),
                node("r2", "prompt", &[], None),
                node("c", "command", &["r1", "r2"], None),
            ],
            edges: vec![
                edge("e1", EdgeKind::Spawned, "r1", "c"),
                edge("e2", EdgeKind::Spawned, "r2", "c"),
            ],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate(multi),
            Err(NodeGraphError::MultipleSpawnedParents {
                node_uuid: "c".to_owned(),
            })
        );

        let cyclic = NodeGraphResult {
            root_node_uuids: vec!["a".to_owned()],
            selected_node_uuid: None,
            nodes: vec![
                node("a", "prompt", &["b"], None),
                node("b", "prompt", &["a"], None),
            ],
            edges: vec![
                edge("e1", EdgeKind::Spawned, "b", "a"),
                edge("e2", EdgeKind::Spawned, "a", "b"),
            ],
            omitted_edge_count: 0,
        };
        assert!(matches!(validate(cyclic), Err(NodeGraphError::SpawnedCycle { .. })));
    }

    #[test]
    fn preserves_cross_edge_directions_and_fetches_via_node_graph_rpc() {
        let core = crate::hc::with_test_rpc(|request| {
            assert_eq!(request["method"], NODE_GRAPH_METHOD);
            assert_eq!(request["params"], json!({ "node_id": "c1", "worktree_uuid": "wt-1" }));
            Some(Ok(sample_payload()))
        });
        let graph = fetch(
            &core,
            &NodeGraphRequest {
                node_id: Some("c1".to_owned()),
                worktree_uuid: Some("wt-1".to_owned()),
                ..Default::default()
            },
            &NodeGraphExpectation {
                root_node_uuids: vec!["r1".to_owned()],
                focus_node_uuid: Some("c1".to_owned()),
                worktree_uuid: None,
            },
        )
        .unwrap();
        assert_eq!(graph.spawned_edges[0].from_node_uuid, "r1");
        assert_eq!(graph.spawned_edges[0].to_node_uuid, "c1");
        assert_eq!(graph.core_omitted_edge_count, 2);
        assert_eq!(graph.hidden_cross_edge_count, 1);

        let with_visible_cross = NodeGraphResult {
            root_node_uuids: vec!["a".to_owned()],
            selected_node_uuid: None,
            nodes: vec![
                node("a", "prompt", &[], None),
                node("b", "verify", &["a"], None),
            ],
            edges: vec![
                edge("e-spawn", EdgeKind::Spawned, "a", "b"),
                edge("e-depends", EdgeKind::DependsOn, "b", "a"),
                edge("e-handoff", EdgeKind::HandedOffTo, "a", "b"),
            ],
            omitted_edge_count: 0,
        };
        let validated = validate(with_visible_cross).unwrap();
        assert_eq!(validated.cross_edges.len(), 2);
        assert_eq!(validated.cross_edges[0].kind, EdgeKind::DependsOn);
        assert_eq!(validated.cross_edges[0].from_node_uuid, "b");
        assert_eq!(validated.cross_edges[0].to_node_uuid, "a");
        assert_eq!(validated.cross_edges[1].kind, EdgeKind::HandedOffTo);
        assert_eq!(validated.cross_edges[1].from_node_uuid, "a");
        assert_eq!(validated.cross_edges[1].to_node_uuid, "b");
    }

    #[test]
    fn validates_session_root_focus_and_worktree_scope() {
        let mut payload = sample_payload();
        payload["nodes"][0]["worktree_uuid"] = json!("wt-1");
        let raw: NodeGraphResult = serde_json::from_value(payload).unwrap();
        let graph = validate_snapshot(
            raw,
            &NodeGraphExpectation {
                root_node_uuids: vec!["r1".to_owned()],
                focus_node_uuid: Some("c1".to_owned()),
                worktree_uuid: Some("wt-1".to_owned()),
            },
        )
        .unwrap();
        assert_eq!(graph.selected_node_uuid.as_deref(), Some("c1"));
    }

    #[test]
    fn rejects_projection_that_trimmed_the_session_root() {
        let raw = NodeGraphResult {
            root_node_uuids: vec!["c1".to_owned()],
            selected_node_uuid: Some("c1".to_owned()),
            nodes: vec![node("c1", "prompt", &[], None)],
            edges: vec![],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate_snapshot(
                raw,
                &NodeGraphExpectation {
                    root_node_uuids: vec!["r1".to_owned()],
                    focus_node_uuid: Some("c1".to_owned()),
                    worktree_uuid: None,
                },
            ),
            Err(NodeGraphError::MissingExpectedRoot("r1".to_owned()))
        );
    }

    #[test]
    fn rejects_focus_that_does_not_match_the_request() {
        let raw: NodeGraphResult = serde_json::from_value(sample_payload()).unwrap();
        assert_eq!(
            validate_snapshot(
                raw,
                &NodeGraphExpectation {
                    root_node_uuids: vec!["r1".to_owned()],
                    focus_node_uuid: Some("c2".to_owned()),
                    worktree_uuid: None,
                },
            ),
            Err(NodeGraphError::SelectedNodeMismatch {
                expected: "c2".to_owned(),
                actual: Some("c1".to_owned()),
            })
        );
    }

    #[test]
    fn rejects_focus_outside_the_expected_root() {
        let raw = NodeGraphResult {
            root_node_uuids: vec!["r1".to_owned(), "r2".to_owned()],
            selected_node_uuid: Some("c2".to_owned()),
            nodes: vec![
                node("r1", "prompt", &[], None),
                node("r2", "prompt", &[], None),
                node("c2", "command", &["r2"], None),
            ],
            edges: vec![edge("e-spawn", EdgeKind::Spawned, "r2", "c2")],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate_snapshot(
                raw,
                &NodeGraphExpectation {
                    root_node_uuids: vec!["r1".to_owned()],
                    focus_node_uuid: Some("c2".to_owned()),
                    worktree_uuid: None,
                },
            ),
            Err(NodeGraphError::FocusOutsideExpectedRoot {
                focus_node_uuid: "c2".to_owned(),
                expected_root_node_uuids: vec!["r1".to_owned()],
            })
        );
    }

    #[test]
    fn accepts_multiple_roots_when_the_focus_descends_from_one() {
        let raw = NodeGraphResult {
            root_node_uuids: vec!["r1".to_owned(), "r2".to_owned()],
            selected_node_uuid: Some("c1".to_owned()),
            nodes: vec![
                node("r1", "prompt", &[], None),
                node("r2", "prompt", &[], None),
                node("c1", "command", &["r1"], None),
            ],
            edges: vec![edge("e-spawn", EdgeKind::Spawned, "r1", "c1")],
            omitted_edge_count: 0,
        };
        validate_snapshot(
            raw,
            &NodeGraphExpectation {
                root_node_uuids: vec!["r1".to_owned()],
                focus_node_uuid: Some("c1".to_owned()),
                worktree_uuid: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn rejects_worktree_outside_the_authorized_scope() {
        let mut payload = sample_payload();
        payload["nodes"][0]["worktree_uuid"] = json!("wt-2");
        payload["nodes"][1]["worktree_uuid"] = json!("wt-2");
        let raw: NodeGraphResult = serde_json::from_value(payload).unwrap();
        assert_eq!(
            validate_snapshot(
                raw,
                &NodeGraphExpectation {
                    root_node_uuids: vec!["r1".to_owned()],
                    focus_node_uuid: Some("c1".to_owned()),
                    worktree_uuid: Some("wt-1".to_owned()),
                },
            ),
            Err(NodeGraphError::WorktreeMismatch {
                node_uuid: "r1".to_owned(),
                expected: "wt-1".to_owned(),
                actual: "wt-2".to_owned(),
            })
        );
    }

    #[test]
    fn accepts_nodes_without_a_node_level_worktree() {
        let raw: NodeGraphResult = serde_json::from_value(sample_payload()).unwrap();
        validate_snapshot(
            raw,
            &NodeGraphExpectation {
                root_node_uuids: vec!["r1".to_owned()],
                focus_node_uuid: Some("c1".to_owned()),
                worktree_uuid: Some("wt-1".to_owned()),
            },
        )
        .unwrap();
    }

    #[test]
    fn rejects_parent_lists_that_disagree_with_spawned_edges() {
        let raw = NodeGraphResult {
            root_node_uuids: vec!["r1".to_owned()],
            selected_node_uuid: None,
            nodes: vec![node("r1", "prompt", &[], None), node("c1", "command", &[], None)],
            edges: vec![edge("e-spawn", EdgeKind::Spawned, "r1", "c1")],
            omitted_edge_count: 0,
        };
        assert_eq!(
            validate(raw),
            Err(NodeGraphError::ParentListMismatch {
                node_uuid: "c1".to_owned(),
            })
        );
    }
}
