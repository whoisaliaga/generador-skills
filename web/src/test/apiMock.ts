import { vi } from 'vitest';
import type { Mock } from 'vitest';
import type { api } from '../api/client';

type ApiShape = typeof api;

export type ApiMocks = { [K in keyof ApiShape]: Mock<ApiShape[K]> };

const KEYS: (keyof ApiShape)[] = [
  'status',
  'saveSecret',
  'removeSecret',
  'saveSettings',
  'liveCheck',
  'skills',
  'skill',
  'saveSkill',
  'stale',
  'refreshStale',
  'startInterview',
  'startProposal',
  'startCreate',
  'startAnalyze',
  'startSuggest',
  'applyUpdate',
  'job',
  'cancelJob',
];

/**
 * One fresh mock function per client method. Tests assign resolutions with
 * `mocks.api.status.mockResolvedValue(...)`; the page always goes through the
 * contract-shaped `api` object.
 */
export function makeApiMocks(): ApiMocks {
  const out = {} as ApiMocks;
  const record = out as unknown as Record<string, unknown>;
  for (const key of KEYS) record[key] = vi.fn();
  return out;
}

export function resetApiMocks(target: ApiMocks): ApiMocks {
  const fresh = makeApiMocks();
  const record = target as unknown as Record<string, unknown>;
  const source = fresh as unknown as Record<string, unknown>;
  for (const key of KEYS) record[key as string] = source[key as string];
  return target;
}
