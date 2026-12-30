use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaKind {
    #[default]
    Image,
    Video,
    Audio,
    Mask,
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecipeLora {
    pub name: String,
    pub strength: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactRecipe {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<ArtifactStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loras: Option<Vec<RecipeLora>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cfg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub created_by: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasArtifact {
    pub id: String,
    pub filename: String,
    pub file_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb_path: Option<String>,
    pub mime_type: String,
    pub media_kind: MediaKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<f64>,
    pub width: u32,
    pub height: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub parent_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask_for_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recipe: Option<ArtifactRecipe>,
    pub created_at: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasNote {
    pub id: String,
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub created_at: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceBoard {
    #[serde(default)]
    pub sections: Vec<CanvasSection>,
    #[serde(default)]
    pub local_only: bool,
    pub id: String,
    pub title: String,
    pub space_dir: String,
    pub scratch_dir: String,
    pub assets_dir: String,
    pub seq: u64,
    pub artifacts: Vec<CanvasArtifact>,
    pub notes: Vec<CanvasNote>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceSummary {
    pub id: String,
    pub title: String,
    pub space_dir: String,
    pub artifact_count: usize,
    pub updated_at: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub custom_acp_providers: Vec<AcpProviderSpec>,
    #[serde(default = "default_acp_id")]
    pub acp_provider_id: String,
    #[serde(default)]
    pub acp_model: String,
    #[serde(default)]
    pub acp_access_mode: AgentAccessMode,
    #[serde(default = "default_effort")]
    pub acp_reasoning_effort: String,
    #[serde(default)]
    pub acp_providers: Vec<AcpProviderStatus>,
    #[serde(default)]
    pub acp_available: bool,
    pub context_guard: crate::settings::ContextGuardConfig,
    #[serde(default)]
    pub harness: crate::settings::HarnessConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub context_window_overrides: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub custom_harness_prompt: String,
    pub accounts: Vec<ProviderAccount>,
    pub agent_profiles: Vec<AgentProfile>,
    pub auto_failover: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_profile_id: Option<String>,
    #[serde(default)]
    pub claude_path: String,
    #[serde(default)]
    pub claude_model: String,
    #[serde(default = "default_effort")]
    pub claude_reasoning_effort: String,
    #[serde(default)]
    pub claude_fast_mode: bool,
    #[serde(default)]
    pub claude_access_mode: AgentAccessMode,
    #[serde(default)]
    pub claude_models: Vec<CodexModelOption>,
    #[serde(default)]
    pub claude_available: bool,
    #[serde(default)]
    pub claude_version: Option<String>,
    #[serde(default)]
    pub agy_path: String,
    #[serde(default)]
    pub agy_model: String,
    #[serde(default = "default_effort")]
    pub agy_reasoning_effort: String,
    #[serde(default)]
    pub agy_access_mode: AgentAccessMode,
    #[serde(default)]
    pub agy_models: Vec<CodexModelOption>,
    #[serde(default)]
    pub agy_available: bool,
    #[serde(default)]
    pub agy_version: Option<String>,
    pub spaces_root: String,
    pub codex_path: String,
    pub codex_model: String,
    #[serde(default = "default_effort")]
    pub codex_reasoning_effort: String,
    #[serde(default)]
    pub codex_fast_mode: bool,
    #[serde(default)]
    pub codex_access_mode: AgentAccessMode,
    #[serde(default)]
    pub codex_models: Vec<CodexModelOption>,
    pub gemini_api_key_configured: bool,
    pub gemini_api_key_hint: Option<String>,
    pub openai_api_key_configured: bool,
    pub openai_api_key_hint: Option<String>,
    pub codex_available: bool,
    pub codex_version: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsUpdate {
    #[serde(default)]
    pub custom_acp_providers: Option<Vec<AcpProviderSpec>>,
    #[serde(default)]
    pub acp_provider_id: Option<String>,
    #[serde(default)]
    pub acp_model: Option<String>,
    #[serde(default)]
    pub acp_access_mode: Option<AgentAccessMode>,
    #[serde(default)]
    pub acp_reasoning_effort: Option<String>,
    pub context_guard: Option<crate::settings::ContextGuardUpdate>,
    #[serde(default)]
    pub harness: Option<crate::settings::HarnessUpdate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_overrides: Option<BTreeMap<String, u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_harness_prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_failover: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_fast_mode: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_access_mode: Option<AgentAccessMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agy_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agy_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agy_reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agy_access_mode: Option<AgentAccessMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spaces_root: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_fast_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex_access_mode: Option<AgentAccessMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gemini_api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub openai_api_key: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionSnapshot {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub section_ids: Vec<String>,
    pub artifact_ids: Vec<String>,
    pub note_ids: Vec<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Move {
    pub id: String,
    pub x: f64,
    pub y: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Generate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide_rev: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<ArtifactStage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    pub prompt: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect_ratio: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_size: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ref_files: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Import {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub media_kind: Option<MediaKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask_for_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recipe: Option<ArtifactRecipe>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStepStatus {
    Pending,
    InProgress,
    Completed,
    Skipped,
    Failed,
}

impl PlanStepStatus {
    pub(crate) fn parse(value: &serde_json::Value) -> Option<Self> {
        match value.as_str()? {
            "pending" => Some(Self::Pending),
            "inProgress" | "in_progress" => Some(Self::InProgress),
            "completed" | "done" => Some(Self::Completed),
            "skipped" => Some(Self::Skipped),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PlanStep {
    pub title: String,
    pub status: PlanStepStatus,
}

impl PlanStep {
    pub(crate) fn snapshot(entries: &serde_json::Value, keys: &[&str]) -> Option<Vec<Self>> {
        let entries = entries.as_array()?;
        let steps: Vec<_> = entries
            .iter()
            .filter_map(|entry| {
                let title = keys.iter().find_map(|key| {
                    entry[*key]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })?;
                Some(Self {
                    title: title.into(),
                    status: PlanStepStatus::parse(&entry["status"])
                        .unwrap_or(PlanStepStatus::Pending),
                })
            })
            .collect();
        (entries.is_empty() || !steps.is_empty()).then_some(steps)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentQuestion {
    pub question: String,
    pub options: Vec<String>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AgentEvent {
    QuestionsAsked {
        run_id: String,
        id: String,
        questions: Vec<AgentQuestion>,
    },
    PlanUpdated {
        run_id: String,
        steps: Vec<PlanStep>,
    },
    #[serde(rename = "user_steered")]
    UserSteered {
        run_id: String,
        text: String,
    },
    Started {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root_run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<AgentProvider>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        profile_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        thread_id: Option<String>,
    },
    Thread {
        run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_id: Option<String>,
        thread_id: String,
    },
    Thinking {
        run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<bool>,
        text: String,
    },
    CommandStart {
        run_id: String,
        id: String,
        command: String,
    },
    CommandEnd {
        run_id: String,
        id: String,
        command: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        exit_code: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output: Option<String>,
    },
    MessageDelta {
        run_id: String,
        text: String,
    },
    MessageDone {
        run_id: String,
        text: String,
    },
    ArtifactPending {
        run_id: String,
        pending_id: String,
        space_dir: String,
        parent_ids: Vec<String>,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        method: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        stage: Option<ArtifactStage>,
    },
    ArtifactPendingProgress {
        run_id: String,
        pending_id: String,
        space_dir: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        percent: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stage: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preview_path: Option<String>,
    },
    ArtifactPendingDone {
        run_id: String,
        pending_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        artifact_id: Option<String>,
    },
    ArtifactCommitted {
        #[serde(skip_serializing_if = "Option::is_none")]
        pending_id: Option<String>,
        run_id: String,
        artifact: CanvasArtifact,
    },
    Finished {
        run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        account_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        thread_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<RunLogUsage>,
    },
    Error {
        run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error_kind: Option<AgentErrorKind>,
        message: String,
    },
}

pub(crate) fn default_acp_id() -> String {
    "opencode".into()
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpProviderSpec {
    pub id: String,
    pub name: String,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub homepage: Option<String>,
    #[serde(default)]
    pub builtin: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcpProviderStatus {
    pub spec: AcpProviderSpec,
    pub available: bool,
    pub resolved_path: Option<String>,
    pub version: Option<String>,
}
pub(crate) fn default_effort() -> String {
    "medium".into()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentAccessMode {
    Default,
    #[serde(alias = "read-only")]
    Plan,
    AcceptEdits,
    #[default]
    #[serde(alias = "workspace-write")]
    Auto,
    FullAccess,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentProvider {
    #[default]
    Codex,
    Antigravity,
    Acp,
    Claude,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelOpenRequestEvent {
    pub space_dir: String,
    pub plugin_id: String,
    pub panel_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SteerResult {
    pub delivered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRunOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_provider_id: Option<String>,
    #[serde(default)]
    pub blind_mode: bool,
    #[serde(default)]
    pub creator_mode: bool,
    #[serde(default)]
    pub extra_images: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_failover: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<RunReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_context: Option<String>,
    pub provider: Option<AgentProvider>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub access_mode: Option<AgentAccessMode>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodexModelOption {
    pub slug: String,
    pub display_name: String,
    pub default_reasoning_effort: String,
    pub reasoning_efforts: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileEntry {
    pub name: String,
    pub relative_path: String,
    pub file_path: String,
    pub scope: String,
    pub mime_type: String,
    pub is_media: bool,
    pub size_bytes: u64,
    pub modified_at: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectionChangedEvent {
    pub space_dir: String,
    pub selection: SelectionSnapshot,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceSkillEntry {
    pub name: String,
    pub path: String,
    pub has_skill_md: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelWindowEvent {
    pub panel_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    pub window_label: String,
    pub open: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceChangedEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    pub space_dir: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FocusArtifactEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_id: Option<String>,
    pub space_dir: String,
    pub artifact_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactStage {
    Draft,
    Final,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunLogCommand {
    pub id: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunLogUsage {
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_output_tokens: Option<u64>,
    pub total_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    pub id: String,
    pub label: String,
    pub used_pct: f64,
    pub remaining_pct: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_minutes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUsage {
    pub provider: AgentProvider,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub windows: Vec<UsageWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthStatus {
    pub provider: AgentProvider,
    pub logged_in: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAuthSnapshot {
    pub codex: ProviderAuthStatus,
    pub antigravity: ProviderAuthStatus,
    pub claude: ProviderAuthStatus,
}
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSnapshot {
    pub codex: ProviderUsage,
    pub antigravity: ProviderUsage,
    pub claude: ProviderUsage,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunLogEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_provider_id: Option<String>,
    #[serde(default)]
    pub blind_mode: bool,
    #[serde(default)]
    pub creator_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<RunReference>,
    pub run_id: String,
    pub space_dir: String,
    pub provider: AgentProvider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_mode: Option<AgentAccessMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    pub prompt: String,
    pub selected_artifact_ids: Vec<String>,
    pub selected_note_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub selected_section_ids: Vec<String>,
    pub status: String,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Vec<PlanStep>>,
    pub thinking: Vec<String>,
    pub commands: Vec<RunLogCommand>,
    pub committed_artifact_ids: Vec<String>,
    pub response_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<RunLogUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginFieldKind {
    Text,
    Path,
    Folder,
    Number,
    Boolean,
    Select,
    Loras,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginFieldOption {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide_id: Option<String>,
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginFieldSchema {
    pub key: String,
    pub label: String,
    pub kind: PluginFieldKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<serde_json::Value>,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<PluginFieldOption>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginGeneratorSpec {
    #[serde(default)]
    pub cloud: bool,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub prompt_guides: HashMap<String, PromptGuideSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_guide: Option<PromptGuideSpec>,
    #[serde(default = "default_true")]
    pub available: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepted_reference_kinds: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_references: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_group: Option<String>,
    pub model_id: String,
    pub plugin_id: String,
    pub generator_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub media_kind: MediaKind,
    #[serde(default)]
    pub supports_references: bool,
    #[serde(default)]
    pub supports_mask: bool,
    #[serde(default)]
    pub params_schema: Vec<PluginFieldSchema>,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginActionSpec {
    #[serde(default)]
    pub read_only: bool,
    #[serde(default = "default_true")]
    pub touches_media: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_group: Option<String>,
    pub id: String,
    pub label: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params_schema: Vec<PluginFieldSchema>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginDoctorCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginStatus {
    Idle,
    Running,
    #[default]
    Stopped,
    Disabled,
    Unsupported,
    Error,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPanelSpec {
    pub id: String,
    pub plugin_id: String,
    pub panel_id: String,
    pub title: String,
    pub entry: String,
    pub min_width: Option<u32>,
    pub min_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peer_plugins: Vec<String>,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginWidgetSlot {
    TopbarLeft,
    #[default]
    TopbarRight,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWidgetPopover {
    pub entry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginWidgetSpec {
    pub id: String,
    pub plugin_id: String,
    pub widget_id: String,
    pub title: String,
    pub entry: String,
    pub slot: PluginWidgetSlot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub popover: Option<PluginWidgetPopover>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginActivation {
    #[default]
    OnDemand,
    Eager,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginCardTarget {
    Image,
    Video,
    Audio,
    Mask,
    Note,
    Section,
    Any,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginCardActionMode {
    #[default]
    Action,
    Panel,
    Prompt,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginCardActionSpec {
    pub id: String,
    #[serde(default)]
    pub plugin_id: String,
    #[serde(default)]
    pub action_id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub targets: Vec<PluginCardTarget>,
    #[serde(default)]
    pub multi_select: bool,
    #[serde(default)]
    pub mode: PluginCardActionMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backend_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panel_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt_template: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginThemeBase {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginThemePreview {
    pub bg: String,
    pub tile: String,
    pub rim: String,
    pub ink: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginThemeSpec {
    pub id: String,
    #[serde(default)]
    pub plugin_id: String,
    #[serde(default)]
    pub theme_id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default)]
    pub base: PluginThemeBase,
    pub tokens: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<PluginThemePreview>,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub card_renderers: Vec<PluginCardRendererSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slash_commands: Vec<PluginSlashCommandSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub composer_controls: Vec<PluginComposerControlSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<PluginHookSpec>,

    #[serde(default)]
    pub activation: PluginActivation,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub card_actions: Vec<PluginCardActionSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<PluginThemeSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub widgets: Vec<PluginWidgetSpec>,
    #[serde(default)]
    pub reload_seq: u64,
    #[serde(default)]
    pub panels: Vec<PluginPanelSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_timeout_secs: Option<u64>,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub path: String,
    pub enabled: bool,
    pub supported: bool,
    pub status: PluginStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub settings_schema: Vec<PluginFieldSchema>,
    #[serde(default)]
    pub config: serde_json::Value,
    #[serde(default)]
    pub generators: Vec<PluginGeneratorSpec>,
    #[serde(default)]
    pub actions: Vec<PluginActionSpec>,
    #[serde(default)]
    pub doctor: Vec<PluginDoctorCheck>,
    pub healthy: bool,
}

#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginProgressEvent {
    pub plugin_id: String,
    pub job_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_id: Option<String>,
    pub space_dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_path: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptGuideSpec {
    pub id: String,
    pub revision: String,
    pub summary: String,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginDocSnapshot {
    pub plugin_id: String,
    pub path: String,
    pub content: String,
    pub revision: String,
    pub modified_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginDocChangedEvent {
    pub space_dir: String,
    pub plugin_id: String,
    pub path: String,
    pub revision: String,
    pub content: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuBusyEvent {
    pub busy: bool,
    pub resource_group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_plugin_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelDiagnosticsReport {
    pub space_dir: String,
    pub plugin_id: String,
    pub panel_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_path: Option<String>,
    pub ok: bool,
    pub errors: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uniforms: Option<serde_json::Value>,
    pub updated_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PanelSnapshotRequestEvent {
    pub request_id: String,
    pub space_dir: String,
    pub plugin_id: String,
    pub panel_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginPanelSessionInfo {
    pub panel_url: String,
    pub media_base_url: String,
    pub commit_url: String,
    pub snapshot_url: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CanvasSection {
    pub id: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReference {
    pub alias: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit: Option<bool>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScratchEntry {
    pub name: String,
    pub relative_path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub file_count: u64,
    pub modified_at: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct SpaceStorageSummary {
    pub thumbs_bytes: u64,
    pub thumbs_count: u64,
    pub orphan_thumbs_bytes: u64,
    pub orphan_thumbs_count: u64,
    pub plugin_jobs_bytes: u64,
    pub plugin_jobs_count: u64,
    pub duplicate_scratch_paths: Vec<String>,
    pub duplicate_scratch_bytes: u64,
    pub compressible_assets: Vec<CompressibleAsset>,
    pub space_dir: String,
    pub total_bytes: u64,
    pub assets_bytes: u64,
    pub assets_count: u64,
    pub scratch_bytes: u64,
    pub scratch_count: u64,
    pub runs_bytes: u64,
    pub scratch_entries: Vec<ScratchEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalInfo {
    pub id: String,
    pub shell: String,
    pub cwd: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalDataEvent {
    pub id: String,
    pub data: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalExitEvent {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccount {
    pub id: String,
    pub provider: AgentProvider,
    pub label: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_default: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acp_provider_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    pub id: String,
    pub name: String,
    pub provider: AgentProvider,
    pub model: String,
    pub reasoning_effort: String,
    pub access_mode: AgentAccessMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fast_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountAuthStatus {
    pub account_id: String,
    pub label: String,
    #[serde(flatten)]
    pub auth: ProviderAuthStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderAccountUsage {
    pub account_id: String,
    pub label: String,
    #[serde(flatten)]
    pub usage: ProviderUsage,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentErrorKind {
    Quota,
    Auth,
    ResumeMissing,
    Cancelled,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SkillScope {
    Global,
    Space,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillEntry {
    pub slug: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub scope: SkillScope,
    pub path: String,
    pub has_skill_md: bool,
    pub enabled: bool,
    pub overrides_global: bool,
    pub file_count: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillDetail {
    pub entry: SkillEntry,
    pub content: String,
    pub files: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalSkillSource {
    pub id: String,
    pub label: String,
    pub path: String,
    pub skill_count: usize,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessPreview {
    pub fresh_chars: usize,
    pub fresh_est_tokens: usize,
    pub resumed_chars: usize,
    pub resumed_est_tokens: usize,
    pub default_core_prompt: String,
    pub rendered_fresh: String,
    pub rendered_resumed: String,
    pub layers: Vec<HarnessLayer>,
    pub isolation: Vec<ProviderIsolationStatus>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HarnessLayer {
    pub id: String,
    pub title: String,
    pub description: String,
    pub enabled: bool,
    pub configurable: bool,
    pub delivery: String,
    pub chars: usize,
    pub est_tokens: usize,
    pub content: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderIsolationStatus {
    pub provider: AgentProvider,
    pub isolated: bool,
    pub summary: String,
    pub details: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressibleAsset {
    pub artifact_id: String,
    pub filename: String,
    pub media_kind: MediaKind,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub estimated_saved_bytes: u64,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CacheCleanupOptions {
    pub remove_duplicate_scratch: bool,
    pub prune_orphan_thumbs: bool,
    pub clear_plugin_jobs: bool,
}
#[derive(Default, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum ImageMode {
    #[default]
    WebpHigh,
    WebpLossless,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressAssetsRequest {
    pub artifact_ids: Vec<String>,
    #[serde(default)]
    pub image_mode: ImageMode,
    pub video_crf: Option<u8>,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressAssetsResult {
    pub processed: u64,
    pub compressed: u64,
    pub skipped: u64,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub saved_bytes: u64,
    pub errors: Vec<String>,
    pub summary: SpaceStorageSummary,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEntry {
    pub id: String,
    pub name: String,
    pub is_local: bool,
    pub server_id: String,
    pub platform: String,
    pub hostname: String,
    pub version: String,
    pub status: HostStatus,
    pub transport: HostTransport,
    pub gpu_busy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direct_urls: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paired_at: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEventEnvelope {
    pub host_id: String,
    pub event: String,
    pub payload: serde_json::Value,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyInfo {
    pub base_url: String,
    pub nonce: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairedClientInfo {
    pub client_id: String,
    pub name: String,
    pub platform: String,
    pub public_key_fingerprint: String,
    pub paired_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDaemonStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_connected: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_secret_configured: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub enabled: bool,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_addr: Option<String>,
    pub direct_urls: Vec<String>,
    pub daemon_pub_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    pub paired_clients: Vec<PairedClientInfo>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingOfferResponse {
    pub offer_uri: String,
    pub expires_at: String,
    pub direct_urls: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum HostStatus {
    Online,
    Connecting,
    Offline,
    Error,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum HostTransport {
    Local,
    Direct,
    Relay,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginCardRendererMatch {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media_kinds: Vec<MediaKind>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mime_types: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extensions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipe_plugin_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipe_methods: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginCardRendererSpec {
    pub id: String,
    #[serde(default)]
    pub plugin_id: String,
    #[serde(default)]
    pub renderer_id: String,
    pub title: String,
    pub entry: String,
    pub r#match: PluginCardRendererMatch,
    #[serde(default)]
    pub priority: i32,
    #[serde(default)]
    pub interactive: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginCardRendererSessionInfo {
    pub renderer_url: String,
    pub media_base_url: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PluginSlashCommandMode {
    Prompt,
    Action,
    Panel,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginSlashCommandSpec {
    pub id: String,
    #[serde(default)]
    pub plugin_id: String,
    #[serde(default)]
    pub command_id: String,
    pub name: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argument_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub mode: PluginSlashCommandMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_template: Option<String>,
    #[serde(default = "default_true")]
    pub auto_send: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PluginComposerControlKind {
    Toggle,
    Select,
    Action,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginComposerControlOption {
    pub value: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_prefix: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginComposerControlSpec {
    pub id: String,
    #[serde(default)]
    pub plugin_id: String,
    #[serde(default)]
    pub control_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tooltip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub kind: PluginComposerControlKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<String>,
    #[serde(default)]
    pub default_enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<PluginComposerControlOption>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Copy, Eq)]
#[serde(rename_all = "camelCase")]
pub enum PluginHookEvent {
    BeforeCommit,
    AfterGenerate,
    OnSelectionChange,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PluginHookSpec {
    pub id: String,
    #[serde(default)]
    pub plugin_id: String,
    #[serde(default)]
    pub hook_id: String,
    pub event: PluginHookEvent,
    pub action: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media_kinds: Vec<MediaKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<i64>,
}
