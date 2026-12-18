import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError, api, bootSession, onUnauthorized, request, setToken } from './client';

function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

function lastCall(): [string, RequestInit] {
  const calls = vi.mocked(fetch).mock.calls;
  const call = calls[calls.length - 1];
  if (!call) throw new Error('fetch was not called');
  return [String(call[0]), (call[1] ?? {}) as RequestInit];
}

function headersOf(init: RequestInit): Record<string, string> {
  return (init.headers ?? {}) as Record<string, string>;
}

beforeEach(() => {
  setToken(null);
  vi.stubGlobal('fetch', vi.fn());
});

afterEach(() => {
  setToken(null);
  vi.unstubAllGlobals();
});

describe('bootSession', () => {
  it('reads the token from the fragment and keeps it in memory only', () => {
    const replace = vi.fn();
    const win = {
      location: { hash: '#token=deadbeef01', pathname: '/' },
      history: { replaceState: replace },
    };
    const token = bootSession(win as unknown as Window);
    expect(token).toBe('deadbeef01');
    expect(replace).toHaveBeenCalledTimes(1);
    expect(replace.mock.calls[0]?.[2]).toBe('/#/');
  });

  it('leaves a plain route fragment alone apart from normalising it', () => {
    const replace = vi.fn();
    const win = {
      location: { hash: '#/setup', pathname: '/' },
      history: { replaceState: replace },
    };
    expect(bootSession(win as unknown as Window)).toBeNull();
    expect(replace).not.toHaveBeenCalled();
  });
});

describe('request', () => {
  it('sends the session token on every /api request', async () => {
    setToken('abc123');
    vi.mocked(fetch).mockResolvedValue(json({ ok: true, data: { version: '0.2.0' } }));
    await request('/status');
    const [url, init] = lastCall();
    expect(url).toBe('/api/status');
    expect(headersOf(init)['X-Skillgen-Token']).toBe('abc123');
    expect(headersOf(init)['Accept']).toBe('application/json');
  });

  it('parses the success envelope and returns only the data', async () => {
    vi.mocked(fetch).mockResolvedValue(json({ ok: true, data: { version: '9.9.9' } }));
    await expect(api.status()).resolves.toEqual({ version: '9.9.9' });
  });

  it('maps a failure envelope to a typed ApiError with status and details', async () => {
    vi.mocked(fetch).mockResolvedValue(
      json(
        {
          ok: false,
          error: {
            code: 'lint_errors',
            message: 'the skill has lint errors',
            details: { errors: 2 },
          },
        },
        422,
      ),
    );
    const err = await api.saveSkill({ name: 'x', raw: 'y', overwrite: false, confirm_errors: false }).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(err).toMatchObject({ code: 'lint_errors', status: 422, message: 'the skill has lint errors' });
    expect((err as ApiError).details).toEqual({ errors: 2 });
  });

  it('turns a bare 401 into unauthorized and notifies the app once', async () => {
    vi.mocked(fetch).mockResolvedValue(new Response('', { status: 401 }));
    const seen: ApiError[] = [];
    const off = onUnauthorized((e) => seen.push(e));
    const err = (await api.status().catch((e: unknown) => e)) as ApiError;
    off();
    expect(err).toBeInstanceOf(ApiError);
    expect(err).toMatchObject({ code: 'unauthorized', status: 401 });
    expect(seen).toHaveLength(1);
    expect(seen[0]?.code).toBe('unauthorized');
  });

  it('maps 429 to the busy code with the server message', async () => {
    vi.mocked(fetch).mockResolvedValue(
      json({ ok: false, error: { code: 'busy', message: 'two jobs are already running' } }, 429),
    );
    const err = (await api.status().catch((e: unknown) => e)) as ApiError;
    expect(err.code).toBe('busy');
    expect(err.status).toBe(429);
    expect(err.message).toContain('two jobs');
  });

  it('maps a network failure to a network ApiError', async () => {
    vi.mocked(fetch).mockRejectedValue(new TypeError('Failed to fetch'));
    const err = (await api.status().catch((e: unknown) => e)) as ApiError;
    expect(err).toBeInstanceOf(ApiError);
    expect(err.code).toBe('network');
    expect(err.status).toBe(0);
  });

  it('rejects a non-JSON answer with invalid_response', async () => {
    vi.mocked(fetch).mockResolvedValue(new Response('<html>nope</html>', { status: 200 }));
    const err = (await api.status().catch((e: unknown) => e)) as ApiError;
    expect(err.code).toBe('invalid_response');
  });

  it('rejects an envelope without data or error', async () => {
    vi.mocked(fetch).mockResolvedValue(json({ ok: true }));
    const err = (await api.status().catch((e: unknown) => e)) as ApiError;
    expect(err.code).toBe('invalid_response');
  });
});

describe('endpoints speak the contract', () => {
  it('PUTs a secret and never reads a value back', async () => {
    vi.mocked(fetch).mockResolvedValue(json({ ok: true, data: { name: 'TAVILY_API_KEY', status: 'set', length: 7 } }));
    await expect(api.saveSecret('TAVILY_API_KEY', 'tvly-xy')).resolves.toEqual({
      name: 'TAVILY_API_KEY',
      status: 'set',
      length: 7,
    });
    const [url, init] = lastCall();
    expect(url).toBe('/api/secrets/TAVILY_API_KEY');
    expect(init.method).toBe('PUT');
    expect(JSON.parse(String(init.body))).toEqual({ value: 'tvly-xy' });
  });

  it('DELETEs a secret', async () => {
    vi.mocked(fetch).mockResolvedValue(json({ ok: true, data: { name: 'GITHUB_TOKEN', status: 'unset' } }));
    await api.removeSecret('GITHUB_TOKEN');
    const [url, init] = lastCall();
    expect(url).toBe('/api/secrets/GITHUB_TOKEN');
    expect(init.method).toBe('DELETE');
  });

  it('saves settings, skills and update applications with the documented bodies', async () => {
    vi.mocked(fetch).mockImplementation(() => Promise.resolve(json({ ok: true, data: {} })));
    await api.saveSettings({ provider: 'opencode-go', model: 'x' });
    let [url, init] = lastCall();
    expect(url).toBe('/api/settings');
    expect(init.method).toBe('PUT');
    expect(JSON.parse(String(init.body))).toEqual({ provider: 'opencode-go', model: 'x' });

    await api.saveSkill({ name: 'rust-cli', raw: '# x', overwrite: true, confirm_errors: true });
    [url, init] = lastCall();
    expect(url).toBe('/api/skills');
    expect(init.method).toBe('POST');
    expect(JSON.parse(String(init.body))).toEqual({
      name: 'rust-cli',
      raw: '# x',
      overwrite: true,
      confirm_errors: true,
    });

    await api.applyUpdate({ analysis_id: 'a1', accepted: ['i1', 'i2'] });
    [url, init] = lastCall();
    expect(url).toBe('/api/update/apply');
    expect(init.method).toBe('POST');
    expect(JSON.parse(String(init.body))).toEqual({ analysis_id: 'a1', accepted: ['i1', 'i2'] });
  });

  it('URL-encodes skill names in paths', async () => {
    vi.mocked(fetch).mockResolvedValue(json({ ok: true, data: {} }));
    await api.skill('weird name');
    expect(lastCall()[0]).toBe('/api/skills/weird%20name');
  });

  it('starts jobs with the documented bodies and reads them back', async () => {
    vi.mocked(fetch).mockResolvedValue(json({ ok: true, data: { job_id: 'j1' } }));
    await expect(api.startInterview('a rough idea')).resolves.toEqual({ job_id: 'j1' });
    let [url, init] = lastCall();
    expect(url).toBe('/api/guide/interview');
    expect(JSON.parse(String(init.body))).toEqual({ idea: 'a rough idea' });

    vi.mocked(fetch).mockResolvedValue(json({ ok: true, data: { job_id: 'j2' } }));
    await api.startAnalyze('rust-cli');
    [url, init] = lastCall();
    expect(url).toBe('/api/update/analyze');
    expect(JSON.parse(String(init.body))).toEqual({ name: 'rust-cli' });
  });
});
