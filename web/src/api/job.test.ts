import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError, api, runJob, setToken } from './client';
import type { JobState, ProgressMessage } from './types';

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

function job(state: JobState['state'], extra: Partial<JobState> = {}): Response {
  return json({
    ok: true,
    data: { id: 'j1', kind: 'create', state, progress: [], result: null, error: null, ...extra },
  });
}

const start = () => api.startInterview('idea');

beforeEach(() => {
  setToken('tok');
  vi.stubGlobal('fetch', vi.fn());
});

afterEach(() => {
  setToken(null);
  vi.unstubAllGlobals();
});

describe('runJob', () => {
  it('polls until done, reports new progress messages and resolves the result', async () => {
    const progress: ProgressMessage[] = [
      { at: 1, message: 'Asking the AI' },
      { at: 2, message: 'Checking the answer' },
    ];
    vi.mocked(fetch)
      .mockResolvedValueOnce(json({ ok: true, data: { job_id: 'j1' } }))
      .mockResolvedValueOnce(job('running', { progress: [progress[0]!] }))
      .mockResolvedValueOnce(job('running', { progress }))
      .mockResolvedValueOnce(
        job('done', { progress, result: { summary: 'ok', questions: [] } }),
      );

    const seen: string[] = [];
    const result = await runJob<{ summary: string }>(start, (messages) => {
      seen.push(...messages.map((m) => m.message));
    }, { intervalMs: 1 });

    expect(result).toEqual({ summary: 'ok', questions: [] });
    expect(seen).toEqual(['Asking the AI', 'Checking the answer']);
    const polls = vi.mocked(fetch).mock.calls.map((c) => String(c[0]));
    expect(polls).toEqual(['/api/guide/interview', '/api/jobs/j1', '/api/jobs/j1', '/api/jobs/j1']);
  });

  it('rejects with the job error code when the job fails', async () => {
    vi.mocked(fetch)
      .mockResolvedValueOnce(json({ ok: true, data: { job_id: 'j1' } }))
      .mockResolvedValueOnce(
        job('error', { error: { code: 'provider_error', message: 'the AI refused' } }),
      );
    const err = (await runJob(start, undefined, { intervalMs: 1 }).catch((e: unknown) => e)) as ApiError;
    expect(err).toBeInstanceOf(ApiError);
    expect(err).toMatchObject({ code: 'provider_error', message: 'the AI refused' });
  });

  it('cancels the job on the server when the signal aborts', async () => {
    const controller = new AbortController();
    vi.mocked(fetch)
      .mockResolvedValueOnce(json({ ok: true, data: { job_id: 'j1' } }))
      .mockImplementationOnce(() => {
        controller.abort();
        return Promise.resolve(job('running'));
      })
      .mockResolvedValueOnce(json({ ok: true, data: { cancelled: true } }));

    const err = (await runJob(start, undefined, { intervalMs: 1, signal: controller.signal }).catch(
      (e: unknown) => e,
    )) as ApiError;
    expect(err.code).toBe('cancelled');
    const [url, init] = vi.mocked(fetch).mock.calls.at(-1) ?? [];
    expect(String(url)).toBe('/api/jobs/j1');
    expect((init as RequestInit).method).toBe('DELETE');
  });

  it('surfaces a busy start without polling', async () => {
    vi.mocked(fetch).mockResolvedValue(
      json({ ok: false, error: { code: 'busy', message: 'two jobs are already running' } }, 429),
    );
    const err = (await runJob(start, undefined, { intervalMs: 1 }).catch((e: unknown) => e)) as ApiError;
    expect(err.code).toBe('busy');
    expect(vi.mocked(fetch)).toHaveBeenCalledTimes(1);
  });
});
