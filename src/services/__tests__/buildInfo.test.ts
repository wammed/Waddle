import { describe, expect, it } from 'vitest';
import { formatBuildInfoFull, formatBuildInfoShort } from '../buildInfo';
import type { BuildInfo } from '../tauriApi';

const cleanInfo: BuildInfo = {
  version: '0.1.0',
  commit: 'fb1d756',
  commit_date: '2026-12-28',
  dirty: false,
};

const dirtyInfo: BuildInfo = {
  ...cleanInfo,
  dirty: true,
};

const unknownInfo: BuildInfo = {
  version: '0.1.0',
  commit: 'unknown',
  commit_date: 'unknown',
  dirty: false,
};

describe('buildInfo formatters', () => {
  it('formats full build identifier for clean, dirty, and unknown builds', () => {
    expect(formatBuildInfoFull(cleanInfo)).toBe('Build fb1d756 · 2026-12-28 · clean');
    expect(formatBuildInfoFull(dirtyInfo)).toBe('Build fb1d756 · 2026-12-28 · dirty');
    expect(formatBuildInfoFull(unknownInfo)).toBe('Build unknown');
  });

  it('formats short build identifier for clean, dirty, and unknown builds', () => {
    expect(formatBuildInfoShort(cleanInfo)).toBe('v0.1.0+fb1d756');
    expect(formatBuildInfoShort(dirtyInfo)).toBe('v0.1.0+fb1d756-dirty');
    expect(formatBuildInfoShort(unknownInfo)).toBe('v0.1.0');
  });
});
