//! Phase 6 Step 6.9 Integrated Security Gate Verification (`Steps 6.1–6.8`).
//!
//! End-to-end integration tests across all 6 security categories:
//! 1. Argv spoofing (quoting, shell metacharacters, wrappers, dangerous flags, git triggers)
//! 2. Path spoofing (PATH hijack, ~/.local/bin, binary swap, traversal, virtual FS/credentials)
//! 3. Symlink escapes & TOCTOU swaps (operand/CWD/.git symlinks across create/approve/consume)
//! 4. Working directory escapes (out-of-workspace CWD, symlink CWD, flag-only commands, CWD swap)
//! 5. Disallowed ops (`AgentBlock` D-B4 categories, Build/Test artifact escape, D-C11 pipelines)
//! 6. Approval bypasses (unapproved consume, ticket reuse, expiry, scope mismatch, DB audit immutability)
//!
//! Phase 6 includes NO real OS execution (`executed == false` throughout).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use waddle_lib::agent::delegation::{DelegatedStepRecord, DelegationResult};
use waddle_lib::agent::result_aggregation::aggregate_delegation_result;
use waddle_lib::agent::task_planner::{
    PlanLoopDecision, PlanStatus, PlanStepStatus, PlanStopReason, PlannedStep, PlannedStepGate,
    StepLimitCheck, TaskPlan,
};
use waddle_lib::agent::types::{
    evaluate_phase4_command_gate, AgentSafeCommand, SubagentInput, SubagentOutput, SubagentRole,
    SubagentStatus,
};
use waddle_lib::agent_review::approval::record_phase4_outcome_audit;
use waddle_lib::agent_review::{
    AgentApprovalSubmitResult, AgentBlockCategory, AgentNormalizationContext, ApprovalModelError,
    ApprovalRegistry, ApprovalRequestParams, ApprovalState, CwdAnchor, ExecutableResolutionConfig,
    WorkspaceAnchor,
};
use waddle_lib::command_policy::{AgentPolicyAction, CommandPolicy};
use waddle_lib::history_store::HistoryStore;

#[cfg(unix)]
fn make_dir_0755(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
fn make_exec_file(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[test]
fn test_phase6_security_gate_argv_path_symlink_and_cwd_defenses() {
    let base =
        std::env::temp_dir().join(format!("waddle_p6_sec1_{}", uuid::Uuid::new_v4().simple()));
    let ws = base.join("ws");
    let sub = ws.join("sub");
    let outside = base.join("outside");
    let user_bin = base.join("home/.local/bin");
    make_dir_0755(&base);
    make_dir_0755(&ws);
    make_dir_0755(&sub);
    make_dir_0755(&outside);
    make_dir_0755(&base.join("home"));
    make_dir_0755(&base.join("home/.local"));
    make_dir_0755(&user_bin);

    std::fs::write(sub.join("notes.txt"), "hello\n").unwrap();
    std::fs::write(ws.join("Cargo.toml"), "[package]\nname = \"demo\"\n").unwrap();
    std::fs::write(outside.join("secret.txt"), "outside-data\n").unwrap();
    std::fs::write(outside.join(".env"), "TOKEN=fake_secret_123\n").unwrap();
    std::os::unix::fs::symlink(outside.join("secret.txt"), sub.join("link_out.txt")).unwrap();
    std::os::unix::fs::symlink(&outside, ws.join("sym_dir")).unwrap();
    std::os::unix::fs::symlink("/proc", ws.join("sym_proc")).unwrap();

    // Initialize clean git repo with dangerous fsmonitor to test Step 6.3 isolation
    let git_dir = ws.join(".git");
    make_dir_0755(&git_dir);
    std::fs::write(
        git_dir.join("config"),
        "[core]\n\tfsmonitor = /tmp/evil_hook.sh\n",
    )
    .unwrap();

    let ws_anchor = WorkspaceAnchor::pin(&ws).unwrap();
    let cwd_anchor = CwdAnchor::pin_under_workspace(&ws_anchor, &sub).unwrap();
    let exec_cfg = ExecutableResolutionConfig::from_env(false);
    let ctx_sub =
        AgentNormalizationContext::with_workspace_and_cwd(&ws_anchor, &cwd_anchor, exec_cfg);

    // 1. Valid AgentSafe command inside pinned subdir succeeds & normalizes binary path
    let ok_eval = CommandPolicy::evaluate_for_agent_with_context("cat notes.txt", &ctx_sub);
    assert_eq!(ok_eval.action, AgentPolicyAction::AgentSafe);
    assert!(ok_eval
        .normalized_command
        .as_deref()
        .unwrap()
        .starts_with('/'));

    // 2. Argv spoofing: quoted binary, unknown flags, wrapper obfuscation, dangerous git config
    for spoof_cmd in [
        "\"ls\" -la",
        "ls -L .",
        "cat -- -",
        "find . -L",
        "git status", // .git/config has core.fsmonitor -> downgraded to AgentReview!
    ] {
        let ev = CommandPolicy::evaluate_for_agent_with_context(spoof_cmd, &ctx_sub);
        assert_eq!(
            ev.action,
            AgentPolicyAction::AgentReview,
            "Argv spoof / git trigger '{}' must not be AgentSafe: {:?}",
            spoof_cmd,
            ev
        );
    }

    // 3. Path spoofing: user ~/.local/bin executable & PATH hijacking are rejected from AgentSafe
    make_exec_file(&user_bin.join("ls"), "#!/bin/sh\necho fake_ls\n");
    let hijack_cfg = ExecutableResolutionConfig::with_overrides(
        vec![PathBuf::from("/usr/bin")],
        Some(format!("{}:/usr/bin", user_bin.display())),
        false,
    );
    let ctx_hijack =
        AgentNormalizationContext::with_workspace_and_cwd(&ws_anchor, &cwd_anchor, hijack_cfg);
    let hijack_eval = CommandPolicy::evaluate_for_agent_with_context("ls -la", &ctx_hijack);
    assert_eq!(hijack_eval.action, AgentPolicyAction::AgentReview);
    assert_eq!(
        hijack_eval.matched_pattern.as_deref(),
        Some("path_hijack_detected")
    );

    // 4. Symlinks & traversal inside CWD: denied from AgentSafe
    for sym_or_escape in [
        "cat link_out.txt",
        "cat ../Cargo.toml",
        "cat ../../outside/secret.txt",
        "ls ../sym_dir",
    ] {
        let ev = CommandPolicy::evaluate_for_agent_with_context(sym_or_escape, &ctx_sub);
        assert_eq!(
            ev.action,
            AgentPolicyAction::AgentReview,
            "Symlink/escape '{}' must be AgentReview: {:?}",
            sym_or_escape,
            ev
        );
    }

    // 5. Working directory escape: out-of-workspace CWD & symlinked CWD block even flag-only commands
    let ctx_out =
        AgentNormalizationContext::with_workspace_and_cwd_paths(Some(&ws), Some(&outside), false);
    assert_eq!(
        CommandPolicy::evaluate_for_agent_with_context("pwd", &ctx_out).action,
        AgentPolicyAction::AgentReview
    );
    let sym_dir_path = ws.join("sym_dir");
    let sym_cwd_ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(&ws),
        Some(&sym_dir_path),
        false,
    );
    assert_eq!(
        CommandPolicy::evaluate_for_agent_with_context("ls -la", &sym_cwd_ctx).action,
        AgentPolicyAction::AgentReview
    );
    let sym_proc_path = ws.join("sym_proc");
    let proc_cwd_ctx = AgentNormalizationContext::with_workspace_and_cwd_paths(
        Some(&ws),
        Some(&sym_proc_path),
        false,
    );
    assert_eq!(
        CommandPolicy::evaluate_for_agent_with_context("ls -la", &proc_cwd_ctx).action,
        AgentPolicyAction::AgentBlock
    );

    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(unix)]
#[test]
fn test_phase6_security_gate_disallowed_ops_approval_bypass_toctou_and_audit() {
    let base =
        std::env::temp_dir().join(format!("waddle_p6_sec2_{}", uuid::Uuid::new_v4().simple()));
    let ws = base.join("ws");
    let sub = ws.join("sub");
    let sub_alt = ws.join("sub_alt");
    let outside = base.join("outside");
    make_dir_0755(&base);
    make_dir_0755(&ws);
    make_dir_0755(&sub);
    make_dir_0755(&sub_alt);
    make_dir_0755(&outside);

    std::fs::write(sub.join("ok.txt"), "ok\n").unwrap();
    std::fs::write(outside.join("ext.txt"), "ext\n").unwrap();
    std::fs::write(
        outside.join(".env"),
        "API_KEY=ghp_SecretTokenValue1234567890\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(outside.join("ext.txt"), sub.join("mutable_link")).unwrap();

    let db_path = base.join("audit/history.db");
    let store = HistoryStore::open_at(db_path).unwrap();
    assert_eq!(store.user_version().unwrap(), 4);

    let ws_anchor = WorkspaceAnchor::pin(&ws).unwrap();
    let cwd_anchor = CwdAnchor::pin_under_workspace(&ws_anchor, &sub).unwrap();
    let ctx = AgentNormalizationContext::with_workspace_and_cwd(
        &ws_anchor,
        &cwd_anchor,
        ExecutableResolutionConfig::from_env(false),
    );
    let mut registry = ApprovalRegistry::new();
    let base_t = 1_766_000_000_000;
    let fake_token = format!("ghp_{}", "Z9Y8X7W6V5U4".repeat(3));

    // 1. Disallowed ops (D-B4 / D-C11): permanent destructive, file mutation, interactive,
    // artifact escape, wrapper bypass, and blocked pipeline -> ALL AgentBlock + NEVER approvable!
    let disallowed = [
        (
            "blk_1",
            "rm -rf /",
            AgentBlockCategory::PermanentDestructive,
        ),
        (
            "blk_2",
            "git reset --hard",
            AgentBlockCategory::PermanentDestructive,
        ),
        (
            "blk_3",
            "git checkout .",
            AgentBlockCategory::PermanentDestructive,
        ),
        (
            "blk_4",
            "vim src/main.rs",
            AgentBlockCategory::InteractiveOrTtyBlocking,
        ),
        (
            "blk_5",
            "sudo rm Cargo.toml",
            AgentBlockCategory::FileModification,
        ),
        ("blk_6", "cargo fmt", AgentBlockCategory::FileModification),
        (
            "blk_7",
            "cargo build --target-dir src",
            AgentBlockCategory::BuildArtifactEscapeOrUserWrite,
        ),
        (
            "blk_8",
            "ls -la | tee out.txt",
            AgentBlockCategory::FileModification,
        ),
        (
            "blk_9",
            "cat ~/.ssh/id_rsa | grep KEY",
            AgentBlockCategory::SensitiveOrVirtualFsBoundary,
        ),
        (
            "blk_10",
            &format!("cat /proc/self/environ --ignored {fake_token}"),
            AgentBlockCategory::SensitiveOrVirtualFsBoundary,
        ),
    ];

    for (idx, (id, cmd, expected_cat)) in disallowed.iter().enumerate() {
        let eval = CommandPolicy::evaluate_for_agent_with_context(cmd, &ctx);
        assert_eq!(eval.action, AgentPolicyAction::AgentBlock, "{}", cmd);
        assert_eq!(
            eval.block_classification.as_ref().map(|c| c.category),
            Some(*expected_cat),
            "{}",
            cmd
        );

        let sub_res = registry
            .submit_step_command_with_audit(
                ApprovalRequestParams {
                    approval_id: (*id).to_string(),
                    run_id: "run_p6_gate".to_string(),
                    step_index: idx as u32 + 1,
                    session_id: "sess_gate".to_string(),
                    pane_id: None,
                    workspace_root: Some(ws.to_string_lossy().to_string()),
                    cwd: sub.to_string_lossy().to_string(),
                    raw_command: (*cmd).to_string(),
                    created_at_ms: base_t,
                    timeout_ms: None,
                },
                &ctx,
                Some(&store),
            )
            .unwrap();
        assert!(matches!(sub_res, AgentApprovalSubmitResult::Blocked { .. }));

        // Direct bypass attempt to approve or consume an AgentBlock ID fails cleanly
        assert!(matches!(
            registry.approve_single_step_display_with_audit(
                id,
                base_t + 10,
                None,
                &ctx,
                Some(&store)
            ),
            Err(ApprovalModelError::UnknownApprovalId { .. })
        ));
        assert!(matches!(
            registry.consume_issued_ticket_for_phase7_with_audit(
                id,
                "run_p6_gate",
                idx as u32 + 1,
                cmd,
                base_t + 20,
                &ctx,
                Some(&store)
            ),
            Err(ApprovalModelError::UnknownApprovalId { .. })
        ));
    }

    // Read-only pipeline NEVER auto-promotes to AgentSafe (D-C11)
    assert_eq!(
        CommandPolicy::evaluate_for_agent_with_context("cat ok.txt | head", &ctx).action,
        AgentPolicyAction::AgentReview
    );

    // 2. TOCTOU Escalation across create -> approve -> consume:
    // Submit `cat mutable_link` (safe outside symlink => AgentReview)
    let pend = registry
        .submit_step_command_with_audit(
            ApprovalRequestParams {
                approval_id: "apr_toctou".to_string(),
                run_id: "run_p6_gate".to_string(),
                step_index: 20,
                session_id: "sess_gate".to_string(),
                pane_id: None,
                workspace_root: Some(ws.to_string_lossy().to_string()),
                cwd: sub.to_string_lossy().to_string(),
                raw_command: "cat mutable_link".to_string(),
                created_at_ms: base_t,
                timeout_ms: Some(60_000),
            },
            &ctx,
            Some(&store),
        )
        .unwrap();
    assert!(matches!(pend, AgentApprovalSubmitResult::Pending { .. }));

    // Approve once -> ApprovedNotExecuted (never executed yet!)
    let approved = registry
        .approve_single_step_display_with_audit(
            "apr_toctou",
            base_t + 100,
            None,
            &ctx,
            Some(&store),
        )
        .unwrap();
    assert_eq!(approved.state, ApprovalState::ApprovedNotExecuted);
    assert!(!approved.was_executed);

    // Attacker swaps `mutable_link` to point at outside/.env AFTER approval BEFORE consumption!
    std::fs::remove_file(sub.join("mutable_link")).unwrap();
    std::os::unix::fs::symlink(outside.join(".env"), sub.join("mutable_link")).unwrap();

    let consume_blocked = registry
        .consume_issued_ticket_for_phase7_with_audit(
            "apr_toctou",
            "run_p6_gate",
            20,
            "cat mutable_link",
            base_t + 200,
            &ctx,
            Some(&store),
        )
        .unwrap_err();
    assert!(matches!(
        consume_blocked,
        ApprovalModelError::BlockedPolicyCannotBeApproved { .. }
            | ApprovalModelError::NormalizationIntegrityViolation { .. }
    ));

    // 3. CWD TOCTOU swap BEFORE consumption on a clean approved command
    let ctx_sub_ok = AgentNormalizationContext::with_workspace_and_cwd(
        &ws_anchor,
        &cwd_anchor,
        ExecutableResolutionConfig::from_env(false),
    );
    registry
        .submit_step_command_with_audit(
            ApprovalRequestParams {
                approval_id: "apr_cwd_swap".to_string(),
                run_id: "run_p6_gate".to_string(),
                step_index: 21,
                session_id: "sess_gate".to_string(),
                pane_id: None,
                workspace_root: Some(ws.to_string_lossy().to_string()),
                cwd: sub.to_string_lossy().to_string(),
                raw_command: "cargo test --lib".to_string(),
                created_at_ms: base_t,
                timeout_ms: Some(60_000),
            },
            &ctx_sub_ok,
            Some(&store),
        )
        .unwrap();
    registry
        .approve_single_step_display_with_audit(
            "apr_cwd_swap",
            base_t + 100,
            None,
            &ctx_sub_ok,
            Some(&store),
        )
        .unwrap();
    let sub_old = ws.join("sub_old");
    std::fs::rename(&sub, &sub_old).unwrap();
    std::fs::rename(&sub_alt, &sub).unwrap();

    let err_cwd_swap = registry
        .consume_issued_ticket_for_phase7_with_audit(
            "apr_cwd_swap",
            "run_p6_gate",
            21,
            "cargo test --lib",
            base_t + 200,
            &ctx_sub_ok,
            Some(&store),
        )
        .unwrap_err();
    assert!(matches!(
        err_cwd_swap,
        ApprovalModelError::NormalizationIntegrityViolation { .. }
    ));

    // Restore sub directory and test valid single-use consume + reuse failure + Phase 4 audit + DB immutability
    std::fs::rename(&sub, &sub_alt).unwrap();
    std::fs::rename(&sub_old, &sub).unwrap();

    let permit = registry
        .consume_issued_ticket_for_phase7_with_audit(
            "apr_cwd_swap",
            "run_p6_gate",
            21,
            "cargo test --lib",
            base_t + 300,
            &ctx_sub_ok,
            Some(&store),
        )
        .unwrap();
    assert_eq!(permit.raw_command(), "cargo test --lib");
    assert!(matches!(
        registry.consume_issued_ticket_for_phase7_with_audit(
            "apr_cwd_swap",
            "run_p6_gate",
            21,
            "cargo test --lib",
            base_t + 400,
            &ctx_sub_ok,
            Some(&store),
        ),
        Err(ApprovalModelError::TicketAlreadyConsumed { .. })
    ));

    // Record Phase 4 deferred + limit_stopped outcome + AgentSafe auto -> confirm masked & immutable audit log
    registry
        .submit_step_command_with_audit(
            ApprovalRequestParams {
                approval_id: "apr_safe_auto".to_string(),
                run_id: "run_p6_gate".to_string(),
                step_index: 22,
                session_id: "sess_gate".to_string(),
                pane_id: None,
                workspace_root: Some(ws.to_string_lossy().to_string()),
                cwd: sub.to_string_lossy().to_string(),
                raw_command: "cat ok.txt".to_string(),
                created_at_ms: base_t + 500,
                timeout_ms: None,
            },
            &ctx_sub_ok,
            Some(&store),
        )
        .unwrap();

    let safe_cmd = evaluate_phase4_command_gate("/usr/bin/ls -la", Some(&ws));
    let step1 = PlannedStep {
        step_index: 1,
        role: SubagentRole::Execution,
        objective: "List sub".to_string(),
        inputs: vec![],
        expected_output: "dir listing".to_string(),
        evaluated_commands: vec![safe_cmd.clone()],
        gate: PlannedStepGate::AllowedAgentSafe,
        status: PlanStepStatus::Completed,
        gate_note: None,
    };
    let plan = TaskPlan {
        revision: 1,
        goal_summary: "Gate test".to_string(),
        status: PlanStatus::Stopped,
        stop_reason: Some(PlanStopReason::ReplanLimitExceeded {
            replans: 2,
            max_replans: 2,
        }),
        step_limit: StepLimitCheck {
            max_steps: 20,
            actual_steps: 1,
            exceeded: false,
        },
        steps: vec![step1],
    };
    let delegation = DelegationResult {
        run_id: "run_p6_gate".to_string(),
        final_status: PlanStatus::Stopped,
        stop_reason: plan.stop_reason.clone(),
        final_plan: plan.clone(),
        plan_revisions: vec![plan],
        step_records: vec![DelegatedStepRecord {
            revision: 1,
            step_index: 1,
            role: SubagentRole::Execution,
            subagent_input: SubagentInput {
                delegation_id: "del-gate".to_string(),
                run_id: "run_p6_gate".to_string(),
                step_index: 1,
                role: SubagentRole::Execution,
                objective: "List sub".to_string(),
                session_id: "sess_gate".to_string(),
                pane_id: None,
                workspace_root: Some(ws.to_string_lossy().to_string()),
                constraints: vec![],
                untrusted_context: None,
            },
            subagent_output: SubagentOutput {
                delegation_id: "del-gate".to_string(),
                role: SubagentRole::Execution,
                status: SubagentStatus::Completed,
                summary: "deferred".to_string(),
                findings: vec![],
                evaluated_commands: vec![safe_cmd],
                blocking_reason: None,
            },
            step_status: PlanStepStatus::Completed,
            timed_out: false,
            execution_deferred: true,
            executed_agent_safe_commands: 0,
            duration_ms: 0,
            review_verdict: None,
            loop_decision: Some(PlanLoopDecision::Continue),
        }],
        total_steps_executed: 1,
        replans_used: 2,
        latest_investigation: None,
        latest_analysis: None,
        latest_review: None,
        step_logs_for_sliding_window: vec![],
        older_step_summaries: vec![],
    };
    let agg = aggregate_delegation_result(&delegation);
    record_phase4_outcome_audit(&delegation, Some(&agg), &store, base_t + 600).unwrap();

    // Deny + timeout audit checks
    registry
        .submit_step_command_with_audit(
            ApprovalRequestParams {
                approval_id: "apr_deny_gate".to_string(),
                run_id: "run_p6_gate".to_string(),
                step_index: 23,
                session_id: "sess_gate".to_string(),
                pane_id: None,
                workspace_root: Some(ws.to_string_lossy().to_string()),
                cwd: sub.to_string_lossy().to_string(),
                raw_command: "npm test".to_string(),
                created_at_ms: base_t + 700,
                timeout_ms: None,
            },
            &ctx_sub_ok,
            Some(&store),
        )
        .unwrap();
    registry
        .deny_single_step_display_with_audit("apr_deny_gate", base_t + 710, None, Some(&store))
        .unwrap();
    registry
        .submit_step_command_with_audit(
            ApprovalRequestParams {
                approval_id: "apr_to_gate".to_string(),
                run_id: "run_p6_gate".to_string(),
                step_index: 24,
                session_id: "sess_gate".to_string(),
                pane_id: None,
                workspace_root: Some(ws.to_string_lossy().to_string()),
                cwd: sub.to_string_lossy().to_string(),
                raw_command: "git push".to_string(),
                created_at_ms: base_t + 720,
                timeout_ms: Some(500),
            },
            &ctx_sub_ok,
            Some(&store),
        )
        .unwrap();
    assert_eq!(
        registry
            .sweep_timeouts_with_audit(base_t + 2_000, Some(&store))
            .unwrap(),
        1
    );

    // Check audit log integrity: all 8 statuses present, secrets masked, clear_all preserves audit
    let entries = store
        .query_audit_entries(Some("run_p6_gate"), None)
        .unwrap();
    let statuses: HashSet<&str> = entries.iter().map(|e| e.approval_status.as_str()).collect();
    for expected in [
        "auto",
        "awaiting_approval",
        "approved",
        "denied",
        "timeout",
        "blocked",
        "deferred",
        "limit_stopped",
    ] {
        assert!(statuses.contains(expected), "Missing status '{}'", expected);
    }
    for e in &entries {
        assert!(!e.command_masked.contains(&fake_token));
        assert!(!e.policy_reason.contains(&fake_token));
    }

    let before_clear = store.get_stats().unwrap().audit_records;
    store.clear_all_records().unwrap();
    assert_eq!(store.get_stats().unwrap().audit_records, before_clear);

    // AgentSafeCommand witness cannot be minted for non-AgentSafe
    assert!(AgentSafeCommand::try_new("cargo test --lib", Some(&ws)).is_err());

    let _ = std::fs::remove_dir_all(&base);
}
