import type { BuildInfo } from './tauriApi';

export function formatBuildInfoFull(info: BuildInfo): string {
  if (!info.commit || info.commit === 'unknown') {
    return 'Build unknown';
  }
  const state = info.dirty ? 'dirty' : 'clean';
  return `Build ${info.commit} · ${info.commit_date} · ${state}`;
}

export function formatBuildInfoShort(info: BuildInfo): string {
  if (!info.commit || info.commit === 'unknown') {
    return `v${info.version}`;
  }
  return `v${info.version}+${info.commit}${info.dirty ? '-dirty' : ''}`;
}
