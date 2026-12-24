import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, it, expect, vi } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';
import { I18nProvider } from '../../i18n';
import {
  AiSidebar,
  CHAT_TEXTAREA_MAX_HEIGHT_PX,
  computeChatTextareaHeight,
} from '../AiSidebar';
import { TerminalContext } from '../../types';

const baseContext: TerminalContext = {
  os: 'linux',
  shell: 'bash',
  cwd: '/home/user/projects/waddle',
  recent_command: 'git status',
  recent_output: 'On branch main',
};

describe('AiSidebar (430px 4-tab Copilot panel)', () => {
  it('returns empty markup when closed', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={false}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
        />
      </I18nProvider>
    );
    expect(html).toBe('');
  });

  it('renders 4 Copilot tabs (Chat, Agent, History, Pipeline) and defaults to Chat', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="chat"
        />
      </I18nProvider>
    );
    expect(html).toContain('copilot-panel');
    expect(html).toContain('data-active-tab="chat"');
    expect(html).toContain('>Chat<');
    expect(html).toContain('>Agent<');
    expect(html).toContain('>History<');
    expect(html).toContain('>Pipeline<');
    expect(html).toContain('chat-history');
  });

  it('renders HistoryPanelTab when activeTab="history" (deep-link target)', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="history"
          activeSessionId="sess-xyz"
        />
      </I18nProvider>
    );
    expect(html).toContain('data-active-tab="history"');
    expect(html).toContain('history-panel-tab');
    expect(html).toContain('コマンド履歴');
    expect(html).toContain('Agent 監査ログ');
    expect(html).not.toContain('chat-history');
  });

  it('renders Agent and Pipeline workspace tabs cleanly', () => {
    const agentHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="agent"
        />
      </I18nProvider>
    );
    expect(agentHtml).toContain('Autonomous Agent Mode');

    const pipelineHtml = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="pipeline"
        />
      </I18nProvider>
    );
    expect(pipelineHtml).toContain('data-testid="pipeline-builder-panel"');
    expect(pipelineHtml).toContain('cat app.log | grep -i &quot;error&quot; | wc -l');
    expect(pipelineHtml).not.toContain('Open Pipeline Builder');
  });

  it('switches .ai-sidebar to a right-aligned overlay below 1190px while keeping 430px fixed width', () => {
    const css = readFileSync(resolve(process.cwd(), 'src/index.css'), 'utf8');

    const baseRuleMatch = css.match(/\.ai-sidebar\s*\{([^}]*)\}/);
    expect(baseRuleMatch).not.toBeNull();
    const baseRule = baseRuleMatch![1];
    expect(baseRule).toMatch(/width:\s*430px\s*;/);
    expect(baseRule).toMatch(/min-width:\s*430px\s*;/);
    expect(baseRule).toMatch(/flex-shrink:\s*0\s*;/);
    expect(baseRule).toMatch(/z-index:\s*25\s*;/);

    const mediaQueryMatch = css.match(
      /@media\s*\(\s*max-width:\s*1189px\s*\)\s*\{\s*\.ai-sidebar\s*\{([^}]*)\}\s*\}/
    );
    expect(mediaQueryMatch).not.toBeNull();
    const overlayRule = mediaQueryMatch![1];
    expect(overlayRule).toMatch(/position:\s*absolute\s*;/);
    expect(overlayRule).toMatch(/top:\s*0\s*;/);
    expect(overlayRule).toMatch(/right:\s*0\s*;/);
    expect(overlayRule).toMatch(/bottom:\s*0\s*;/);
    expect(overlayRule).toMatch(/box-shadow:\s*[^;]+;/);
    expect(overlayRule).not.toMatch(/(?:^|;|\s)(?:min-|max-)?width\s*:/);

    const errorBannerMatch = css.match(/\.error-banner\s*\{([^}]*)\}/);
    const errorBannerZ = Number(errorBannerMatch?.[1].match(/z-index:\s*(\d+)/)?.[1] ?? 0);
    const overlayZ = Number(overlayRule.match(/z-index:\s*(\d+)/)?.[1] ?? 0);
    expect(overlayZ).toBeGreaterThan(errorBannerZ);
    expect(overlayZ).toBeLessThan(70); // below popovers (70/75/95) and modals (100)
  });

  it('renders explicit Chat/Command mode toggle and hides rules badge in default chat mode', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="chat"
        />
      </I18nProvider>
    );
    expect(html).toContain('role="group"');
    expect(html).toContain('data-mode="chat"');
    expect(html).toContain('data-mode="command"');
    expect(html).toContain('chat-mode-chip active');
    expect(html).not.toContain('chat-rules-badge');
  });

  it('renders command generation mode with project rules badge and structured card in history', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="ja">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={{ ...baseContext, language: 'ja' }}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="chat"
          initialChatMode="command"
          initialProjectRules={{
            content: '# project rules',
            filename: 'rules_ja.md',
            relative_path: '.waddle/rules_ja.md',
          }}
          initialMessages={[
            { id: 'u1', role: 'user', content: '8080番ポートのプロセスを終了' },
            {
              id: 'c1',
              role: 'assistant',
              content: 'lsof -ti:8080 | xargs kill',
              commandSuggestion: {
                command: 'lsof -ti:8080 | xargs kill',
                explanation: '8080番ポートで待ち受けているプロセスを終了します。',
                is_dangerous: true,
                alternatives: ['fuser -k 8080/tcp'],
              },
            },
          ]}
        />
      </I18nProvider>
    );
    expect(html).toContain('コマンド生成');
    expect(html).toContain('chat-rules-badge');
    expect(html).toContain('Private Rules JA');
    expect(html).toContain('data-testid="command-suggestion-card"');
    expect(html).toContain('data-dangerous="true"');
    expect(html).toContain('DANGEROUS');
    expect(html).toContain('lsof -ti:8080 | xargs kill');
    expect(html).toContain('fuser -k 8080/tcp');
    expect(html).toContain('ターミナルに挿入');
    expect(html).toContain('実行');
  });

  it('passes raw TerminalContext to TauriApi.generateCommand and guards duplicate getProjectRules fetches', () => {
    const src = readFileSync(resolve(process.cwd(), 'src/components/AiSidebar.tsx'), 'utf8');
    expect(src).toContain('TauriApi.generateCommand(prompt, context)');
    expect(src).toContain('TauriApi.getProjectRules(context.cwd, context.language)');
    expect(src).toContain('loadedRulesKeyRef.current === rulesKey');
  });

  it('honors chatModeRequest prop to open Chat tab directly in Command mode and wire input focus ref', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="chat"
          chatModeRequest={{ mode: 'command', seq: 1 }}
        />
      </I18nProvider>
    );
    expect(html).toContain('data-mode="command"');
    expect(html).toContain('aria-pressed="true" data-mode="command"');
    expect(html).toContain('Describe what you want to do in natural language');

    const src = readFileSync(resolve(process.cwd(), 'src/components/AiSidebar.tsx'), 'utf8');
    expect(src).toContain('chatTextareaRef.current?.focus()');
    expect(src).toContain('chatModeRequest.seq === lastAppliedModeSeqRef.current');
  });

  it('lifts Agent run and Pipeline stage state and adds landmark/button aria attributes', () => {
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="chat"
        />
      </I18nProvider>
    );
    expect(html).toContain('aria-label="Waddle Dock"');
    expect(html).toContain('aria-label="Export Chat"');
    expect(html).toContain('aria-haspopup="menu"');
    expect(html).toContain('aria-expanded="false"');
    expect(html).toContain('aria-label="Clear"');
    expect(html).toContain('aria-label="Close"');
    expect(html).toContain('aria-label="Ask anything...');
    expect(html).toContain('id="btn-send-chat"');
    expect(html).toContain('aria-label="Chat"');

    const src = readFileSync(resolve(process.cwd(), 'src/components/AiSidebar.tsx'), 'utf8');
    expect(src).toContain('onSnapshotChange={setAgentRunSnapshot}');
    expect(src).toContain('refreshTrigger={approvalRefreshTrigger}');
    expect(src).toContain("if (nextState === 'awaiting_approval' && prevAgentRunStateRef.current !== 'awaiting_approval')");
    expect(src).toContain('onRequestTextChange={setAgentRunRequestText}');
    expect(src).toContain('stages={pipelineStages}');
    expect(src).toContain('onStagesChange={setPipelineStages}');
    expect(src).toContain('initialRunState={pipelineRunState}');
    expect(src).toContain('onRunStateChange={setPipelineRunState}');
    expect(src).toContain("if (e.key === 'Escape')");
  });

  it('auto-grows chat textarea up to 100px, scrolls past cap, and collapses when empty', () => {
    expect(CHAT_TEXTAREA_MAX_HEIGHT_PX).toBe(100);
    expect(computeChatTextareaHeight(24, '')).toEqual({
      heightPx: null,
      overflowY: 'hidden',
    });
    expect(computeChatTextareaHeight(56, 'line1\nline2')).toEqual({
      heightPx: 56,
      overflowY: 'hidden',
    });
    expect(computeChatTextareaHeight(100, 'l1\nl2\nl3\nl4')).toEqual({
      heightPx: 100,
      overflowY: 'hidden',
    });
    expect(computeChatTextareaHeight(180, 'l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8')).toEqual({
      heightPx: 100,
      overflowY: 'auto',
    });
    expect(computeChatTextareaHeight(Number.NaN, 'abc')).toEqual({
      heightPx: 0,
      overflowY: 'hidden',
    });

    const src = readFileSync(resolve(process.cwd(), 'src/components/AiSidebar.tsx'), 'utf8');
    expect(src).toContain("el.style.height = 'auto';");
    expect(src).toContain('computeChatTextareaHeight(el.scrollHeight, input)');
    expect(src).toContain("if (e.key === 'Enter' && !e.shiftKey)");

    const css = readFileSync(resolve(process.cwd(), 'src/index.css'), 'utf8');
    const inputBoxRule = css.match(/\.chat-input-box\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(inputBoxRule).toMatch(/align-items:\s*flex-end\s*;/);
    const textareaRule = css.match(/\.chat-textarea\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(textareaRule).toMatch(/max-height:\s*100px\s*;/);
    expect(textareaRule).toMatch(/min-width:\s*0\s*;/);
  });

  it('guards chat bubbles, markdown text, inline code, code blocks, and GFM tables against horizontal overflow', () => {
    const longToken = 'A'.repeat(120);
    const longUrl = `https://example.com/${'segment/'.repeat(15)}endpoint?token=abc123`;
    const longInlineCode = `very_long_identifier_${'x'.repeat(80)}`;
    const html = renderToStaticMarkup(
      <I18nProvider language="en-US">
        <AiSidebar
          isOpen={true}
          onClose={vi.fn()}
          context={baseContext}
          onInsertCommand={vi.fn()}
          onExecuteCommand={vi.fn()}
          activeTab="chat"
          initialMessages={[
            { id: 'u-long', role: 'user', content: longToken },
            {
              id: 'a-long',
              role: 'assistant',
              content: [
                longToken,
                '',
                longUrl,
                '',
                `Inline: \`${longInlineCode}\``,
                '',
                '```bash',
                `echo ${'long_arg_'.repeat(15)}`,
                '```',
                '',
                '| Col1 | Col2 | Col3 | Col4 | Col5 | Col6 |',
                '| --- | --- | --- | --- | --- | --- |',
                '| val1 | val2 | val3 | val4 | val5 | val6 |',
              ].join('\n'),
            },
          ]}
        />
      </I18nProvider>
    );
    expect(html).toContain(longToken);
    expect(html).toContain(longUrl);
    expect(html).toContain(`<code>${longInlineCode}</code>`);
    expect(html).toContain('<pre><code class="language-bash">echo ');
    // Step 9.0-6: fenced code block actions must sit outside <pre>, never <div/> or <pre/> nested inside <pre>.
    expect(html).not.toMatch(/<pre[^>]*>\s*<div/);
    expect(html).not.toMatch(/<pre[^>]*>\s*<pre/);
    expect(html).toContain('<div class="chat-table-scroll"><table>');

    const css = readFileSync(resolve(process.cwd(), 'src/index.css'), 'utf8');
    const historyRule = css.match(/\.chat-history\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(historyRule).toMatch(/min-width:\s*0\s*;/);

    const bubbleRule = css.match(/\.chat-bubble\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(bubbleRule).toMatch(/min-width:\s*0\s*;/);
    expect(bubbleRule).toMatch(/overflow-wrap:\s*anywhere\s*;/);

    const markdownRule = css.match(/\.chat-markdown\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(markdownRule).toMatch(/min-width:\s*0\s*;/);
    expect(markdownRule).toMatch(/overflow-wrap:\s*anywhere\s*;/);

    const inlineCodeRule = css.match(/\.chat-markdown code\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(inlineCodeRule).toMatch(/overflow-wrap:\s*anywhere\s*;/);

    const preRule = css.match(/\.chat-markdown pre\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(preRule).toMatch(/overflow-x:\s*auto\s*;/);
    expect(preRule).toMatch(/max-width:\s*100%\s*;/);

    const preCodeRule = css.match(/\.chat-markdown pre code\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(preCodeRule).toMatch(/overflow-wrap:\s*normal\s*;/);

    const tableScrollRule = css.match(/\.chat-table-scroll\s*\{([^}]*)\}/)?.[1] ?? '';
    expect(tableScrollRule).toMatch(/overflow-x:\s*auto\s*;/);
    expect(tableScrollRule).toMatch(/max-width:\s*100%\s*;/);
  });
});
