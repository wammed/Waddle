export interface LineJumpRange {
  start: number;
  end: number;
  line: number;
  totalLines: number;
}

export interface FileLineReference {
  rawPath: string;
  resolvedPath: string;
  displayLabel: string;
  line: number;
}

/**
 * Compute clamped 1-based line character offsets for a textarea value.
 * Excludes trailing newline characters (`\n` and `\r\n`).
 */
export function computeLineJumpRange(content: string, targetLine: number): LineJumpRange {
  const lines = content.length === 0 ? [''] : content.split('\n');
  const totalLines = lines.length;
  const normalized = Number.isFinite(targetLine) ? Math.floor(targetLine) : 1;
  const clampedLine = Math.min(Math.max(normalized, 1), totalLines);

  let start = 0;
  for (let i = 0; i < clampedLine - 1; i++) {
    start += lines[i].length + 1; // +1 for '\n'
  }
  const rawLine = lines[clampedLine - 1] ?? '';
  const lineLength = rawLine.endsWith('\r') ? rawLine.length - 1 : rawLine.length;

  return {
    start,
    end: start + lineLength,
    line: clampedLine,
    totalLines,
  };
}

function getBasename(filePath: string): string {
  const parts = filePath.split('/');
  return parts[parts.length - 1] || filePath;
}

function resolveReferencePath(rawPath: string, baseCwd?: string): string {
  if (rawPath.startsWith('/') || rawPath.startsWith('~/')) {
    return rawPath;
  }
  const cleaned = rawPath.replace(/^\.\//, '');
  if (baseCwd && baseCwd.trim()) {
    return `${baseCwd.replace(/\/+$/, '')}/${cleaned}`;
  }
  return cleaned;
}

/**
 * Extract genuine file:line references present in real diagnostic or command output text.
 * Never fabricates paths or line numbers; rejects URLs, timestamps, and host:port patterns.
 */
export function extractFileLineReferences(
  text: string | null | undefined,
  baseCwd?: string,
  maxResults = 5
): FileLineReference[] {
  if (!text || !text.trim() || maxResults <= 0) return [];

  const results: FileLineReference[] = [];
  const seen = new Set<string>();

  const pushRef = (rawPath: string, lineStr: string) => {
    if (results.length >= maxResults) return;
    const trimmedPath = rawPath.trim();
    const lineNum = Number.parseInt(lineStr, 10);
    if (!trimmedPath || !Number.isFinite(lineNum) || lineNum < 1) return;
    // Require an alphabetic file extension so host:port (127.0.0.1:8080) and timestamps are ignored
    if (!/\.[A-Za-z][A-Za-z0-9]{0,9}$/.test(trimmedPath)) return;

    const resolvedPath = resolveReferencePath(trimmedPath, baseCwd);
    const key = `${resolvedPath}:${lineNum}`;
    if (seen.has(key)) return;
    seen.add(key);

    results.push({
      rawPath: trimmedPath,
      resolvedPath,
      displayLabel: `${getBasename(trimmedPath)}:${lineNum}`,
      line: lineNum,
    });
  };

  // 1. Python traceback format: File "path/to/file.py", line 42
  const pyRegex = /File "([^"\n]+)", line (\d+)/g;
  for (const match of text.matchAll(pyRegex)) {
    pushRef(match[1], match[2]);
  }

  // 2. TypeScript / MSBuild format: src/App.tsx(42,10)
  const tsParenRegex = /((?:~\/|\/|\.\.?\/)?[A-Za-z0-9_@.-]+(?:\/[A-Za-z0-9_@.-]+)*\.[A-Za-z][A-Za-z0-9]{0,9})\((\d+)(?:,\d+)?\)/g;
  for (const match of text.matchAll(tsParenRegex)) {
    pushRef(match[1], match[2]);
  }

  // 3. Standard compiler/tool format: path/to/file.ext:42 or path/to/file.ext:42:5
  const colonRegex = /(?:^|[\s(>'"`])((?:~\/|\/|\.\.?\/)?[A-Za-z0-9_@.-]+(?:\/[A-Za-z0-9_@.-]+)*\.[A-Za-z][A-Za-z0-9]{0,9}):(\d+)(?::\d+)?/g;
  for (const match of text.matchAll(colonRegex)) {
    const startIdx = match.index ?? 0;
    const prefix = text.slice(Math.max(0, startIdx - 12), startIdx + match[0].length);
    if (prefix.includes('://')) continue; // skip URLs
    pushRef(match[1], match[2]);
  }

  return results;
}
