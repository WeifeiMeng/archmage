use crate::{
    agent::AgentInstance,
    error::{Error, Result},
    store::Store,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

pub const CAPABILITY_KEYS: [&str; 4] = ["designer", "coder", "tester", "reviewer"];
pub const BUILTIN_PROMPT_VERSION: &str = "v1";
pub const GUIDANCE_NOTE: &str = "The listed Skills and Tools are role guidance for the Agent, not an availability or permission guarantee. Use them when actually available and relevant; do not claim a missing capability was used.";

pub(crate) fn is_custom_capability_key(key: &str) -> bool {
    key.strip_prefix("custom-")
        .is_some_and(|id| id.len() == 36 && uuid::Uuid::try_parse(id).is_ok())
}

fn default_prompt_version() -> String {
    BUILTIN_PROMPT_VERSION.into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityGuidance {
    pub name: String,
    pub purpose: String,
}

fn validate_guidance(label: &str, entries: &[CapabilityGuidance]) -> Result<()> {
    if entries.len() > 16 {
        return Err(Error::Preflight(format!(
            "capability {label} exceeds 16 entries"
        )));
    }
    let mut names = HashSet::new();
    for entry in entries {
        let name = entry.name.trim();
        if name.is_empty()
            || name.chars().count() > 80
            || entry.purpose.trim().is_empty()
            || entry.purpose.chars().count() > 500
        {
            return Err(Error::Preflight(format!(
                "capability {label} name or purpose is invalid"
            )));
        }
        if !names.insert(name.to_lowercase()) {
            return Err(Error::Preflight(format!(
                "capability {label} contains duplicate names"
            )));
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityIcon {
    #[default]
    Default,
    Wand,
    Code,
    Flask,
    Shield,
    Compass,
    Search,
    File,
    Terminal,
    Chart,
    Lightbulb,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceAccess {
    #[default]
    ReadOnly,
    WorkspaceWrite,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomCapabilityInput {
    pub display_name: String,
    pub description: String,
    #[serde(default)]
    pub icon: Option<CapabilityIcon>,
    pub agent_instance_id: String,
    #[serde(default)]
    pub workspace_access: WorkspaceAccess,
}

impl CustomCapabilityInput {
    pub fn validate(&self) -> Result<()> {
        validate_metadata(&self.display_name, &self.description)?;
        validate_custom_description(&self.description)?;
        validate_binding(&self.agent_instance_id, 0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityConfiguration {
    pub key: String,
    pub display_name: String,
    #[serde(default)]
    pub icon: CapabilityIcon,
    pub description: String,
    pub extra_instructions: String,
    #[serde(default)]
    pub skills: Vec<CapabilityGuidance>,
    #[serde(default)]
    pub tools: Vec<CapabilityGuidance>,
    pub agent_instance_id: String,
    pub revision: i64,
    #[serde(default = "default_prompt_version")]
    pub prompt_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_access: Option<WorkspaceAccess>,
}

impl CapabilityConfiguration {
    pub fn legacy_default(key: &str, agent_instance_id: String) -> Self {
        let (display_name, description) = match key {
            "designer" => ("Designer", "分析目标，设计实现方案与验收标准"),
            "coder" => ("Coder", "根据设计完成代码实现"),
            "tester" => ("Tester", "自主选择测试方式并验证结果"),
            "reviewer" => ("Reviewer", "审查实现与测试结果"),
            _ => (key, ""),
        };
        Self {
            key: key.into(),
            display_name: display_name.into(),
            icon: CapabilityIcon::default(),
            description: description.into(),
            extra_instructions: String::new(),
            skills: Vec::new(),
            tools: Vec::new(),
            agent_instance_id,
            revision: 0,
            prompt_version: default_prompt_version(),
            workspace_access: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityConfigurationInput {
    pub key: String,
    pub display_name: String,
    /// Older clients can omit the field. `Default` restores the role's icon.
    #[serde(default)]
    pub icon: Option<CapabilityIcon>,
    pub description: String,
    pub extra_instructions: String,
    #[serde(default)]
    pub skills: Vec<CapabilityGuidance>,
    #[serde(default)]
    pub tools: Vec<CapabilityGuidance>,
    pub agent_instance_id: String,
    pub revision: i64,
}

impl CapabilityConfigurationInput {
    pub fn validate(&self) -> Result<()> {
        if !CAPABILITY_KEYS.contains(&self.key.as_str()) && !is_custom_capability_key(&self.key) {
            return Err(Error::Preflight(format!(
                "unknown capability: {}",
                self.key
            )));
        }
        validate_metadata(&self.display_name, &self.description)?;
        if self.extra_instructions.chars().count() > 8_000 {
            return Err(Error::Preflight(
                "capability extra instructions exceed 8000 characters".into(),
            ));
        }
        if is_custom_capability_key(&self.key) {
            validate_custom_description(&self.description)?;
        }
        validate_guidance("skills", &self.skills)?;
        validate_guidance("tools", &self.tools)?;
        validate_binding(&self.agent_instance_id, self.revision)
    }
}

fn validate_metadata(display_name: &str, description: &str) -> Result<()> {
    if display_name.trim().is_empty() || display_name.chars().count() > 80 {
        return Err(Error::Preflight(
            "capability display name must be 1–80 characters".into(),
        ));
    }
    if description.chars().count() > 500 {
        return Err(Error::Preflight(
            "capability description exceeds 500 characters".into(),
        ));
    }
    Ok(())
}

fn validate_custom_description(description: &str) -> Result<()> {
    if description.trim().is_empty() {
        return Err(Error::Preflight(
            "custom capability requires a description of its responsibilities".into(),
        ));
    }
    Ok(())
}

fn validate_binding(agent_instance_id: &str, revision: i64) -> Result<()> {
    if agent_instance_id.trim().is_empty() || revision < 0 {
        return Err(Error::Preflight(
            "capability binding or revision is invalid".into(),
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopologyEdge {
    pub from: &'static str,
    pub to: &'static str,
    pub kind: &'static str,
}

pub fn topology_edges() -> Vec<TopologyEdge> {
    vec![
        TopologyEdge {
            from: "designer",
            to: "coder",
            kind: "execution",
        },
        TopologyEdge {
            from: "coder",
            to: "tester",
            kind: "execution",
        },
        TopologyEdge {
            from: "tester",
            to: "reviewer",
            kind: "execution",
        },
        TopologyEdge {
            from: "designer",
            to: "tester",
            kind: "context",
        },
        TopologyEdge {
            from: "designer",
            to: "reviewer",
            kind: "context",
        },
        TopologyEdge {
            from: "coder",
            to: "reviewer",
            kind: "context",
        },
    ]
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityManagementSnapshot {
    pub configurations: Vec<CapabilityConfiguration>,
    pub instances: Vec<AgentInstance>,
    pub edges: Vec<TopologyEdge>,
}

#[derive(Clone)]
pub struct CapabilityService {
    data_root: PathBuf,
}

impl CapabilityService {
    pub fn new(data_root: PathBuf) -> Self {
        Self { data_root }
    }

    fn store(&self) -> Result<Store> {
        Store::open(&self.data_root.join("archmage.db"))
    }

    pub fn snapshot(&self) -> Result<CapabilityManagementSnapshot> {
        let store = self.store()?;
        Ok(CapabilityManagementSnapshot {
            configurations: store.capability_configurations()?,
            instances: store.agent_instances()?,
            edges: topology_edges(),
        })
    }

    pub fn save(
        &self,
        input: &CapabilityConfigurationInput,
    ) -> Result<CapabilityManagementSnapshot> {
        self.save_with_workspace_access(input, None)
    }

    pub fn save_with_workspace_access(
        &self,
        input: &CapabilityConfigurationInput,
        workspace_access: Option<WorkspaceAccess>,
    ) -> Result<CapabilityManagementSnapshot> {
        self.store()?
            .save_capability_configuration_with_workspace_access(input, workspace_access)?;
        self.snapshot()
    }

    pub fn create(&self, input: &CustomCapabilityInput) -> Result<CapabilityConfiguration> {
        self.store()?.create_custom_capability(input)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapabilityKind {
    Designer,
    Coder,
    Tester,
    Reviewer,
}

impl CapabilityKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Designer => "designer",
            Self::Coder => "coder",
            Self::Tester => "tester",
            Self::Reviewer => "reviewer",
        }
    }

    pub fn prompt(self) -> &'static str {
        match self {
            Self::Designer => include_str!("../capabilities/v1/designer.md"),
            Self::Coder => include_str!("../capabilities/v1/coder.md"),
            Self::Tester => include_str!("../capabilities/v1/tester.md"),
            Self::Reviewer => include_str!("../capabilities/v1/reviewer.md"),
        }
    }
    pub fn schema(self) -> &'static str {
        match self {
            Self::Designer => include_str!("../capabilities/v1/designer.schema.json"),
            Self::Coder => include_str!("../capabilities/v1/coder.schema.json"),
            Self::Tester => include_str!("../capabilities/v1/tester.schema.json"),
            Self::Reviewer => include_str!("../capabilities/v1/reviewer.schema.json"),
        }
    }
}
