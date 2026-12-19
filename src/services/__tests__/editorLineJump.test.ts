import { describe, it, expect } from 'vitest';
import { computeLineJumpRange, extractFileLineReferences } from '../editorLineJump';

describe('computeLineJumpRange', () => {
  it('handles empty content by returning line 1 range [0, 0]', () => {
    expect(computeLineJumpRange('', 1)).toEqual({
      start: 0,
      end: 0,
      line: 1,
      totalLines: 1,
    });
    expect(computeLineJumpRange('', 10)).toEqual({
      start: 0,
      end: 0,
      line: 1,
      totalLines: 1,
    });
  });

  it('clamps non-positive and non-finite line numbers to line 1', () => {
    const content = 'alpha\nbeta\ngamma';
    expect(computeLineJumpRange(content, 0)).toEqual({
      start: 0,
      end: 5,
      line: 1,
      totalLines: 3,
    });
    expect(computeLineJumpRange(content, -5)).toEqual({
      start: 0,
      end: 5,
      line: 1,
      totalLines: 3,
    });
    expect(computeLineJumpRange(content, Number.NaN)).toEqual({
      start: 0,
      end: 5,
      line: 1,
      totalLines: 3,
    });
  });

  it('selects middle line excluding trailing LF', () => {
    const content = 'line1\nline two\nline3';
    const range = computeLineJumpRange(content, 2);
    expect(range).toEqual({
      start: 6,
      end: 14,
      line: 2,
      totalLines: 3,
    });
    expect(content.slice(range.start, range.end)).toBe('line two');
  });

  it('excludes trailing CR on CRLF lines', () => {
    const content = 'first\r\nsecond\r\nthird';
    const range = computeLineJumpRange(content, 2);
    expect(range).toEqual({
      start: 7,
      end: 13,
      line: 2,
      totalLines: 3,
    });
    expect(content.slice(range.start, range.end)).toBe('second');
  });

  it('clamps out-of-range line numbers to the final line', () => {
    const content = 'one\ntwo\nthree';
    const range = computeLineJumpRange(content, 99);
    expect(range).toEqual({
      start: 8,
      end: 13,
      line: 3,
      totalLines: 3,
    });
    expect(content.slice(range.start, range.end)).toBe('three');
  });

  it('truncates fractional line numbers before clamping', () => {
    const content = 'one\ntwo\nthree';
    expect(computeLineJumpRange(content, 2.9)).toEqual({
      start: 4,
      end: 7,
      line: 2,
      totalLines: 3,
    });
  });
});

describe('extractFileLineReferences', () => {
  it('returns empty array for empty or whitespace text', () => {
    expect(extractFileLineReferences(null, '/repo')).toEqual([]);
    expect(extractFileLineReferences(undefined, '/repo')).toEqual([]);
    expect(extractFileLineReferences('   \n  ', '/repo')).toEqual([]);
  });

  it('extracts Rust/compiler colon format and resolves relative paths against baseCwd', () => {
    const text = 'error[E0308]: mismatched types\n --> src/lib.rs:42:5\n';
    expect(extractFileLineReferences(text, '/home/user/app')).toEqual([
      {
        rawPath: 'src/lib.rs',
        resolvedPath: '/home/user/app/src/lib.rs',
        displayLabel: 'lib.rs:42',
        line: 42,
      },
    ]);
  });

  it('extracts TypeScript/MSBuild parenthesis format', () => {
    const text = 'src/App.tsx(12,3): error TS2322: Type string is not assignable.';
    expect(extractFileLineReferences(text, '/home/user/app/')).toEqual([
      {
        rawPath: 'src/App.tsx',
        resolvedPath: '/home/user/app/src/App.tsx',
        displayLabel: 'App.tsx:12',
        line: 12,
      },
    ]);
  });

  it('extracts Python traceback format and preserves absolute/home paths', () => {
    const text = '  File "/opt/svc/app.py", line 17, in main\n  File "~/work/util.py", line 8';
    expect(extractFileLineReferences(text, '/repo')).toEqual([
      {
        rawPath: '/opt/svc/app.py',
        resolvedPath: '/opt/svc/app.py',
        displayLabel: 'app.py:17',
        line: 17,
      },
      {
        rawPath: '~/work/util.py',
        resolvedPath: '~/work/util.py',
        displayLabel: 'util.py:8',
        line: 8,
      },
    ]);
  });

  it('rejects URLs, host:port pairs, timestamps, and line 0', () => {
    const text = [
      'fetch failed: https://example.com:443/api',
      'http://localhost:3000/health',
      'listening on 127.0.0.1:8080',
      'timestamp 12:34:56',
      'bad.rs:0',
    ].join('\n');
    expect(extractFileLineReferences(text, '/repo')).toEqual([]);
  });

  it('deduplicates identical resolvedPath:line pairs and enforces maxResults cap', () => {
    const text = [
      './src/a.ts:10:1',
      'src/a.ts:10:9',
      'src/b.ts:20',
      'src/c.ts:30',
      'src/d.ts:40',
      'src/e.ts:50',
      'src/f.ts:60',
    ].join('\n');
    const refs = extractFileLineReferences(text, '/repo', 5);
    expect(refs).toHaveLength(5);
    expect(refs.map((r) => r.displayLabel)).toEqual([
      'a.ts:10',
      'b.ts:20',
      'c.ts:30',
      'd.ts:40',
      'e.ts:50',
    ]);
  });
});
