/**
 * Client-side mirror of `LocalAiEndpoint` (Step 3.4 / Step 3.6) so invalid
 * endpoints are rejected immediately before invoking save, and legacy
 * `http://localhost:...` settings can be detected without silent rewriting (D-P0-05).
 */

const SAFE_BASE_PATH_RE = /^\/[A-Za-z0-9._~/-]*$/;

export interface EndpointValidationResult {
  valid: boolean;
  normalized?: string;
  error?: string;
  isLegacyLocalhost: boolean;
}

/**
 * Returns true if the URL uses a legacy `localhost` host with http/https.
 * Does NOT rewrite the URL automatically (D-P0-05).
 */
export function isLegacyLocalhostEndpoint(raw: string): boolean {
  const trimmed = raw.trim();
  const rest = trimmed.startsWith('http://')
    ? trimmed.slice('http://'.length)
    : trimmed.startsWith('https://')
      ? trimmed.slice('https://'.length)
      : null;
  if (!rest) return false;
  const authority = rest.split('/')[0] ?? '';
  if (authority.includes('@') || authority.includes('?') || authority.includes('#')) {
    return false;
  }
  const colonIdx = authority.indexOf(':');
  const host = (colonIdx >= 0 ? authority.slice(0, colonIdx) : authority).toLowerCase();
  return host === 'localhost';
}

/**
 * Computes the explicit 1-click migration string from `http(s)://localhost:...`
 * to `http(s)://127.0.0.1:...` purely for local preview/UI use when IPC is unavailable.
 */
export function migrateLocalhostEndpointLocally(raw: string): string | null {
  const trimmed = raw.trim();
  const scheme = trimmed.startsWith('http://')
    ? 'http://'
    : trimmed.startsWith('https://')
      ? 'https://'
      : null;
  if (!scheme) return null;
  const rest = trimmed.slice(scheme.length);
  const slashIdx = rest.indexOf('/');
  const authority = slashIdx >= 0 ? rest.slice(0, slashIdx) : rest;
  const pathPart = slashIdx >= 0 ? rest.slice(slashIdx) : '';
  const colonIdx = authority.indexOf(':');
  const host = (colonIdx >= 0 ? authority.slice(0, colonIdx) : authority).toLowerCase();
  if (host !== 'localhost') return null;
  const portPart = colonIdx >= 0 ? authority.slice(colonIdx + 1) : '';
  const candidate = `${scheme}127.0.0.1${portPart ? `:${portPart}` : ''}${pathPart}`;
  const checked = validateLocalAiEndpoint(candidate);
  return checked.valid ? checked.normalized ?? candidate : null;
}

/**
 * Validates a local AI endpoint string using the exact D-C1 / D-P0-04 / 1-A rules:
 * - Scheme: `http://` or `https://` only
 * - Host: IPv4 literal `127.0.0.1` only
 * - Port: explicit `1024..=65535`, no leading zero
 * - Path: empty or normalized safe base path (`[A-Za-z0-9._~/-]`, max 128 chars,
 *   no `%`, `..`, `.`, `//`, query, or fragment)
 */
export function validateLocalAiEndpoint(raw: string): EndpointValidationResult {
  const trimmed = raw.trim();
  const legacy = isLegacyLocalhostEndpoint(trimmed);

  if (!trimmed) {
    return {
      valid: false,
      error: 'Endpoint cannot be empty.',
      isLegacyLocalhost: false,
    };
  }

  for (let i = 0; i < trimmed.length; i += 1) {
    const code = trimmed.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) {
      return {
        valid: false,
        error: 'Endpoint contains control characters.',
        isLegacyLocalhost: legacy,
      };
    }
  }

  const scheme = trimmed.startsWith('http://')
    ? 'http'
    : trimmed.startsWith('https://')
      ? 'https'
      : null;
  if (!scheme) {
    return {
      valid: false,
      error: 'Endpoint must start with http:// or https://.',
      isLegacyLocalhost: legacy,
    };
  }

  const rest = trimmed.slice(scheme.length + 3);
  if (rest.includes('?') || rest.includes('#')) {
    return {
      valid: false,
      error: 'Endpoint must not include query parameters or fragments.',
      isLegacyLocalhost: legacy,
    };
  }

  const slashIdx = rest.indexOf('/');
  const authority = slashIdx >= 0 ? rest.slice(0, slashIdx) : rest;
  const rawPath = slashIdx >= 0 ? rest.slice(slashIdx) : '';

  if (authority.includes('@')) {
    return {
      valid: false,
      error: 'Endpoint must not include userinfo.',
      isLegacyLocalhost: legacy,
    };
  }

  const colonIdx = authority.indexOf(':');
  if (colonIdx < 0) {
    return {
      valid: false,
      error: legacy
        ? 'Legacy localhost endpoint is not allowed; migrate to 127.0.0.1 with an explicit port.'
        : 'Endpoint must include an explicit port (1024-65535).',
      isLegacyLocalhost: legacy,
    };
  }

  const host = authority.slice(0, colonIdx);
  const portStr = authority.slice(colonIdx + 1);
  if (host !== '127.0.0.1') {
    return {
      valid: false,
      error: legacy
        ? 'Legacy localhost endpoint is blocked by security policy; use 127.0.0.1.'
        : 'Only IPv4 loopback literal 127.0.0.1 is allowed.',
      isLegacyLocalhost: legacy,
    };
  }

  if (!/^\d+$/.test(portStr) || portStr.startsWith('0')) {
    return {
      valid: false,
      error: 'Port must be an integer between 1024 and 65535 with no leading zero.',
      isLegacyLocalhost: false,
    };
  }
  const port = Number(portStr);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) {
    return {
      valid: false,
      error: 'Port must be between 1024 and 65535.',
      isLegacyLocalhost: false,
    };
  }

  let normalizedPath = '';
  if (rawPath && rawPath !== '/') {
    if (rawPath.length > 128) {
      return {
        valid: false,
        error: 'API base path must not exceed 128 characters.',
        isLegacyLocalhost: false,
      };
    }
    if (rawPath.includes('%') || rawPath.includes('..') || rawPath.includes('//')) {
      return {
        valid: false,
        error: 'API base path contains disallowed sequences.',
        isLegacyLocalhost: false,
      };
    }
    if (!SAFE_BASE_PATH_RE.test(rawPath)) {
      return {
        valid: false,
        error: 'API base path contains invalid characters.',
        isLegacyLocalhost: false,
      };
    }
    const stripped = rawPath.replace(/\/+$/, '');
    const segments = stripped.slice(1).split('/');
    if (segments.some((seg) => seg === '' || seg === '.' || seg === '..')) {
      return {
        valid: false,
        error: 'API base path contains invalid dot or empty segments.',
        isLegacyLocalhost: false,
      };
    }
    normalizedPath = stripped;
  }

  return {
    valid: true,
    normalized: `${scheme}://127.0.0.1:${port}${normalizedPath}`,
    isLegacyLocalhost: false,
  };
}
