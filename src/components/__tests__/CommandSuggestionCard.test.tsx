import React from 'react';
import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { translations } from '../../i18n/translations';
import type { CommandSuggestion, ProjectRulesInfo } from '../../types';

vi.mock('../../i18n', () => ({
  useI18n: () => ({ t: translations['en-US'] }),
}));

import {
  CommandSuggestionCard,
  dispatchCommandRun,
  formatProjectRulesBadge,
  isSuggestionDangerous,
  selectSuggestionAlternative,
} from '../CommandSuggestionCard';

interface ElementLike {
  type?: unknown;
  props?: Record<string, unknown> & { children?: React.ReactNode };
}

function findButtons(node: React.ReactNode, acc: ElementLike[] = []): ElementLike[] {
  if (!node) return acc;
  if (Array.isArray(node)) {
    for (const child of node) findButtons(child, acc);
    return acc;
  }
  if (React.isValidElement(node)) {
    const el = node as ElementLike;
    if (el.type === 'button') acc.push(el);
    findButtons(el.props?.children, acc);
  }
  return acc;
}

const baseSuggestion: CommandSuggestion = {
  command: 'git status -s',
  explanation: 'Show short status of working tree',
  is_dangerous: false,
  alternatives: ['git status', 'git diff --stat'],
};

describe('CommandSuggestionCard & helpers', () => {
  it('renders command, explanation, alternatives, and action buttons', () => {
    const html = renderToStaticMarkup(
      <CommandSuggestionCard
        suggestion={baseSuggestion}
        copiedCommand={null}
        onCopy={vi.fn()}
        onInsert={vi.fn()}
        onRun={vi.fn()}
        onSelectAlternative={vi.fn()}
      />
    );

    expect(html).toContain('data-testid="command-suggestion-card"');
    expect(html).toContain('data-dangerous="false"');
    expect(html).toContain('git status -s');
    expect(html).toContain('Show short status of working tree');
    expect(html).toContain('Alternatives:');
    expect(html).toContain('$ git status');
    expect(html).toContain('$ git diff --stat');
    expect(html).toContain('Copy');
    expect(html).toContain('Insert to Terminal');
    expect(html).toContain('Run');
    expect(html).not.toContain('DANGEROUS');
  });

  it('shows danger warning when backend is_dangerous is true even for frontend-safe commands', () => {
    const backendDangerous: CommandSuggestion = {
      command: 'custom-wipe-tool --confirm',
      explanation: 'Destructive custom CLI action',
      is_dangerous: true,
      alternatives: ['custom-wipe-tool --dry-run'],
    };

    expect(isSuggestionDangerous(backendDangerous)).toBe(true);
    const html = renderToStaticMarkup(
      <CommandSuggestionCard
        suggestion={backendDangerous}
        copiedCommand={null}
        onCopy={vi.fn()}
        onInsert={vi.fn()}
        onRun={vi.fn()}
        onSelectAlternative={vi.fn()}
      />
    );
    expect(html).toContain('data-dangerous="true"');
    expect(html).toContain('DANGEROUS');
    expect(html).toContain('command-preview copilot-cmd-preview dangerous');
  });

  it('shows danger warning when frontend isDangerousCommand detects danger even if backend flag is false', () => {
    const frontendDangerous: CommandSuggestion = {
      command: 'rm -rf /tmp/old-build',
      explanation: 'Remove old build directory',
      is_dangerous: false,
      alternatives: ['ls -la /tmp/old-build'],
    };

    expect(isSuggestionDangerous(frontendDangerous)).toBe(true);
    const html = renderToStaticMarkup(
      <CommandSuggestionCard
        suggestion={frontendDangerous}
        copiedCommand={null}
        onCopy={vi.fn()}
        onInsert={vi.fn()}
        onRun={vi.fn()}
        onSelectAlternative={vi.fn()}
      />
    );
    expect(html).toContain('data-dangerous="true"');
    expect(html).toContain('DANGEROUS');
  });

  it('switches primary command via selectSuggestionAlternative while keeping metadata and active marker', () => {
    const switched = selectSuggestionAlternative(baseSuggestion, 'git diff --stat');
    expect(switched).toEqual({
      ...baseSuggestion,
      command: 'git diff --stat',
    });

    const html = renderToStaticMarkup(
      <CommandSuggestionCard
        suggestion={switched}
        copiedCommand={switched.command}
        onCopy={vi.fn()}
        onInsert={vi.fn()}
        onRun={vi.fn()}
        onSelectAlternative={vi.fn()}
      />
    );
    expect(html).toContain('aria-pressed="true"');
    expect(html).toContain('copilot-cmd-alt-btn active');
    expect(html).toContain('Copied');
  });

  it('invokes Copy, Insert, Run, and alternative callbacks with exact semantics', () => {
    const onCopy = vi.fn();
    const onInsert = vi.fn();
    const onRun = vi.fn();
    const onSelectAlternative = vi.fn();

    const suggestion: CommandSuggestion = {
      command: 'custom-op --apply',
      explanation: 'Apply changes',
      is_dangerous: true,
      alternatives: ['custom-op --check'],
    };

    const element = CommandSuggestionCard({
      suggestion,
      copiedCommand: null,
      onCopy,
      onInsert,
      onRun,
      onSelectAlternative,
    });
    const buttons = findButtons(element as React.ReactNode);

    const altBtn = buttons.find((b) => String(b.props?.className ?? '').includes('copilot-cmd-alt-btn'));
    const copyBtn = buttons.find((b) => b.props?.title === 'Copy');
    const insertBtn = buttons.find((b) => b.props?.title === 'Insert into terminal (does not run)');
    const runBtn = buttons.find((b) => b.props?.title === 'Run');

    expect(altBtn).toBeDefined();
    expect(copyBtn).toBeDefined();
    expect(insertBtn).toBeDefined();
    expect(runBtn).toBeDefined();

    (altBtn!.props!.onClick as () => void)();
    expect(onSelectAlternative).toHaveBeenCalledWith('custom-op --check');

    (copyBtn!.props!.onClick as () => void)();
    expect(onCopy).toHaveBeenCalledWith('custom-op --apply');

    (insertBtn!.props!.onClick as () => void)();
    expect(onInsert).toHaveBeenCalledWith('custom-op --apply');
    expect(onRun).not.toHaveBeenCalled();

    (runBtn!.props!.onClick as () => void)();
    expect(onRun).toHaveBeenCalledWith('custom-op --apply', true);
  });

  it('routes Run through confirmation modal when either backend or frontend flags danger', () => {
    // Backend dangerous, frontend safe
    const confirm1 = vi.fn();
    const exec1 = vi.fn();
    dispatchCommandRun('custom-wipe-tool --yes', true, confirm1, exec1);
    expect(confirm1).toHaveBeenCalledWith('custom-wipe-tool --yes');
    expect(exec1).not.toHaveBeenCalled();

    // Backend safe, frontend dangerous
    const confirm2 = vi.fn();
    const exec2 = vi.fn();
    dispatchCommandRun('rm -rf /tmp/cache', false, confirm2, exec2);
    expect(confirm2).toHaveBeenCalledWith('rm -rf /tmp/cache');
    expect(exec2).not.toHaveBeenCalled();

    // Both safe
    const confirm3 = vi.fn();
    const exec3 = vi.fn();
    dispatchCommandRun('ls -la', false, confirm3, exec3);
    expect(confirm3).not.toHaveBeenCalled();
    expect(exec3).toHaveBeenCalledWith('ls -la');
  });

  it('formats Global/Private project rules badges across locales', () => {
    const globalJa: ProjectRulesInfo = {
      content: '# rules',
      filename: 'rules_ja.md',
      relative_path: '~/.config/waddle/rules_ja.md',
    };
    expect(formatProjectRulesBadge(globalJa, 'ja')).toEqual({
      label: 'Global Rules',
      localeTag: 'JA',
      tooltip: 'Global Rules JA (~/.config/waddle/rules_ja.md)',
    });

    const privateUs: ProjectRulesInfo = {
      content: '# rules',
      filename: 'rules.md',
      relative_path: '.waddle/rules.md',
    };
    expect(formatProjectRulesBadge(privateUs, 'en-US')).toEqual({
      label: 'Private Rules',
      localeTag: 'US',
      tooltip: 'Private Rules US (.waddle/rules.md)',
    });

    const privateUk: ProjectRulesInfo = {
      content: '# rules',
      filename: 'rules.md',
      relative_path: '.waddle/rules.md',
    };
    expect(formatProjectRulesBadge(privateUk, 'en-GB')).toEqual({
      label: 'Private Rules',
      localeTag: 'UK',
      tooltip: 'Private Rules UK (.waddle/rules.md)',
    });
  });
});
