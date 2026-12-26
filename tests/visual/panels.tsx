import React from 'react';
import { createRoot } from 'react-dom/client';
import { I18nProvider } from '../../src/i18n';
import { AgentApprovalPanel } from '../../src/components/AgentApprovalPanel';
import { AgentRunPanel } from '../../src/components/AgentRunPanel';
import { PipelineBuilderPanel, type PipelineStage, type PipelineRunState } from '../../src/components/PipelineBuilderPanel';
import { HistoryPanelTab } from '../../src/components/HistoryPanelTab';
import type {
  AgentApprovalSnapshot,
  ApprovalDisplayInfo,
  ExecutionRecord,
  TerminalContext,
} from '../../src/types';
import type { AgentRunSnapshot } from '../../src/services/tauriApi';

const FIXED_NOW_MS = Date.parse('2026-12-26T12:00:00Z');
const noop = () => {};

const baseContext: TerminalContext = {
  os: 'linux',
  shell: 'bash',
  cwd: '/home/user/projects/waddle',
};

function makeApprovalItem(
  overrides: Partial<ApprovalDisplayInfo> = {}
): ApprovalDisplayInfo {
  return {
    approval_id: 'apr_step_1',
    run_id: 'run_vis_1',
    step_index: 1,
    cwd: '/home/user/projects/waddle',
    full_command: 'cargo test --lib',
    command_masked: 'cargo test --lib',
    policy_action: 'AgentReview',
    policy_reason: 'Build/test execution requires explicit step approval',
    matched_pattern: null,
    side_effects: {
      categories: ['build_or_test_mutation'],
      risk_level: 'medium',
      may_modify_workspace: true,
      may_access_network: false,
      may_spawn_external_process: true,
      summary_text: 'AgentReview target (medium risk / side effects)',
      warnings: ['Runs build artifacts and test processes'],
      artifact_destinations: ['target/'],
    },
    state: 'pending',
    state_notice: 'Awaiting approval (unexecuted): review details before approving or denying this step.',
    can_execute_phase7_handoff: false,
    was_executed: false,
    expires_at_ms: FIXED_NOW_MS + 300_000,
    ...overrides,
  };
}

const approvalPendingSnapshot: AgentApprovalSnapshot = {
  items: [makeApprovalItem()],
  blocked_notices: [],
  allows_batch_approval: false,
  allows_preapproval_list: false,
};

const approvalApprovedSnapshot: AgentApprovalSnapshot = {
  items: [
    makeApprovalItem({
      approval_id: 'apr_step_2',
      step_index: 2,
      state: 'approved_not_executed',
      state_notice: 'Approved (not executed yet): ticket is ready for single-use handoff.',
      can_execute_phase7_handoff: true,
      was_executed: false,
      expires_at_ms: undefined,
    }),
  ],
  blocked_notices: [],
  allows_batch_approval: false,
  allows_preapproval_list: false,
};

function makeAgentRunSnapshot(
  overrides: Partial<AgentRunSnapshot> = {}
): AgentRunSnapshot {
  return {
    run_id: 'run_vis_83',
    session_id: 'sess_vis',
    state: 'running',
    plan_revision: 1,
    total_steps_executed: 1,
    replans_used: 0,
    terminal_reason: null,
    terminal_error: null,
    cancel_requested: false,
    driving: false,
    session_locked: false,
    had_execution_deferred: false,
    goal_summary: 'Inspect repository status and run unit tests',
    steps: [
      {
        step_index: 0,
        objective: 'Check git status',
        gate: 'allowed_agent_safe',
        command_state: 'completed',
        exit_code: 0,
        output_masked: 'On branch main\nnothing to commit',
      },
      {
        step_index: 1,
        objective: 'Run cargo test --lib',
        gate: 'requires_approval_not_executed',
        command_state: 'pending',
        exit_code: null,
        output_masked: null,
      },
    ],
    approval_bindings: [],
    created_at_ms: FIXED_NOW_MS - 12_000,
    updated_at_ms: FIXED_NOW_MS - 2_000,
    ...overrides,
  };
}

const agentRunRunning = makeAgentRunSnapshot();

const agentRunCompleted = makeAgentRunSnapshot({
  run_id: 'run_vis_done',
  state: 'completed',
  total_steps_executed: 2,
  terminal_reason: { reason: 'goal_satisfied', message: 'All planned steps succeeded.' },
  steps: [
    {
      step_index: 0,
      objective: 'Check git status',
      gate: 'allowed_agent_safe',
      command_state: 'completed',
      exit_code: 0,
      output_masked: 'On branch main\nnothing to commit',
    },
    {
      step_index: 1,
      objective: 'Run cargo test --lib',
      gate: 'allowed_agent_safe',
      command_state: 'completed',
      exit_code: 0,
      output_masked: 'test result: ok. 124 passed; 0 failed',
    },
  ],
});

const pipelineEditingStages: PipelineStage[] = [
  { id: '1', command: 'cat Cargo.toml' },
  { id: '2', command: 'grep -i "version"' },
  { id: '3', command: 'head -n 5' },
];

const pipelineReviewStages: PipelineStage[] = [
  { id: '1', command: 'cat app.log' },
  { id: '2', command: 'wc -l' },
];

const pipelineReviewRunState: PipelineRunState = {
  phase: 'awaiting_approval',
  pipelineRunId: 'pipe_vis_rev_1',
  approvalId: 'apr_pipe_vis_1_0',
  evaluation: {
    action: 'AgentReview',
    reason: 'Pipeline reads workspace log file; explicit approval required.',
    matched_pattern: null,
    composed_command: 'cat app.log | wc -l',
    segments: [
      {
        index: 0,
        segment: 'cat app.log',
        action: 'AgentReview',
        reason: 'Reads file outside default safe list',
      },
      {
        index: 1,
        segment: 'wc -l',
        action: 'AgentSafe',
        reason: 'Read-only line count filter',
      },
    ],
  },
  result: null,
  error: null,
  notice: null,
};

const historyRecords: ExecutionRecord[] = [
  {
    id: 'rec-user-1',
    pane_id: 'pane-1',
    terminal_id: 'term-1',
    session_id: 'sess-alpha',
    source: 'user',
    command: 'git status -s',
    masked_command: 'git status -s',
    command_origin: 'osc133_cmdline_url',
    status: 'completed',
    trust: 'confirmed',
    related_events: [],
    cwd: '/home/user/projects/waddle',
    started_at: FIXED_NOW_MS - 180_000,
    finished_at: FIXED_NOW_MS - 179_550,
    exit_code: 0,
    output: 'M tests/visual/visual.spec.ts',
    truncated: false,
    osc133: true,
    inconsistent: false,
  },
  {
    id: 'rec-pipe-1',
    pane_id: 'pane-1',
    terminal_id: 'term-1',
    session_id: 'sess-alpha',
    source: 'pipeline',
    command: 'cat Cargo.toml | grep -i "name" | wc -l',
    masked_command: 'cat Cargo.toml | grep -i "name" | wc -l',
    command_origin: 'agent',
    status: 'completed',
    trust: 'confirmed',
    related_events: [],
    cwd: '/home/user/projects/waddle',
    started_at: FIXED_NOW_MS - 120_000,
    finished_at: FIXED_NOW_MS - 118_800,
    exit_code: 0,
    output: '3',
    truncated: false,
    osc133: false,
    inconsistent: false,
  },
  {
    id: 'rec-agent-1',
    pane_id: 'pane-1',
    terminal_id: 'term-1',
    session_id: 'sess-alpha',
    source: 'agent',
    agent_run_id: 'run_vis_83',
    command: 'cargo test --lib',
    masked_command: 'cargo test --lib',
    command_origin: 'agent',
    status: 'failed',
    trust: 'confirmed',
    related_events: [],
    cwd: '/home/user/projects/waddle',
    started_at: FIXED_NOW_MS - 60_000,
    finished_at: FIXED_NOW_MS - 57_500,
    exit_code: 101,
    output: 'error: test failed',
    truncated: false,
    osc133: false,
    inconsistent: false,
  },
];

const HarnessApp: React.FC = () => (
  <I18nProvider language="en-US">
    <div className="panel-harness-card">
      <h2 className="panel-harness-title">Approval Card — Pending (with TTL)</h2>
      <div id="panel-approval-pending" className="panel-slot">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          activeSessionId="sess_vis"
          currentRunId="run_vis_1"
          initialSnapshot={approvalPendingSnapshot}
        />
      </div>
    </div>

    <div className="panel-harness-card">
      <h2 className="panel-harness-title">Approval Card — Approved (Not Executed)</h2>
      <div id="panel-approval-approved" className="panel-slot">
        <AgentApprovalPanel
          cwd={baseContext.cwd}
          activeSessionId="sess_vis"
          currentRunId="run_vis_1"
          initialSnapshot={approvalApprovedSnapshot}
        />
      </div>
    </div>

    <div className="panel-harness-card">
      <h2 className="panel-harness-title">Agent Run Panel — Running</h2>
      <div id="panel-agent-run-running" className="panel-slot">
        <AgentRunPanel
          cwd={baseContext.cwd}
          context={baseContext}
          initialSnapshot={agentRunRunning}
        />
      </div>
    </div>

    <div className="panel-harness-card">
      <h2 className="panel-harness-title">Agent Run Panel — Completed</h2>
      <div id="panel-agent-run-completed" className="panel-slot">
        <AgentRunPanel
          cwd={baseContext.cwd}
          context={baseContext}
          initialSnapshot={agentRunCompleted}
        />
      </div>
    </div>

    <div className="panel-harness-card">
      <h2 className="panel-harness-title">Pipeline Panel — Stage Editing</h2>
      <div id="panel-pipeline-editing" className="panel-slot wide">
        <PipelineBuilderPanel
          stages={pipelineEditingStages}
          activeSessionId="sess_vis"
        />
      </div>
    </div>

    <div className="panel-harness-card">
      <h2 className="panel-harness-title">Pipeline Panel — Evaluation Result (Review)</h2>
      <div id="panel-pipeline-eval-review" className="panel-slot wide">
        <PipelineBuilderPanel
          stages={pipelineReviewStages}
          activeSessionId="sess_vis"
          initialRunState={pipelineReviewRunState}
        />
      </div>
    </div>

    <div className="panel-harness-card">
      <h2 className="panel-harness-title">History Panel — Normal (Commands with Source Labels)</h2>
      <div id="panel-history-normal" className="panel-slot wide">
        <HistoryPanelTab
          activeSessionId="sess-alpha"
          cwd={baseContext.cwd}
          initialSubView="commands"
          initialRecords={historyRecords}
          onInsertCommand={noop}
        />
      </div>
    </div>
  </I18nProvider>
);

const rootEl = document.getElementById('panels-root')!;
createRoot(rootEl).render(<HarnessApp />);
document.body.dataset.panelsReady = 'true';
