import { describe, it, expect, vi } from 'vitest';
import {
  attachOscHandlers,
  decodeOsc633Command,
  EXECUTION_OUTPUT_MAX_LEN,
  OSC_633_E_MAX_LEN,
  OscExecutionTracker,
  parseOsc133,
  parseOsc633,
  parseOsc7,
} from '../oscParser';
import { maskSecrets } from '../secretMasker';

describe('oscParser (Step 0.4 §8 test matrix T-01..T-24)', () => {
  it('T-01: parses normal 133 A -> B -> 633;E -> C -> output -> D;0 sequence (BEL and ST)', () => {
    for (const termSeq of ['\x07', '\x1b\\']) {
      const tracker = new OscExecutionTracker();
      const { plainText } = tracker.feedPtyOutput(
        `\x1b]133;A${termSeq}\x1b]133;B${termSeq}\x1b]633;E;echo hi${termSeq}\x1b]133;C${termSeq}hi\r\n\x1b]133;D;0${termSeq}`
      );

      expect(plainText).toBe('hi\r\n');
      const rec = tracker.getLastCompletedRecord();
      expect(rec).not.toBeNull();
      expect(rec?.status).toBe('completed');
      expect(rec?.exitCode).toBe(0);
      expect(rec?.command).toBe('echo hi');
      expect(rec?.commandOrigin).toBe('osc633');
      expect(rec?.output).toBe('hi\r\n');
      expect(rec?.trust).toBe('confirmed');
    }
  });

  it('T-02: parses non-zero 133;D exit codes (1, 127, 130, 255) as failed', () => {
    for (const code of [1, 127, 130, 255]) {
      const tracker = new OscExecutionTracker();
      tracker.feedPtyOutput(
        `\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;failing_cmd\x07\x1b]133;C\x07err\r\n\x1b]133;D;${code}\x07`
      );
      const rec = tracker.getLastCompletedRecord();
      expect(rec?.exitCode).toBe(code);
      expect(rec?.status).toBe('failed');
    }
  });

  it('T-03: accepts Fish 4.x ;k=v parameters and decodes cmdline_url when 633;E is absent', () => {
    const tracker = new OscExecutionTracker();
    tracker.feedPtyOutput(
      '\x1b]133;A;click_events=1\x07\x1b]133;B\x07\x1b]133;C;cmdline_url=git%20status\x07On branch main\n\x1b]133;D;0\x07'
    );
    const rec = tracker.getLastCompletedRecord();
    expect(rec?.status).toBe('completed');
    expect(rec?.exitCode).toBe(0);
    expect(rec?.command).toBe('git status');
    expect(rec?.commandOrigin).toBe('osc133_cmdline_url');
  });

  it('T-04: decodes OSC 633;E escaped semicolon without delimiter confusion', () => {
    const ev = parseOsc633('E;echo a\\x3b echo b');
    expect(ev).not.toBeNull();
    expect(ev?.command).toBe('echo a; echo b');
  });

  it('T-05: enforces single-pass decoding to prevent double decoding (\\\\x3b -> literal \\x3b)', () => {
    const ev = parseOsc633("E;printf '\\\\x3b'");
    expect(ev).not.toBeNull();
    expect(ev?.command).toBe("printf '\\x3b'");
  });

  it('T-06: restores multiline commands escaped with \\x0a', () => {
    const ev = parseOsc633('E;for i in 1 2\\x0ado echo $i\\x0adone');
    expect(ev?.command).toBe('for i in 1 2\ndo echo $i\ndone');
  });

  it('T-07: preserves UTF-8 multibyte text and emoji in 633;E', () => {
    const ev = parseOsc633('E;echo "こんにちは 🚀"');
    expect(ev?.command).toBe('echo "こんにちは 🚀"');
  });

  it('T-08: truncates 633;E payloads over 16,384 chars and marks commandTruncated', () => {
    const oversized = `E;${'a'.repeat(20000)}`;
    const ev = parseOsc633(oversized);
    expect(ev).not.toBeNull();
    expect(ev?.command.length).toBe(OSC_633_E_MAX_LEN);
    expect(ev?.truncated).toBe(true);
  });

  it('T-09: handles invalid escapes like \\xZZ and trailing backslash without throwing', () => {
    const decoded = decodeOsc633Command('echo \\xZZ \\');
    expect(decoded.command).toBe('echo \\xZZ \\');
    expect(decoded.truncated).toBe(false);
  });

  it('T-10: validates optional nonce on 633;E (confirmed on match, inconsistent/unknown on mismatch)', () => {
    const nonce = '0123456789abcdef0123456789abcdef';
    const okEv = parseOsc633(`E;ls;${nonce}`, nonce);
    expect(okEv?.nonceMatched).toBe(true);
    expect(okEv?.trust).toBe('confirmed');
    expect(okEv?.inconsistent).toBe(false);

    const badEv = parseOsc633('E;ls;badnonce', nonce);
    expect(badEv?.nonceMatched).toBe(false);
    expect(badEv?.trust).toBe('unknown');
    expect(badEv?.inconsistent).toBe(true);
  });

  it('T-11: decodes percent-encoded UTF-8 paths in OSC 7', () => {
    const ev = parseOsc7('file://localhost/home/user/my%20dir/%E6%97%A5%E6%9C%AC%E8%AA%9E');
    expect(ev).toEqual({
      cwd: '/home/user/my dir/日本語',
      host: 'localhost',
    });
  });

  it('T-12: accepts empty host and matching local hostname in OSC 7', () => {
    expect(parseOsc7('file:///tmp', 'my-linux-box')).toEqual({ cwd: '/tmp', host: '' });
    expect(parseOsc7('file://MY-LINUX-BOX/var/log', 'my-linux-box')).toEqual({
      cwd: '/var/log',
      host: 'MY-LINUX-BOX',
    });
  });

  it('T-13: rejects remote hostnames in OSC 7 to protect local CWD', () => {
    expect(parseOsc7('file://remote-prod-server/etc', 'my-linux-box')).toBeNull();
  });

  it('T-14: safely rejects malformed OSC 7 schemes, invalid %, NUL bytes, and >4096 payloads', () => {
    expect(parseOsc7('http://localhost/a')).toBeNull();
    expect(parseOsc7('file://localhost/a%ZZ')).toBeNull();
    expect(parseOsc7('file://localhost/a\x00b')).toBeNull();
    expect(parseOsc7('file://localhost/' + 'x'.repeat(5000))).toBeNull();
  });

  it('T-15: handles OSC sequences split across arbitrary PTY byte chunks', () => {
    const tracker = new OscExecutionTracker();
    tracker.feedPtyOutput('\x1b]133;A\x07\x1b]133;B\x07');

    const chunks = ['\x1b', ']13', '3;C', '\x1b', '\\'];
    let combinedPlain = '';
    for (const chunk of chunks) {
      combinedPlain += tracker.feedPtyOutput(chunk).plainText;
    }

    expect(combinedPlain).toBe('');
    expect(tracker.getPhase()).toBe('EXECUTING');
  });

  it('T-16: isolates C..D output cleanly when D and next A+prompt arrive in the same chunk', () => {
    const tracker = new OscExecutionTracker();
    tracker.feedPtyOutput('\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;cmd\x07\x1b]133;C\x07');
    const { plainText } = tracker.feedPtyOutput(
      '出力A\x1b]133;D;0\x07\x1b]133;A\x07プロンプト> '
    );

    expect(plainText).toBe('出力Aプロンプト> ');
    const rec = tracker.getLastCompletedRecord();
    expect(rec?.output).toBe('出力A');
    expect(rec?.output).not.toContain('プロンプト');
    expect(tracker.getPhase()).toBe('PROMPT');
  });

  it('T-17: handles invalid or missing 133;D codes without fabricating exitCode=1 or 0', () => {
    expect(parseOsc133('D;abc')?.exitCode).toBeUndefined();
    expect(parseOsc133('D;999')?.exitCode).toBeUndefined();
    expect(parseOsc133('D;-1')?.exitCode).toBeUndefined();
    expect(parseOsc133('D')?.exitCode).toBeUndefined();
    expect(parseOsc133('Z;foo')).toBeNull();

    const tracker = new OscExecutionTracker();
    tracker.feedPtyOutput('\x1b]133;A\x07\x1b]133;C\x07\x1b]133;D;abc\x07');
    const rec = tracker.getLastCompletedRecord();
    expect(rec?.exitCode).toBeUndefined();
    expect(rec?.status).toBe('unknown');
  });

  it('T-18: recovers safely after unterminated 5,000-char OSC followed by ST or fresh 133;A', () => {
    const tracker = new OscExecutionTracker();
    tracker.feedPtyOutput(`\x1b]133;${'x'.repeat(5000)}\x1b\\`);
    tracker.feedPtyOutput('\x1b]133;A\x07');
    expect(tracker.getPhase()).toBe('PROMPT');

    const tracker2 = new OscExecutionTracker();
    tracker2.feedPtyOutput(`\x1b]133;${'y'.repeat(5000)}`);
    tracker2.feedPtyOutput('\x1b]133;A\x07');
    expect(tracker2.getPhase()).toBe('PROMPT');
  });

  it('T-19: passes unrelated OSC (3008, 11;?, 0) and Kitty APC (\\x1b_G...) through untouched', () => {
    const tracker = new OscExecutionTracker();
    const input =
      '\x1b]3008;start=abc\x07\x1b]11;?\x07\x1b]0;title\x07\x1b_Gi=1,a=q;\x1b\\normal text';
    const { plainText } = tracker.feedPtyOutput(input);
    expect(plainText).toBe(input);
  });

  it('T-20: preserves BEL/ST when SecretMasker masks secrets inside OSC 633;E and OSC 7', () => {
    const rawChunk =
      '\x1b]133;A\x07\x1b]133;B\x07' +
      maskSecrets('\x1b]633;E;export API_KEY=supersecret1234\x07').maskedText +
      '\x1b]133;C\x07' +
      maskSecrets('\x1b]7;file://localhost/tmp/token=abcdefghij\x1b\\').maskedText +
      'visible output\x1b]133;D;0\x07';

    const tracker = new OscExecutionTracker();
    const { plainText } = tracker.feedPtyOutput(rawChunk);

    expect(plainText).toBe('visible output');
    expect(tracker.getCwd()).toContain('/tmp/token=');
    expect(tracker.getCwd()).not.toContain('abcdefghij');
    const rec = tracker.getLastCompletedRecord();
    expect(rec?.command).not.toContain('supersecret1234');
    expect(rec?.maskedCommand).toContain('••••••••[REDACTED]');
  });

  it('T-21: clamps execution output to tail 32KB and applies SecretMasker even on >16KB dumps', () => {
    const tracker = new OscExecutionTracker();
    const headPadding = 'A'.repeat(40000);
    const tailSecret = '\nexport API_KEY=supersecret12345678\n' + 'B'.repeat(1000);

    tracker.feedPtyOutput(
      `\x1b]133;A\x07\x1b]133;C\x07${headPadding}${tailSecret}\x1b]133;D;0\x07`
    );

    const rec = tracker.getLastCompletedRecord();
    expect(rec).not.toBeNull();
    expect(rec?.outputTruncated).toBe(true);
    expect(rec?.output.length).toBeLessThanOrEqual(EXECUTION_OUTPUT_MAX_LEN);
    expect(rec?.output).not.toContain('supersecret12345678');
    expect(rec?.output).toContain('••••••••[REDACTED]');
  });

  it('T-22: ignores isolated D in IDLE and finalizes interrupted execution as unknown when A arrives early', () => {
    const onInconsistency = vi.fn();
    const tracker = new OscExecutionTracker({ callbacks: { onInconsistency } });

    tracker.feedPtyOutput('\x1b]133;D;0\x07');
    expect(tracker.getPhase()).toBe('IDLE');
    expect(tracker.getCompletedRecords()).toHaveLength(0);
    expect(onInconsistency).toHaveBeenCalledTimes(1);

    tracker.feedPtyOutput('\x1b]133;A\x07\x1b]133;C\x07partial\x1b]133;A\x07');
    const rec = tracker.getLastCompletedRecord();
    expect(rec?.status).toBe('unknown');
    expect(rec?.exitCode).toBeUndefined();
    expect(tracker.getPhase()).toBe('PROMPT');
  });

  it('T-23: detects spoofed child OSC 133;D followed by real 133;D and marks record unknown', () => {
    const tracker = new OscExecutionTracker();
    tracker.setExpectedExecutedCommand('cat evil.log');
    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]633;E;cat evil.log\x07\x1b]133;C\x07fake\x1b]133;D;0\x07more\x1b]133;D;1\x07'
    );

    const rec = tracker.getLastCompletedRecord();
    expect(rec?.status).toBe('unknown');
    expect(rec?.exitCode).toBeUndefined();
    expect(rec?.inconsistent).toBe(true);
    expect(tracker.getInconsistencies().length).toBeGreaterThanOrEqual(1);
  });

  it('T-24: switches permanently to unsupported/fallback mode after 3 manual commands without OSC', () => {
    const onFallbackChanged = vi.fn();
    const tracker = new OscExecutionTracker({ callbacks: { onFallbackChanged } });

    expect(tracker.isOscSupported()).toBe(true);
    tracker.noteManualCommandInput('echo 1');
    tracker.noteManualCommandInput('echo 2');
    expect(tracker.isOscSupported()).toBe(true);
    tracker.noteManualCommandInput('echo 3');
    expect(tracker.isOscSupported()).toBe(false);
    expect(onFallbackChanged).toHaveBeenCalledWith(false);
    expect(tracker.getCompletedRecords()).toHaveLength(0);
  });

  it('attachOscHandlers registers synchronous boolean(true) handlers and disposes cleanly', () => {
    const handlers = new Map<number, (data: string) => boolean | Promise<boolean>>();
    const dispose133 = vi.fn();
    const dispose633 = vi.fn();
    const dispose7 = vi.fn();

    const fakeTerm = {
      parser: {
        registerOscHandler: vi.fn((id: number, cb: (data: string) => boolean | Promise<boolean>) => {
          handlers.set(id, cb);
          return {
            dispose: id === 133 ? dispose133 : id === 633 ? dispose633 : dispose7,
          };
        }),
      },
    } as any;

    const tracker = new OscExecutionTracker();
    const registration = attachOscHandlers(fakeTerm, tracker);

    expect(handlers.has(133)).toBe(true);
    expect(handlers.has(633)).toBe(true);
    expect(handlers.has(7)).toBe(true);

    expect(handlers.get(7)?.('file://localhost/home/user')).toBe(true);
    expect(handlers.get(633)?.('E;ls -la')).toBe(true);
    expect(handlers.get(133)?.('C')).toBe(true);
    expect(handlers.get(133)?.('D;0')).toBe(true);

    expect(tracker.getCwd()).toBe('/home/user');
    expect(tracker.getLastCompletedRecord()?.command).toBe('ls -la');
    expect(tracker.getLastCompletedRecord()?.exitCode).toBe(0);

    registration.dispose();
    expect(dispose133).toHaveBeenCalledTimes(1);
    expect(dispose633).toHaveBeenCalledTimes(1);
    expect(dispose7).toHaveBeenCalledTimes(1);
  });

  it('Fish 4.x order: attaches verified 633;E arriving immediately after 133;C;cmdline_url=...', () => {
    const tracker = new OscExecutionTracker({ expectedNonce: 'nonce123' });
    tracker.feedPtyOutput(
      '\x1b]133;A;click_events=1\x1b\\\x1b]133;B\x1b\\\x1b]133;C;cmdline_url=echo%20hi\x1b\\\x1b]633;E;echo hi;nonce123\x07hello\n\x1b]133;D;0\x1b\\'
    );

    const rec = tracker.getLastCompletedRecord();
    expect(rec).not.toBeNull();
    expect(rec?.commandOrigin).toBe('osc633');
    expect(rec?.trust).toBe('confirmed');
    expect(rec?.inconsistent).toBe(false);
    expect(rec?.command).toBe('echo hi');
    expect(rec?.exitCode).toBe(0);
    expect(rec?.output).toBe('hello\n');
  });

  it('Fish 4.x order: rejects spoofed 633;E with mismatched nonce arriving after 133;C', () => {
    const tracker = new OscExecutionTracker({ expectedNonce: 'nonce123' });
    tracker.feedPtyOutput(
      '\x1b]133;A;click_events=1\x1b\\\x1b]133;B\x1b\\\x1b]133;C;cmdline_url=ls\x1b\\\x1b]633;E;rm -rf /;badnonce\x07\x1b]133;D;0\x1b\\'
    );

    const rec = tracker.getLastCompletedRecord();
    expect(rec).not.toBeNull();
    expect(rec?.command).toBe('ls');
    expect(rec?.commandOrigin).toBe('osc133_cmdline_url');
    expect(
      tracker.getInconsistencies().some((e) => e.reason === 'osc_633_nonce_mismatch_during_exec')
    ).toBe(true);
  });

  it('parseOsc7 rejects parent traversal (..), preserves ..hidden dirs, and normalizes trailing slashes', () => {
    expect(parseOsc7('file://localhost/tmp/../etc')).toBeNull();
    expect(parseOsc7('file://localhost/home/user/..')).toBeNull();
    expect(parseOsc7('file://localhost/home/user/%2e%2e/etc')).toBeNull();
    expect(parseOsc7('file://localhost/home/user/..hidden')).toEqual({
      cwd: '/home/user/..hidden',
      host: 'localhost',
    });
    expect(parseOsc7('file://localhost/tmp/')).toEqual({
      cwd: '/tmp',
      host: 'localhost',
    });
    expect(parseOsc7('file://localhost///')).toEqual({
      cwd: '/',
      host: 'localhost',
    });
  });

  it('OscExecutionTracker.setLocalHostname dynamically enables matching hostnames and rejects remote ones', () => {
    const onCwdChange = vi.fn();
    const tracker = new OscExecutionTracker({
      localHostname: null,
      callbacks: { onCwdChange },
    });

    // Before setLocalHostname, a named host other than localhost is rejected
    tracker.feedPtyOutput('\x1b]7;file://waddle-box/tmp/one/\x07');
    expect(onCwdChange).not.toHaveBeenCalled();

    // After async systemInfo.hostname resolves, matching hostname updates CWD
    tracker.setLocalHostname('waddle-box');
    tracker.feedPtyOutput('\x1b]7;file://WADDLE-BOX/tmp/two/\x07');
    expect(onCwdChange).toHaveBeenCalledTimes(1);
    expect(onCwdChange).toHaveBeenCalledWith({
      cwd: '/tmp/two',
      host: 'WADDLE-BOX',
    });
    expect(tracker.getCwd()).toBe('/tmp/two');

    // Remote hostnames remain rejected
    tracker.feedPtyOutput('\x1b]7;file://other-host/etc\x07');
    expect(onCwdChange).toHaveBeenCalledTimes(1);
    expect(tracker.getCwd()).toBe('/tmp/two');
  });

  it('nested shell emitting external 633;E with mismatched nonce is rejected while parent session recovers cleanly', () => {
    const tracker = new OscExecutionTracker({ expectedNonce: 'parent_nonce_123' });

    // Parent command executes, then child emits spoofed/external 633;E with mismatched nonce
    tracker.feedPtyOutput(
      '\x1b]133;A;click_events=1\x1b\\\x1b]133;B\x1b\\\x1b]133;C;cmdline_url=fish\x1b\\' +
        '\x1b]633;E;whoami;badnonce\x07\x1b]133;D;0\x1b\\'
    );

    const firstRec = tracker.getLastCompletedRecord();
    expect(firstRec?.command).toBe('fish');
    expect(firstRec?.commandOrigin).toBe('osc133_cmdline_url');
    expect(
      tracker.getInconsistencies().some((e) => e.reason === 'osc_633_nonce_mismatch_during_exec')
    ).toBe(true);

    // Parent session continues with matching nonce
    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;pwd;parent_nonce_123\x07\x1b]133;C\x07/home/user\n\x1b]133;D;0\x07'
    );
    const secondRec = tracker.getLastCompletedRecord();
    expect(secondRec?.command).toBe('pwd');
    expect(secondRec?.trust).toBe('confirmed');
    expect(secondRec?.inconsistent).toBe(false);
    expect(secondRec?.exitCode).toBe(0);
  });

  it('runtime fallback callback fires at most once even after additional manual commands', () => {
    const onFallbackChanged = vi.fn();
    const tracker = new OscExecutionTracker({ callbacks: { onFallbackChanged } });

    tracker.noteManualCommandInput('echo 1');
    tracker.noteManualCommandInput('echo 2');
    tracker.noteManualCommandInput('echo 3');
    tracker.noteManualCommandInput('echo 4');

    expect(onFallbackChanged).toHaveBeenCalledTimes(1);
    expect(onFallbackChanged).toHaveBeenCalledWith(false);
    expect(tracker.isOscSupported()).toBe(false);
  });

  it('recovers oscSupported to true and notifies onFallbackChanged(true) when OSC 133 cycle completes', () => {
    const onFallbackChanged = vi.fn();
    const tracker = new OscExecutionTracker({ callbacks: { onFallbackChanged } });

    tracker.noteManualCommandInput('echo 1');
    tracker.noteManualCommandInput('echo 2');
    tracker.noteManualCommandInput('echo 3');
    expect(tracker.isOscSupported()).toBe(false);

    tracker.feedPtyOutput(
      '\x1b]133;A\x07\x1b]133;B\x07\x1b]633;E;pwd\x07\x1b]133;C\x07/tmp\r\n\x1b]133;D;0\x07'
    );
    expect(tracker.isOscSupported()).toBe(true);
    expect(onFallbackChanged).toHaveBeenLastCalledWith(true);
  });
});
