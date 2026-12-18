//! Host-selected permissions for task effects.
//!
//! The mode is resolved by the CLI from per-user settings. Model output,
//! workspace files, provider settings, and checkpoints cannot select it.

/// The permission profile selected by a user for a task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PermissionMode {
    /// Ask before effects that exceed bounded workspace authority.
    Ask,
    /// Automatically allow bounded workspace effects and the fixed offline process profile.
    RiskBased,
    /// Direct host process execution after explicit, task-level user confirmation.
    FullAccess,
}

// The architecture guard does not inspect the enum's `#[default]` variant attribute.
#[allow(clippy::derivable_impls)]
impl Default for PermissionMode {
    fn default() -> Self {
        Self::Ask
    }
}

impl PermissionMode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::RiskBased => "risk-based",
            Self::FullAccess => "full-access",
        }
    }

    pub(crate) const fn display_name(self) -> &'static str {
        match self {
            Self::Ask => "Ask",
            Self::RiskBased => "Risk-based approval",
            Self::FullAccess => "Full Access",
        }
    }

    /// Parse a user-visible permission name. Full Access is a saved preference only;
    /// each task must obtain its own trusted confirmation before provider startup.
    pub(crate) fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "ask" => Ok(Self::Ask),
            "risk-based" => Ok(Self::RiskBased),
            "full-access" => Ok(Self::FullAccess),
            _ => Err("permission mode must be ask, risk-based, or full-access"),
        }
    }
}

/// Codex-compatible approval policy, kept independent from OS sandbox selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ApprovalPolicy {
    UnlessTrusted,
    OnRequest,
    Granular(GranularApprovalPolicy),
    Never,
}

#[allow(clippy::derivable_impls)]
impl Default for ApprovalPolicy {
    fn default() -> Self {
        Self::OnRequest
    }
}

impl ApprovalPolicy {
    /// One representative value for each Codex approval-policy variant.
    pub(crate) const ALL: [Self; 4] = [
        Self::UnlessTrusted,
        Self::OnRequest,
        Self::Granular(GranularApprovalPolicy {
            sandbox_approval: true,
            rules: true,
            skill_approval: true,
            request_permissions: true,
            mcp_elicitations: true,
        }),
        Self::Never,
    ];

    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::UnlessTrusted => "untrusted",
            Self::OnRequest => "on-request",
            Self::Granular(_) => "granular",
            Self::Never => "never",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "untrusted" => Ok(Self::UnlessTrusted),
            "on-request" => Ok(Self::OnRequest),
            "never" => Ok(Self::Never),
            "granular" => Ok(Self::ALL[2]),
            "granular:none" => Ok(Self::Granular(GranularApprovalPolicy::default())),
            _ => {
                let Some(categories) = value.strip_prefix("granular:") else {
                    return Err(
                        "approval policy must be untrusted, on-request, granular, or never",
                    );
                };
                let mut policy = GranularApprovalPolicy::default();
                let mut seen = std::collections::HashSet::new();
                for category in categories.split(',') {
                    if !seen.insert(category) {
                        return Err("granular approval categories cannot be repeated");
                    }
                    match category {
                        "sandbox_approval" => policy.sandbox_approval = true,
                        "rules" => policy.rules = true,
                        "skill_approval" => policy.skill_approval = true,
                        "request_permissions" => policy.request_permissions = true,
                        "mcp_elicitations" => policy.mcp_elicitations = true,
                        _ => return Err("unknown granular approval category"),
                    }
                }
                Ok(Self::Granular(policy))
            }
        }
    }
}

/// Per-category prompts exposed by Codex's granular approval policy.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct GranularApprovalPolicy {
    pub(crate) sandbox_approval: bool,
    pub(crate) rules: bool,
    pub(crate) skill_approval: bool,
    pub(crate) request_permissions: bool,
    pub(crate) mcp_elicitations: bool,
}

/// Codex-compatible filesystem sandbox selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

#[allow(clippy::derivable_impls)]
impl Default for SandboxMode {
    fn default() -> Self {
        Self::ReadOnly
    }
}

impl SandboxMode {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::DangerFullAccess => "danger-full-access",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "read-only" => Ok(Self::ReadOnly),
            "workspace-write" => Ok(Self::WorkspaceWrite),
            "danger-full-access" => Ok(Self::DangerFullAccess),
            _ => Err("sandbox mode must be read-only, workspace-write, or danger-full-access"),
        }
    }
}

/// Network reachability is selected separately from filesystem access.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum NetworkPolicy {
    Restricted,
    Enabled,
}

#[allow(clippy::derivable_impls)]
impl Default for NetworkPolicy {
    fn default() -> Self {
        Self::Restricted
    }
}

impl NetworkPolicy {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Restricted => "restricted",
            Self::Enabled => "enabled",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self, &'static str> {
        match value {
            "restricted" => Ok(Self::Restricted),
            "enabled" => Ok(Self::Enabled),
            _ => Err("network policy must be restricted or enabled"),
        }
    }
}

/// Optional host-selected limits. `None` leaves that resource governed by the selected
/// reference profile and the host's own policy; no additional cgroup requirement is implied.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct ProcessResourceLimits {
    pub(crate) timeout_ms: Option<u64>,
    pub(crate) output_bytes: Option<usize>,
    pub(crate) cpu_ms: Option<u64>,
    pub(crate) memory_bytes: Option<u64>,
    pub(crate) process_count: Option<u64>,
}

/// Resource policy is independent from approval and sandbox policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ProcessResourcePolicy {
    ReferenceDefaults,
    #[allow(dead_code)] // Host-selected limits will use the shared native process contract.
    HostSelected(ProcessResourceLimits),
}

#[allow(clippy::derivable_impls)]
impl Default for ProcessResourcePolicy {
    fn default() -> Self {
        Self::ReferenceDefaults
    }
}

/// The shared task policy presented to Runtime, Harness and the native backend.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct TaskExecutionPolicy {
    pub(crate) approval: ApprovalPolicy,
    pub(crate) sandbox: SandboxMode,
    pub(crate) network: NetworkPolicy,
    pub(crate) resources: ProcessResourcePolicy,
}

impl Default for TaskExecutionPolicy {
    fn default() -> Self {
        Self {
            approval: ApprovalPolicy::OnRequest,
            sandbox: SandboxMode::ReadOnly,
            network: NetworkPolicy::Restricted,
            resources: ProcessResourcePolicy::ReferenceDefaults,
        }
    }
}

impl TaskExecutionPolicy {
    pub(crate) fn from_legacy_mode(mode: PermissionMode) -> Self {
        let (approval, sandbox) = match mode {
            PermissionMode::Ask => (ApprovalPolicy::OnRequest, SandboxMode::WorkspaceWrite),
            PermissionMode::RiskBased => (
                ApprovalPolicy::Granular(GranularApprovalPolicy::default()),
                SandboxMode::WorkspaceWrite,
            ),
            PermissionMode::FullAccess => {
                (ApprovalPolicy::OnRequest, SandboxMode::DangerFullAccess)
            }
        };
        Self {
            approval,
            sandbox,
            network: if sandbox == SandboxMode::DangerFullAccess {
                NetworkPolicy::Enabled
            } else {
                NetworkPolicy::Restricted
            },
            resources: ProcessResourcePolicy::ReferenceDefaults,
        }
    }

    pub(crate) fn validate(self) -> Result<(), &'static str> {
        match self.network {
            NetworkPolicy::Restricted | NetworkPolicy::Enabled => {}
        }
        if let ProcessResourcePolicy::HostSelected(limits) = self.resources {
            if limits.timeout_ms == Some(0)
                || limits.output_bytes == Some(0)
                || limits.cpu_ms == Some(0)
                || limits.memory_bytes == Some(0)
                || limits.process_count == Some(0)
            {
                return Err("explicit process resource limits must be greater than zero");
            }
        }
        if self.sandbox == SandboxMode::DangerFullAccess
            && self.network == NetworkPolicy::Restricted
        {
            return Err("danger-full-access has unrestricted networking in the reference policy");
        }
        Ok(())
    }
}

pub(crate) fn decide_with_execution_policy(
    policy: TaskExecutionPolicy,
    effect: EffectClass,
    trusted_project: bool,
) -> PermissionDecision {
    match effect {
        EffectClass::Workspace | EffectClass::SandboxedProcess | EffectClass::TaskControl => {
            PermissionDecision::Allow
        }
        EffectClass::WorkspaceMutation if policy.sandbox == SandboxMode::ReadOnly => {
            PermissionDecision::Deny
        }
        EffectClass::WorkspaceMutation => PermissionDecision::Allow,
        EffectClass::FullAccessHostProcess if policy.sandbox == SandboxMode::DangerFullAccess => {
            PermissionDecision::Allow
        }
        EffectClass::FullAccessHostProcess => PermissionDecision::Unavailable,
        EffectClass::FixedOfflineProcess | EffectClass::SandboxEscalation => {
            granular_decision(policy.approval, trusted_project, |p| p.sandbox_approval)
        }
        EffectClass::RulePrompt => granular_decision(policy.approval, trusted_project, |p| p.rules),
        EffectClass::SkillScript => {
            granular_decision(policy.approval, trusted_project, |p| p.skill_approval)
        }
        EffectClass::PermissionRequest => {
            granular_decision(policy.approval, trusted_project, |p| p.request_permissions)
        }
        EffectClass::McpElicitation => {
            granular_decision(policy.approval, trusted_project, |p| p.mcp_elicitations)
        }
        EffectClass::ExternalOrUnclassified => {
            granular_decision(policy.approval, trusted_project, |p| {
                p.sandbox_approval || p.rules
            })
        }
        EffectClass::Unsupported => PermissionDecision::Deny,
    }
}

fn granular_decision(
    approval: ApprovalPolicy,
    trusted_project: bool,
    category_enabled: impl FnOnce(GranularApprovalPolicy) -> bool,
) -> PermissionDecision {
    match approval {
        ApprovalPolicy::UnlessTrusted if trusted_project => PermissionDecision::Allow,
        ApprovalPolicy::UnlessTrusted | ApprovalPolicy::OnRequest => PermissionDecision::Ask,
        ApprovalPolicy::Granular(policy) if category_enabled(policy) => PermissionDecision::Ask,
        ApprovalPolicy::Granular(_) | ApprovalPolicy::Never => PermissionDecision::Deny,
    }
}

/// Risk class from the host-owned action vocabulary, never model descriptions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)] // Pinned Codex categories enter as affected Runtime contracts are integrated.
pub(crate) enum EffectClass {
    Workspace,
    WorkspaceMutation,
    FixedOfflineProcess,
    SandboxedProcess,
    FullAccessHostProcess,
    ExternalOrUnclassified,
    SandboxEscalation,
    RulePrompt,
    SkillScript,
    PermissionRequest,
    McpElicitation,
    TaskControl,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PermissionDecision {
    Allow,
    Ask,
    Deny,
    Unavailable,
}

/// Resolve registered CLI operations through the same host-owned registry metadata used by
/// provider tool declarations. Missing metadata is treated as a risky external effect.
pub(crate) fn classify_registered_operation(name: &str) -> EffectClass {
    use crate::tools::registry::EffectClass as RegisteredEffect;

    match crate::tools::registry::effect_class_for(name) {
        Some(RegisteredEffect::ReadOnlyWorkspaceAccess) => EffectClass::Workspace,
        Some(RegisteredEffect::WorkspaceMutation) => EffectClass::WorkspaceMutation,
        Some(RegisteredEffect::FixedSandboxedOfflineCargoTest) => EffectClass::FixedOfflineProcess,
        Some(
            RegisteredEffect::SandboxedOfflineReadOnlyExec
            | RegisteredEffect::SandboxedIsolatedLoopbackReadOnlyExec
            | RegisteredEffect::SandboxedManagedConnectReadOnlyExec,
        ) => EffectClass::ExternalOrUnclassified,
        Some(RegisteredEffect::FullAccessHostProcess) => EffectClass::FullAccessHostProcess,
        Some(RegisteredEffect::ExecCommand) => EffectClass::SandboxedProcess,
        None => EffectClass::ExternalOrUnclassified,
    }
}

/// Decide whether the trusted host can dispatch an action under the selected mode.
pub(crate) fn decide(mode: PermissionMode, effect: EffectClass) -> PermissionDecision {
    match effect {
        EffectClass::Workspace
        | EffectClass::WorkspaceMutation
        | EffectClass::SandboxedProcess
        | EffectClass::TaskControl => PermissionDecision::Allow,
        EffectClass::FullAccessHostProcess if mode == PermissionMode::FullAccess => {
            PermissionDecision::Allow
        }
        EffectClass::FullAccessHostProcess => PermissionDecision::Unavailable,
        EffectClass::ExternalOrUnclassified if mode == PermissionMode::FullAccess => {
            PermissionDecision::Unavailable
        }
        EffectClass::FixedOfflineProcess if mode == PermissionMode::RiskBased => {
            PermissionDecision::Allow
        }
        EffectClass::FixedOfflineProcess | EffectClass::ExternalOrUnclassified => {
            PermissionDecision::Ask
        }
        EffectClass::SandboxEscalation
        | EffectClass::RulePrompt
        | EffectClass::SkillScript
        | EffectClass::PermissionRequest
        | EffectClass::McpElicitation => PermissionDecision::Ask,
        EffectClass::Unsupported => PermissionDecision::Deny,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        classify_registered_operation, decide, ApprovalPolicy, EffectClass, GranularApprovalPolicy,
        NetworkPolicy, PermissionDecision, PermissionMode, ProcessResourcePolicy, SandboxMode,
        TaskExecutionPolicy,
    };

    #[test]
    fn codex_approval_sandbox_network_and_resource_policy_are_independent_axes() {
        let defaults = TaskExecutionPolicy::default();
        assert_eq!(defaults.approval, ApprovalPolicy::OnRequest);
        assert_eq!(defaults.sandbox, SandboxMode::ReadOnly);
        assert_eq!(defaults.network, NetworkPolicy::Restricted);
        assert_eq!(defaults.resources, ProcessResourcePolicy::ReferenceDefaults);
        assert_eq!(
            super::decide_with_execution_policy(defaults, EffectClass::WorkspaceMutation, false,),
            PermissionDecision::Deny,
            "read-only policy must deny registered workspace mutations"
        );
        assert_eq!(
            super::decide_with_execution_policy(
                TaskExecutionPolicy {
                    sandbox: SandboxMode::WorkspaceWrite,
                    ..defaults
                },
                EffectClass::WorkspaceMutation,
                false,
            ),
            PermissionDecision::Allow
        );

        assert_eq!(
            ApprovalPolicy::ALL,
            [
                ApprovalPolicy::UnlessTrusted,
                ApprovalPolicy::OnRequest,
                ApprovalPolicy::Granular(GranularApprovalPolicy {
                    sandbox_approval: true,
                    rules: true,
                    skill_approval: true,
                    request_permissions: true,
                    mcp_elicitations: true,
                }),
                ApprovalPolicy::Never,
            ]
        );
        assert_eq!(
            [
                SandboxMode::parse("read-only").unwrap(),
                SandboxMode::parse("workspace-write").unwrap(),
                SandboxMode::parse("danger-full-access").unwrap(),
            ],
            [
                SandboxMode::ReadOnly,
                SandboxMode::WorkspaceWrite,
                SandboxMode::DangerFullAccess,
            ]
        );
        let policy = TaskExecutionPolicy {
            approval: ApprovalPolicy::Never,
            sandbox: SandboxMode::WorkspaceWrite,
            network: NetworkPolicy::Restricted,
            resources: ProcessResourcePolicy::ReferenceDefaults,
        };
        assert_eq!(policy.approval, ApprovalPolicy::Never);
        assert_eq!(policy.sandbox, SandboxMode::WorkspaceWrite);
        assert_eq!(policy.network, NetworkPolicy::Restricted);
        assert_eq!(policy.resources, ProcessResourcePolicy::ReferenceDefaults);
    }

    #[test]
    fn legacy_full_access_is_an_explicit_danger_full_access_sandbox_with_on_request_approval() {
        let policy = TaskExecutionPolicy::from_legacy_mode(PermissionMode::FullAccess);

        assert_eq!(policy.approval, ApprovalPolicy::OnRequest);
        assert_eq!(policy.sandbox, SandboxMode::DangerFullAccess);
        assert_eq!(policy.network, NetworkPolicy::Enabled);
        assert_eq!(policy.resources, ProcessResourcePolicy::ReferenceDefaults);
        assert_eq!(
            super::decide_with_execution_policy(policy, EffectClass::FullAccessHostProcess, false,),
            PermissionDecision::Allow,
            "the task session still requires its separate trusted confirmation"
        );
    }

    #[test]
    fn never_approval_does_not_escalate_workspace_sandbox_to_full_access() {
        let policy = TaskExecutionPolicy {
            approval: ApprovalPolicy::Never,
            sandbox: SandboxMode::WorkspaceWrite,
            ..TaskExecutionPolicy::default()
        };

        assert_eq!(
            super::decide_with_execution_policy(policy, EffectClass::SandboxedProcess, false),
            PermissionDecision::Allow
        );
        assert_eq!(
            super::decide_with_execution_policy(policy, EffectClass::FixedOfflineProcess, false),
            PermissionDecision::Deny
        );
        assert_eq!(
            super::decide_with_execution_policy(policy, EffectClass::FullAccessHostProcess, false),
            PermissionDecision::Unavailable
        );
    }

    #[test]
    fn granular_approval_categories_parse_independently() {
        assert_eq!(
            ApprovalPolicy::parse("granular:sandbox_approval,mcp_elicitations"),
            Ok(ApprovalPolicy::Granular(GranularApprovalPolicy {
                sandbox_approval: true,
                rules: false,
                skill_approval: false,
                request_permissions: false,
                mcp_elicitations: true,
            }))
        );
        assert_eq!(
            ApprovalPolicy::parse("granular:none"),
            Ok(ApprovalPolicy::Granular(GranularApprovalPolicy::default()))
        );
        assert!(ApprovalPolicy::parse("granular:rules,rules").is_err());
        assert!(ApprovalPolicy::parse("granular:unknown").is_err());
    }

    #[test]
    fn danger_full_access_cannot_claim_a_network_restriction_without_a_native_enforcer() {
        let policy = TaskExecutionPolicy {
            sandbox: SandboxMode::DangerFullAccess,
            network: NetworkPolicy::Restricted,
            ..TaskExecutionPolicy::default()
        };

        assert_eq!(
            policy.validate(),
            Err("danger-full-access has unrestricted networking in the reference policy")
        );
    }

    #[test]
    fn ask_and_risk_based_keep_workspace_effects_inside_existing_scope() {
        for mode in [PermissionMode::Ask, PermissionMode::RiskBased] {
            assert_eq!(
                decide(mode, EffectClass::Workspace),
                PermissionDecision::Allow
            );
            assert_eq!(
                decide(mode, EffectClass::TaskControl),
                PermissionDecision::Allow
            );
        }
    }

    #[test]
    fn ask_prompts_for_each_process_effect_while_risk_based_uses_only_the_fixed_profile() {
        assert_eq!(
            decide(PermissionMode::Ask, EffectClass::FixedOfflineProcess),
            PermissionDecision::Ask
        );
        assert_eq!(
            decide(PermissionMode::Ask, EffectClass::ExternalOrUnclassified),
            PermissionDecision::Ask
        );
        assert_eq!(
            decide(PermissionMode::RiskBased, EffectClass::FixedOfflineProcess),
            PermissionDecision::Allow
        );
        assert_eq!(
            decide(
                PermissionMode::RiskBased,
                EffectClass::ExternalOrUnclassified
            ),
            PermissionDecision::Ask
        );
    }

    #[test]
    fn model_selected_read_only_exec_still_prompts_under_risk_based_mode() {
        let effect = classify_registered_operation("offline_read_only_exec");

        assert_eq!(effect, EffectClass::ExternalOrUnclassified);
        assert_eq!(decide(PermissionMode::Ask, effect), PermissionDecision::Ask);
        assert_eq!(
            decide(PermissionMode::RiskBased, effect),
            PermissionDecision::Ask
        );
    }

    #[test]
    fn managed_connect_is_never_auto_approved_by_risk_based_mode() {
        let effect = classify_registered_operation("managed_connect_read_only_exec");
        assert_eq!(effect, EffectClass::ExternalOrUnclassified);
        assert_eq!(decide(PermissionMode::Ask, effect), PermissionDecision::Ask);
        assert_eq!(
            decide(PermissionMode::RiskBased, effect),
            PermissionDecision::Ask
        );
        assert_eq!(
            decide(PermissionMode::FullAccess, effect),
            PermissionDecision::Unavailable
        );
    }

    #[test]
    fn full_access_allows_registered_workspace_and_host_effects_but_keeps_unknowns_closed() {
        assert_eq!(
            decide(PermissionMode::FullAccess, EffectClass::Workspace),
            PermissionDecision::Allow
        );
        assert_eq!(
            decide(PermissionMode::FullAccess, EffectClass::TaskControl),
            PermissionDecision::Allow
        );
        assert_eq!(
            decide(
                PermissionMode::FullAccess,
                EffectClass::FullAccessHostProcess
            ),
            PermissionDecision::Allow
        );
        assert_eq!(
            decide(PermissionMode::FullAccess, EffectClass::FixedOfflineProcess),
            PermissionDecision::Ask
        );
        assert_eq!(
            decide(
                PermissionMode::FullAccess,
                EffectClass::ExternalOrUnclassified
            ),
            PermissionDecision::Unavailable
        );
        assert_eq!(
            decide(PermissionMode::FullAccess, EffectClass::Unsupported),
            PermissionDecision::Deny
        );
        assert_eq!(
            decide(PermissionMode::RiskBased, EffectClass::Unsupported),
            PermissionDecision::Deny
        );
    }

    #[test]
    fn full_access_preference_does_not_replace_task_confirmation() {
        assert_eq!(
            PermissionMode::parse("full-access"),
            Ok(PermissionMode::FullAccess)
        );
        assert_eq!(PermissionMode::parse("ask"), Ok(PermissionMode::Ask));
        assert_eq!(
            PermissionMode::parse("risk-based"),
            Ok(PermissionMode::RiskBased)
        );
    }

    #[test]
    fn exec_command_is_not_classified_as_host_only_process_execution() {
        assert_ne!(
            classify_registered_operation("exec_command"),
            EffectClass::FullAccessHostProcess,
            "exec_command must be eligible for a sandboxed execution profile"
        );
    }

    #[test]
    fn registered_cli_effects_share_the_tools_registry_and_unknowns_are_risky() {
        assert_eq!(
            classify_registered_operation("read_file"),
            EffectClass::Workspace
        );
        assert_eq!(
            classify_registered_operation("apply_patch"),
            EffectClass::WorkspaceMutation
        );
        assert_eq!(
            classify_registered_operation("offline_cargo_test"),
            EffectClass::FixedOfflineProcess
        );
        assert_eq!(
            classify_registered_operation("unknown_effect"),
            EffectClass::ExternalOrUnclassified
        );
        assert_eq!(
            classify_registered_operation("full_access_host_process"),
            EffectClass::FullAccessHostProcess
        );
        assert_eq!(
            classify_registered_operation("exec_command"),
            EffectClass::SandboxedProcess
        );
    }

    #[test]
    fn full_access_does_not_change_existing_offline_process_authorization() {
        assert_eq!(
            classify_registered_operation("offline_cargo_test"),
            EffectClass::FixedOfflineProcess
        );
        assert_eq!(
            decide(PermissionMode::FullAccess, EffectClass::FixedOfflineProcess),
            PermissionDecision::Ask
        );
        assert_eq!(
            classify_registered_operation("offline_read_only_exec"),
            EffectClass::ExternalOrUnclassified
        );
        assert_eq!(
            decide(
                PermissionMode::FullAccess,
                classify_registered_operation("offline_read_only_exec")
            ),
            PermissionDecision::Unavailable
        );
    }
}
