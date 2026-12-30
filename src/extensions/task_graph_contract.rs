//! Versioned pure contract types, hashing, path policy, and validation for the workspace task graph (Candidate A).

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt;

pub const COMPUTE_API_VERSION: u32 = 1;
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Darwin,
    Linux,
    Win32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OrgTaskPathPolicy {
    pub platform: Platform,
    pub case_sensitive: bool,
    pub reject_trailing_space_or_dot: bool,
}

impl Platform {
    pub const fn path_policy(self) -> OrgTaskPathPolicy {
        match self {
            Self::Darwin => OrgTaskPathPolicy {
                platform: self,
                case_sensitive: false,
                reject_trailing_space_or_dot: false,
            },
            Self::Linux => OrgTaskPathPolicy {
                platform: self,
                case_sensitive: true,
                reject_trailing_space_or_dot: false,
            },
            Self::Win32 => OrgTaskPathPolicy {
                platform: self,
                case_sensitive: false,
                reject_trailing_space_or_dot: true,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PathPolicyError {
    Empty,
    ContainsNul,
    AbsolutePath,
    ParentTraversal,
    TrailingSpaceOrDot(String),
}

impl fmt::Display for PathPolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "path is empty"),
            Self::ContainsNul => write!(f, "path contains a NUL byte"),
            Self::AbsolutePath => write!(f, "absolute paths are not allowed"),
            Self::ParentTraversal => write!(f, "parent directory traversal is not allowed"),
            Self::TrailingSpaceOrDot(seg) => {
                write!(f, "Windows path segment ends with a space or dot: {seg:?}")
            }
        }
    }
}

impl std::error::Error for PathPolicyError {}

pub fn validate_relative_path(path: &str, policy: OrgTaskPathPolicy) -> Result<(), PathPolicyError> {
    if path.is_empty() {
        return Err(PathPolicyError::Empty);
    }
    if path.contains('\0') {
        return Err(PathPolicyError::ContainsNul);
    }
    if is_absolute_path(path) {
        return Err(PathPolicyError::AbsolutePath);
    }
    for segment in path.split(['/', '\\']) {
        if segment == ".." {
            return Err(PathPolicyError::ParentTraversal);
        }
        if policy.reject_trailing_space_or_dot
            && !segment.is_empty()
            && segment != "."
            && (segment.ends_with(' ') || segment.ends_with('.'))
        {
            return Err(PathPolicyError::TrailingSpaceOrDot(segment.to_owned()));
        }
    }
    Ok(())
}

fn is_absolute_path(path: &str) -> bool {
    if path.starts_with('/') || path.starts_with('\\') {
        return true;
    }
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

pub fn is_v1_input_file(file_name: &str) -> bool {
    file_name == "tasks.org"
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputeRequestV1 {
    pub api_version: u32,
    pub change_id: String,
    pub org_text: String,
    pub platform: Platform,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmptyReason {
    NoTasks,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputeError {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotChange {
    pub id: String,
    pub title: String,
    pub revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criteria_digest: Option<String>,
    #[serde(default)]
    pub data: Value,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphDiagnostic {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prerequisite_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphSnapshot {
    pub change: SnapshotChange,
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ComputeResponseV1 {
    #[serde(rename_all = "camelCase")]
    Ready {
        api_version: u32,
        snapshot: GraphSnapshot,
        layout: Value,
        diagnostics: Vec<GraphDiagnostic>,
    },
    #[serde(rename_all = "camelCase")]
    Empty {
        api_version: u32,
        reason: EmptyReason,
        diagnostics: Vec<GraphDiagnostic>,
    },
    #[serde(rename_all = "camelCase")]
    Error {
        api_version: u32,
        error: ComputeError,
        diagnostics: Vec<GraphDiagnostic>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractError {
    UnsupportedApiVersion(u32),
    InvalidChangeId(String),
    InvalidResponseShape(String),
    InvalidEdgeKind(String),
    DanglingEdgeEndpoint { from: String, to: String },
    MissingUnresolvedDiagnostic { dependent: String, prerequisite: String },
}

impl ContractError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedApiVersion(_) => "unsupported_api_version",
            Self::InvalidChangeId(_) => "invalid_change_id",
            Self::InvalidResponseShape(_) => "invalid_response_shape",
            Self::InvalidEdgeKind(_) => "invalid_edge_kind",
            Self::DanglingEdgeEndpoint { .. } => "dangling_edge_endpoint",
            Self::MissingUnresolvedDiagnostic { .. } => "missing_unresolved_diagnostic",
        }
    }
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedApiVersion(version) => {
                write!(f, "unsupported task graph apiVersion {version}; expected {COMPUTE_API_VERSION}")
            }
            Self::InvalidChangeId(reason) => write!(f, "invalid changeId: {reason}"),
            Self::InvalidResponseShape(reason) => write!(f, "invalid ComputeResponseV1: {reason}"),
            Self::InvalidEdgeKind(kind) => {
                write!(f, "unsupported edge kind {kind:?}; only \"dependency\" edges are allowed")
            }
            Self::DanglingEdgeEndpoint { from, to } => {
                write!(f, "dependency edge {from} -> {to} references a missing node")
            }
            Self::MissingUnresolvedDiagnostic { dependent, prerequisite } => {
                write!(
                    f,
                    "node {dependent} lists unresolved prerequisite {prerequisite} without an unresolved_dependency diagnostic"
                )
            }
        }
    }
}

impl std::error::Error for ContractError {}

pub fn validate_request(request: &ComputeRequestV1) -> Result<(), ContractError> {
    if request.api_version != COMPUTE_API_VERSION {
        return Err(ContractError::UnsupportedApiVersion(request.api_version));
    }
    if request.change_id.trim().is_empty() {
        return Err(ContractError::InvalidChangeId("must not be empty".to_owned()));
    }
    if let Err(err) = validate_relative_path(&request.change_id, request.platform.path_policy()) {
        return Err(ContractError::InvalidChangeId(err.to_string()));
    }
    if request.change_id.contains('/') || request.change_id.contains('\\') {
        return Err(ContractError::InvalidChangeId("must be a single change identifier".to_owned()));
    }
    Ok(())
}

pub fn validate_response(value: &Value) -> Result<ComputeResponseV1, ContractError> {
    let version = value
        .get("apiVersion")
        .and_then(Value::as_u64)
        .ok_or_else(|| ContractError::InvalidResponseShape("missing numeric apiVersion".to_owned()))?;
    if version != u64::from(COMPUTE_API_VERSION) {
        let parsed = u32::try_from(version).unwrap_or(u32::MAX);
        return Err(ContractError::UnsupportedApiVersion(parsed));
    }
    let response: ComputeResponseV1 = serde_json::from_value(value.clone())
        .map_err(|err| ContractError::InvalidResponseShape(err.to_string()))?;
    if let ComputeResponseV1::Ready { snapshot, diagnostics, .. } = &response {
        let node_ids: HashSet<&str> = snapshot.nodes.iter().map(|node| node.id.as_str()).collect();
        for edge in &snapshot.edges {
            if edge.kind != "dependency" {
                return Err(ContractError::InvalidEdgeKind(edge.kind.clone()));
            }
            if edge.status != "resolved" {
                return Err(ContractError::InvalidResponseShape(format!(
                    "dependency edge {} -> {} must have status \"resolved\", got {:?}",
                    edge.from, edge.to, edge.status
                )));
            }
            if !node_ids.contains(edge.from.as_str()) || !node_ids.contains(edge.to.as_str()) {
                return Err(ContractError::DanglingEdgeEndpoint {
                    from: edge.from.clone(),
                    to: edge.to.clone(),
                });
            }
        }
        for node in &snapshot.nodes {
            let Some(unresolved) = node.data.get("unresolvedDependencies").and_then(Value::as_array) else {
                continue;
            };
            for prereq in unresolved.iter().filter_map(Value::as_str) {
                let reported = diagnostics.iter().any(|diag| {
                    diag.code == "unresolved_dependency"
                        && diag.task_id.as_deref() == Some(node.id.as_str())
                        && diag.prerequisite_id.as_deref() == Some(prereq)
                });
                if !reported {
                    return Err(ContractError::MissingUnresolvedDiagnostic {
                        dependent: node.id.clone(),
                        prerequisite: prereq.to_owned(),
                    });
                }
            }
        }
    }
    Ok(response)
}

pub fn revision_sha256(raw_org_bytes: &[u8]) -> String {
    sha256_hex(raw_org_bytes)
}

pub fn normalize_org_task_criteria(raw: &str) -> String {
    let lf = raw.replace("\r\n", "\n").replace('\r', "\n");
    let normalized_lines: Vec<&str> = lf
        .split('\n')
        .map(|line| line.trim_end_matches([' ', '\t']))
        .collect();
    normalized_lines.join("\n").trim().to_owned()
}

pub fn criteria_digest_sha256(raw: &str) -> String {
    sha256_hex(normalize_org_task_criteria(raw).as_bytes())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn resolve_change_title(change_id: &str, root_titles: &[&str]) -> String {
    if root_titles.len() == 1 {
        let trimmed = root_titles[0].trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    change_id.to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrgDependency {
    pub from_task_id: String,
    pub to_task_id: String,
}

pub struct DependencyProjection {
    pub edges: Vec<GraphEdge>,
    pub unresolved_by_dependent: HashMap<String, Vec<String>>,
    pub diagnostics: Vec<GraphDiagnostic>,
}

/// Projects Org `depends_on` pairs (`from_task_id` depends on `to_task_id`) into
/// SpecViz dependency edges (`from` = prerequisite, `to` = dependent).
pub fn project_dependencies(
    node_ids: &HashSet<String>,
    dependencies: &[OrgDependency],
) -> DependencyProjection {
    let mut edges = Vec::new();
    let mut unresolved_by_dependent: HashMap<String, Vec<String>> = HashMap::new();
    let mut diagnostics = Vec::new();
    for dep in dependencies {
        if node_ids.contains(&dep.from_task_id) && node_ids.contains(&dep.to_task_id) {
            edges.push(GraphEdge {
                from: dep.to_task_id.clone(),
                to: dep.from_task_id.clone(),
                kind: "dependency".to_owned(),
                status: "resolved".to_owned(),
            });
        } else if node_ids.contains(&dep.from_task_id) {
            unresolved_by_dependent
                .entry(dep.from_task_id.clone())
                .or_default()
                .push(dep.to_task_id.clone());
            diagnostics.push(GraphDiagnostic {
                code: "unresolved_dependency".to_owned(),
                message: format!(
                    "task {} depends on missing prerequisite {}",
                    dep.from_task_id, dep.to_task_id
                ),
                task_id: Some(dep.from_task_id.clone()),
                prerequisite_id: Some(dep.to_task_id.clone()),
            });
        }
    }
    DependencyProjection {
        edges,
        unresolved_by_dependent,
        diagnostics,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceResolution {
    Selected(String),
    Ambiguous(Vec<String>),
    Missing,
}

pub fn resolve_change_selection(candidates: &[String], explicit: Option<&str>) -> SourceResolution {
    if let Some(choice) = explicit.map(str::trim).filter(|value| !value.is_empty()) {
        return SourceResolution::Selected(choice.to_owned());
    }
    match candidates {
        [] => SourceResolution::Missing,
        [only] => SourceResolution::Selected(only.clone()),
        many => SourceResolution::Ambiguous(many.to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_request_and_rejects_unsupported_version_and_host_paths() {
        let valid = ComputeRequestV1 {
            api_version: COMPUTE_API_VERSION,
            change_id: "demo-change".to_owned(),
            org_text: "* TODO Task A\n".to_owned(),
            platform: Platform::Darwin,
        };
        assert!(validate_request(&valid).is_ok());

        let old_version = ComputeRequestV1 {
            api_version: 0,
            ..valid.clone()
        };
        assert_eq!(
            validate_request(&old_version),
            Err(ContractError::UnsupportedApiVersion(0))
        );

        for bad_id in ["", "/abs/path", "C:\\abs\\path", "../escape", "a/b"] {
            let bad = ComputeRequestV1 {
                change_id: bad_id.to_owned(),
                ..valid.clone()
            };
            assert!(
                matches!(validate_request(&bad), Err(ContractError::InvalidChangeId(_))),
                "expected {bad_id:?} to be rejected"
            );
        }
    }

    #[test]
    fn decisions_file_is_not_a_v1_input() {
        assert!(is_v1_input_file("tasks.org"));
        assert!(!is_v1_input_file("decisions.yaml"));
        assert!(!is_v1_input_file("design.org"));
    }

    #[test]
    fn validates_ready_empty_error_and_unsupported_response_versions() {
        let ready = json!({
            "status": "ready",
            "apiVersion": 1,
            "snapshot": {
                "change": { "id": "demo", "title": "Root task", "revision": "abc" },
                "nodes": [
                    { "id": "a", "title": "Task A", "status": "DONE", "data": {} },
                    { "id": "b", "title": "Task B", "status": "TODO", "parentId": "a", "data": {} }
                ],
                "edges": [
                    { "from": "a", "to": "b", "kind": "dependency", "status": "resolved" }
                ]
            },
            "layout": {},
            "diagnostics": []
        });
        assert!(matches!(
            validate_response(&ready),
            Ok(ComputeResponseV1::Ready { .. })
        ));

        let empty = json!({
            "status": "empty",
            "apiVersion": 1,
            "reason": "no_tasks",
            "diagnostics": []
        });
        assert!(matches!(
            validate_response(&empty),
            Ok(ComputeResponseV1::Empty {
                reason: EmptyReason::NoTasks,
                ..
            })
        ));

        let error = json!({
            "status": "error",
            "apiVersion": 1,
            "error": { "code": "invalid_org", "message": "syntax error" },
            "diagnostics": []
        });
        assert!(matches!(
            validate_response(&error),
            Ok(ComputeResponseV1::Error { .. })
        ));

        let unsupported = json!({
            "status": "ready",
            "apiVersion": 2,
            "snapshot": { "change": { "id": "d", "title": "d", "revision": "r" }, "nodes": [], "edges": [] },
            "layout": {},
            "diagnostics": []
        });
        assert_eq!(
            validate_response(&unsupported),
            Err(ContractError::UnsupportedApiVersion(2))
        );
    }

    #[test]
    fn rejects_parent_revisits_and_dangling_edges() {
        for kind in ["parent", "revisits"] {
            let payload = json!({
                "status": "ready",
                "apiVersion": 1,
                "snapshot": {
                    "change": { "id": "demo", "title": "demo", "revision": "abc" },
                    "nodes": [
                        { "id": "a", "title": "Task A", "status": "TODO", "data": {} },
                        { "id": "b", "title": "Task B", "status": "TODO", "data": {} }
                    ],
                    "edges": [
                        { "from": "a", "to": "b", "kind": kind, "status": "resolved" }
                    ]
                },
                "layout": {},
                "diagnostics": []
            });
            assert_eq!(
                validate_response(&payload),
                Err(ContractError::InvalidEdgeKind(kind.to_owned()))
            );
        }

        let dangling = json!({
            "status": "ready",
            "apiVersion": 1,
            "snapshot": {
                "change": { "id": "demo", "title": "demo", "revision": "abc" },
                "nodes": [{ "id": "b", "title": "Task B", "status": "TODO", "data": {} }],
                "edges": [{ "from": "missing", "to": "b", "kind": "dependency", "status": "resolved" }]
            },
            "layout": {},
            "diagnostics": []
        });
        assert_eq!(
            validate_response(&dangling),
            Err(ContractError::DanglingEdgeEndpoint {
                from: "missing".to_owned(),
                to: "b".to_owned(),
            })
        );
    }

    #[test]
    fn projects_dependency_direction_and_unresolved_prerequisites() {
        let nodes: HashSet<String> = ["a".to_owned(), "b".to_owned()].into_iter().collect();
        let deps = vec![
            OrgDependency {
                from_task_id: "b".to_owned(),
                to_task_id: "a".to_owned(),
            },
            OrgDependency {
                from_task_id: "b".to_owned(),
                to_task_id: "ghost".to_owned(),
            },
        ];
        let projected = project_dependencies(&nodes, &deps);
        assert_eq!(
            projected.edges,
            vec![GraphEdge {
                from: "a".to_owned(),
                to: "b".to_owned(),
                kind: "dependency".to_owned(),
                status: "resolved".to_owned(),
            }]
        );
        assert_eq!(
            projected.unresolved_by_dependent.get("b"),
            Some(&vec!["ghost".to_owned()])
        );
        assert_eq!(projected.diagnostics.len(), 1);
        assert_eq!(projected.diagnostics[0].code, "unresolved_dependency");
        assert_eq!(projected.diagnostics[0].task_id.as_deref(), Some("b"));
        assert_eq!(projected.diagnostics[0].prerequisite_id.as_deref(), Some("ghost"));
    }

    #[test]
    fn title_uses_unique_non_empty_root_else_change_id() {
        assert_eq!(resolve_change_title("chg-1", &["Single root"]), "Single root");
        assert_eq!(resolve_change_title("chg-1", &["   "]), "chg-1");
        assert_eq!(resolve_change_title("chg-1", &["Root A", "Root B"]), "chg-1");
        assert_eq!(resolve_change_title("chg-1", &[]), "chg-1");
    }

    #[test]
    fn criteria_digest_normalizes_while_revision_preserves_raw_bytes() {
        let lf = "line one\nline two\n";
        let crlf_trailing = "line one   \r\nline two\t\r\n";
        assert_eq!(
            normalize_org_task_criteria(lf),
            normalize_org_task_criteria(crlf_trailing)
        );
        assert_eq!(
            criteria_digest_sha256(lf),
            criteria_digest_sha256(crlf_trailing)
        );
        assert_ne!(
            revision_sha256(lf.as_bytes()),
            revision_sha256(crlf_trailing.as_bytes())
        );
        let with_bom = format!("\u{feff}{lf}");
        assert_ne!(
            revision_sha256(lf.as_bytes()),
            revision_sha256(with_bom.as_bytes())
        );
    }

    #[test]
    fn path_policy_enforces_platform_rules_and_windows_trailing_space_or_dot() {
        assert!(!Platform::Darwin.path_policy().case_sensitive);
        assert!(Platform::Linux.path_policy().case_sensitive);
        assert!(!Platform::Win32.path_policy().case_sensitive);
        assert!(Platform::Win32.path_policy().reject_trailing_space_or_dot);

        assert!(validate_relative_path("tasks/sub/item.org", Platform::Linux.path_policy()).is_ok());
        assert_eq!(
            validate_relative_path("dir /file.org", Platform::Win32.path_policy()),
            Err(PathPolicyError::TrailingSpaceOrDot("dir ".to_owned()))
        );
        assert_eq!(
            validate_relative_path("dir/file.", Platform::Win32.path_policy()),
            Err(PathPolicyError::TrailingSpaceOrDot("file.".to_owned()))
        );
        assert!(validate_relative_path("dir/file.", Platform::Linux.path_policy()).is_ok());
        assert_eq!(
            validate_relative_path("../outside.org", Platform::Darwin.path_policy()),
            Err(PathPolicyError::ParentTraversal)
        );
        assert_eq!(
            validate_relative_path("/etc/passwd", Platform::Darwin.path_policy()),
            Err(PathPolicyError::AbsolutePath)
        );
    }

    #[test]
    fn multiple_candidates_require_explicit_selection() {
        let many = vec!["change-a".to_owned(), "change-b".to_owned()];
        assert_eq!(
            resolve_change_selection(&many, None),
            SourceResolution::Ambiguous(many.clone())
        );
        assert_eq!(
            resolve_change_selection(&many, Some("change-b")),
            SourceResolution::Selected("change-b".to_owned())
        );
        assert_eq!(
            resolve_change_selection(&["only".to_owned()], None),
            SourceResolution::Selected("only".to_owned())
        );
        assert_eq!(resolve_change_selection(&[], None), SourceResolution::Missing);
    }
}
