import { test, expect } from '@playwright/test';

test.describe('Waddle Visual Regression Testing', () => {
  test.beforeEach(async ({ page }) => {
    page.on('console', (msg) => console.log('PAGE LOG:', msg.text()));
    page.on('pageerror', (err) => console.error('PAGE ERROR:', err.message));

    // Navigate to visual harness page
    await page.goto('/tests/visual/index.html');
    await page.waitForSelector('body[data-harness-ready="true"]', { timeout: 15000 });
    // Wait for canvas elements to paint
    await page.waitForTimeout(600);
  });

  test('TC-VISUAL-01: Kitty Unicode Placeholder (U+10EEEE) suppresses tofu and renders image', async ({ page }) => {
    const termContainer = page.locator('#term-unicode');
    await expect(termContainer).toBeVisible();
    await expect(termContainer).toHaveScreenshot('unicode-placeholder-tofu-free.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-02: TUI preview box borders and image alignment (Yazi / Ranger)', async ({ page }) => {
    const termContainer = page.locator('#term-tui');
    await expect(termContainer).toBeVisible();
    await expect(termContainer).toHaveScreenshot('tui-preview-alignment.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-03: High-Voltage Neon theme rendering and color fidelity', async ({ page }) => {
    const termContainer = page.locator('#term-neon');
    await expect(termContainer).toBeVisible();
    await expect(termContainer).toHaveScreenshot('high-voltage-neon-theme.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-04: Main Waddle Application UI Layout & Shell', async ({ page }) => {
    await page.goto('/');
    await page.waitForSelector('#root', { timeout: 10000 });
    await page.waitForTimeout(600);
    const root = page.locator('#root');
    await expect(root).toBeVisible();
    await expect(root).toHaveScreenshot('waddle-main-app-ui.png', {
      maxDiffPixelRatio: 0.05,
    });
  });
});

test.describe('Waddle Panel State Visual Regression', () => {
  test.beforeEach(async ({ page }) => {
    const errors: string[] = [];
    page.on('pageerror', (err) => {
      errors.push(err.message);
      console.error('PAGE ERROR:', err.message);
    });
    // Freeze Date.now() for deterministic TTL countdown rendering (without pausing timers)
    await page.addInitScript(() => {
      const fixed = Date.parse('2026-12-26T12:00:00Z');
      Date.now = () => fixed;
    });
    await page.goto('/tests/visual/panels.html');
    await page.waitForSelector('body[data-panels-ready="true"]', { timeout: 15000 });
    await page.evaluate(async () => {
      await document.fonts.ready;
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    });
    expect(errors).toEqual([]);
  });

  test('TC-VISUAL-05: Approval card pending state with TTL', async ({ page }) => {
    const panel = page.locator('#panel-approval-pending');
    await expect(panel).toBeVisible();
    await expect(panel.getByTestId('agent-approval-ttl')).toBeVisible();
    await expect(panel).toHaveScreenshot('approval-card-pending.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-06: Approval card approved not-executed state', async ({ page }) => {
    const panel = page.locator('#panel-approval-approved');
    await expect(panel).toBeVisible();
    await expect(panel).toHaveScreenshot('approval-card-approved-unexecuted.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-07: Agent Run panel running state', async ({ page }) => {
    const panel = page.locator('#panel-agent-run-running');
    await expect(panel).toBeVisible();
    await expect(panel).toHaveScreenshot('agent-run-running.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-08: Agent Run panel completed terminal state', async ({ page }) => {
    const panel = page.locator('#panel-agent-run-completed');
    await expect(panel).toBeVisible();
    await expect(panel).toHaveScreenshot('agent-run-completed.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-09: Pipeline panel stage editing state', async ({ page }) => {
    const panel = page.locator('#panel-pipeline-editing');
    await expect(panel).toBeVisible();
    await expect(panel).toHaveScreenshot('pipeline-editing.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-10: Pipeline panel evaluation result (Review)', async ({ page }) => {
    const panel = page.locator('#panel-pipeline-eval-review');
    await expect(panel).toBeVisible();
    await expect(panel).toHaveScreenshot('pipeline-eval-review.png', {
      maxDiffPixelRatio: 0.05,
    });
  });

  test('TC-VISUAL-11: History panel commands view with source labels', async ({ page }) => {
    const panel = page.locator('#panel-history-normal');
    await expect(panel).toBeVisible();
    await expect(panel.locator('[data-record-id]')).toHaveCount(3);
    await expect(panel).toHaveScreenshot('history-commands-normal.png', {
      maxDiffPixelRatio: 0.05,
    });
  });
});
