import { describe, expect, it } from 'vitest';
import {
  isLegacyLocalhostEndpoint,
  migrateLocalhostEndpointLocally,
  validateLocalAiEndpoint,
} from '../aiEndpointValidation';

describe('aiEndpointValidation (Step 3.6)', () => {
  it('accepts valid 127.0.0.1 endpoints with explicit unprivileged port and safe base path', () => {
    expect(validateLocalAiEndpoint('http://127.0.0.1:11434')).toEqual({
      valid: true,
      normalized: 'http://127.0.0.1:11434',
      isLegacyLocalhost: false,
    });
    expect(validateLocalAiEndpoint('http://127.0.0.1:1234/v1/')).toEqual({
      valid: true,
      normalized: 'http://127.0.0.1:1234/v1',
      isLegacyLocalhost: false,
    });
    expect(validateLocalAiEndpoint('https://127.0.0.1:9931/proxy/v1')).toEqual({
      valid: true,
      normalized: 'https://127.0.0.1:9931/proxy/v1',
      isLegacyLocalhost: false,
    });
  });

  it('detects legacy localhost without silently rewriting and allows explicit migration', () => {
    const legacy = 'http://localhost:11434';
    expect(isLegacyLocalhostEndpoint(legacy)).toBe(true);
    const res = validateLocalAiEndpoint(legacy);
    expect(res.valid).toBe(false);
    expect(res.isLegacyLocalhost).toBe(true);
    expect(migrateLocalhostEndpointLocally(legacy)).toBe('http://127.0.0.1:11434');
    expect(migrateLocalhostEndpointLocally('http://localhost:1234/v1')).toBe(
      'http://127.0.0.1:1234/v1'
    );
  });

  it('rejects remote hosts, IPv6 loopback, missing/privileged/leading-zero ports, and unsafe paths', () => {
    const invalidInputs = [
      '',
      'ftp://127.0.0.1:11434',
      'http://[::1]:11434',
      'http://192.168.1.10:11434',
      'https://api.openai.com:443/v1',
      'http://127.0.0.1',
      'http://127.0.0.1:80',
      'http://127.0.0.1:01234',
      'http://127.0.0.1:65536',
      'http://127.0.0.1:1234/v1?foo=bar',
      'http://127.0.0.1:1234/v1#frag',
      'http://127.0.0.1:1234/v1/../admin',
      'http://127.0.0.1:1234/%761',
    ];
    for (const input of invalidInputs) {
      expect(validateLocalAiEndpoint(input).valid, `expected invalid: ${input}`).toBe(false);
    }
  });
});
