//! Modello di dominio (§4): radici del workspace, gruppi, progetti, servizi, target
//! Docker e stato di salute con aggregazione verso l'alto.
//!
//! Fase 1: entità del workspace. Job, step, report e sessioni AI arrivano nelle fasi 3–5.

pub mod docker;
pub mod git;
pub mod health;
pub mod overrides;
pub mod tree;

pub use docker::{
    BuildArg, BuildArgSetting, DockerConfigView, DockerDefaults, DockerServiceInfo, DockerSettings,
    DockerTarget, DockerTargetSource, EffectiveBuildArg, ImageOverride, ResolvedTarget,
    SettingSource, TargetPreview,
};
pub use git::{GitStatus, GithubRepo, service_health};
pub use health::{Health, HealthCounts, HealthReason, HealthSummary};
pub use overrides::{
    Exclusion, ExclusionView, GroupRecord, HealthChange, ManualProjectRecord, NodeHealthUpdate,
    OrphanReason, OverrideAction, OverrideOutcome, OverrideSet, OverrideTarget, OverridesView,
    ProjectOverride, ProjectOverrideView, ServiceHealthUpdate, ServiceOverride,
    ServiceOverrideView, TreeChange, TreeChangeReason, WorkspaceEvent, group_id, manual_project_id,
    parse_group_id, parse_manual_project_id,
};
pub use tree::{
    DEFAULT_MAX_DEPTH, GroupNode, MAX_SCAN_DEPTH, NameSource, ProjectNode, ProjectOrigin, RootNode,
    ScanOptions, ServiceNode, WorkspaceRoot, WorkspaceTree,
};
