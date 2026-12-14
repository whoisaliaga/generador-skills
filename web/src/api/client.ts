import type {
  ApplyUpdateBody,
  ApplyUpdateResult,
  CancelResult,
  CreateBody,
  ErrorCode,
  InterviewResult,
  JobStart,
  JobState,
  LiveCheckResult,
  ProgressMessage,
  SaveSkillBody,
  SaveSkillResult,
  SecretSaveResult,
  SettingsPatch,
  SettingsSaveResult,
  SkillDetail,
  SkillSummary,
  StaleOverview,
  Status,
} from './types';

/**
 * The session token lives in this module-level variable and nowhere else.
 * It is read from the URL fragment on boot, then removed from the address bar:
 * never localStorage, never sessionStorage, never a cookie, never the URL again.
 */
let token: string | null = null;

const unauthorizedListeners = new Set<(error: ApiError) => void>();

const STATUS_CODES: Record<number, ErrorCode> = {
  400: 'bad_request',
  401: 'unauthorized',
  403: 'forbidden_origin',
  404: 'not_found',
  409: 'conflict',
  413: 'too_large',
  422: 'lint_errors',
  429: 'busy',
  500: 'internal',
  502: 'provider_error',
  503: 'not_configured',
};

export class ApiError extends Error {
  readonly code: ErrorCode;
  readonly status: number;
  readonly details: unknown;

  constructor(code: ErrorCode, message: string, status = 0, details?: unknown) {
    super(message);
    this.name = 'ApiError';
    this.code = code;
    this.status = status;
    this.details = details;
  }
}

export function setToken(value: string | null): void {
  token = value;
}

export function currentToken(): string | null {
  return token;
}

/** Subscribe to 401s so the shell can show the "open the printed link" screen. */
export function onUnauthorized(listener: (error: ApiError) => void): () => void {
  unauthorizedListeners.add(listener);
  return () => {
    unauthorizedListeners.delete(listener);
  };
}

function notifyUnauthorized(error: ApiError): void {
  for (const listener of unauthorizedListeners) listener(error);
}

/** Let a screen report a 401 it received itself (for example from a job call). */
export function reportUnauthorized(error: ApiError): void {
  notifyUnauthorized(error);
}

/**
 * Read `<hex>` from `#token=<hex>`, keep it in memory and strip it from the
 * address bar. Returns the token, or null when the fragment is a plain route.
 */
export function bootSession(win: Window = window): string | null {
  const hash = win.location.hash;
  const match = /(?:^#|&)token=([0-9A-Za-z]+)/.exec(hash);
  const found = match?.[1] ?? null;
  if (found) {
    token = found;
    win.history.replaceState(null, '', `${win.location.pathname}#/`);
  }
  return found;
}

function networkError(): ApiError {
  return new ApiError('network', 'could not reach the skillgen server', 0);
}

function invalidResponse(): ApiError {
  return new ApiError('invalid_response', 'the server returned an unexpected response', 0);
}

function buildError(status: number, body: unknown): ApiError {
  if (body && typeof body === 'object' && 'error' in body) {
    const error = (body as { error?: unknown }).error;
    if (error && typeof error === 'object') {
      const code = (error as { code?: unknown }).code;
      const message = (error as { message?: unknown }).message;
      const details = (error as { details?: unknown }).details;
      const typed = typeof code === 'string' ? (code as ErrorCode) : (STATUS_CODES[status] ?? 'internal');
      return new ApiError(
        typed,
        typeof message === 'string' && message !== '' ? message : typed,
        status,
        details,
      );
    }
  }
  const code = STATUS_CODES[status] ?? 'internal';
  return new ApiError(code, code, status);
}

/** One request against the contract: `/api` prefix, token header, envelope parsing. */
export async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers: Record<string, string> = {
    Accept: 'application/json',
  };
  for (const [key, value] of Object.entries((init.headers ?? {}) as Record<string, string>)) {
    headers[key] = value;
  }
  if (init.body !== undefined) headers['Content-Type'] = 'application/json';
  if (token !== null) headers['X-Skillgen-Token'] = token;

  let response: Response;
  try {
    response = await fetch(`/api${path}`, { ...init, headers });
  } catch {
    throw networkError();
  }

  const text = await response.text().catch(() => '');
  let body: unknown = null;
  if (text !== '') {
    try {
      body = JSON.parse(text) as unknown;
    } catch {
      body = null;
    }
  }

  if (body === null || typeof body !== 'object' || !('ok' in body)) {
    const error = text === '' ? buildError(response.status, null) : invalidResponse();
    if (error.code === 'unauthorized') notifyUnauthorized(error);
    throw error;
  }

  const envelope = body as { ok: unknown; data?: unknown; error?: unknown };
  if (envelope.ok !== true) {
    const error = buildError(response.status, body);
    if (error.code === 'unauthorized') notifyUnauthorized(error);
    throw error;
  }
  if (!('data' in envelope)) throw invalidResponse();
  return envelope.data as T;
}

function encoded(name: string): string {
  return encodeURIComponent(name);
}

function post(body?: unknown): RequestInit {
  return body === undefined
    ? { method: 'POST' }
    : { method: 'POST', body: JSON.stringify(body) };
}

function put(body: unknown): RequestInit {
  return { method: 'PUT', body: JSON.stringify(body) };
}

export const api = {
  status: () => request<Status>('/status'),

  saveSecret: (name: string, value: string) =>
    request<SecretSaveResult>(`/secrets/${encoded(name)}`, put({ value })),

  removeSecret: (name: string) =>
    request<SecretSaveResult>(`/secrets/${encoded(name)}`, { method: 'DELETE' }),

  saveSettings: (patch: SettingsPatch) =>
    request<SettingsSaveResult>('/settings', put(patch)),

  liveCheck: () => request<LiveCheckResult>('/check/live', post()),

  skills: () => request<SkillSummary[]>('/skills'),

  skill: (name: string) => request<SkillDetail>(`/skills/${encoded(name)}`),

  saveSkill: (body: SaveSkillBody) => request<SaveSkillResult>('/skills', post(body)),

  stale: () => request<StaleOverview>('/stale'),

  refreshStale: (force = false) => request<JobStart>('/stale/refresh', post({ force })),

  startInterview: (idea: string) => request<JobStart>('/guide/interview', post({ idea })),

  startProposal: (body: {
    idea: string;
    summary: string;
    questions: InterviewResult['questions'];
    answers: { id: string; text: string }[];
  }) => request<JobStart>('/guide/proposal', post(body)),

  startCreate: (body: CreateBody) => request<JobStart>('/create', post(body)),

  startAnalyze: (name: string) => request<JobStart>('/update/analyze', post({ name })),

  startSuggest: (name: string) => request<JobStart>('/suggest', post({ name })),

  applyUpdate: (body: ApplyUpdateBody) =>
    request<ApplyUpdateResult>('/update/apply', post(body)),

  job: <T = unknown>(id: string) => request<JobState<T>>(`/jobs/${encoded(id)}`),

  cancelJob: (id: string) =>
    request<CancelResult>(`/jobs/${encoded(id)}`, { method: 'DELETE' }),
};

export interface RunJobOptions {
  /** Poll interval in ms; tests pass a tiny value, the app keeps 1000. */
  intervalMs?: number;
  signal?: AbortSignal;
}

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      clearTimeout(timer);
      signal?.removeEventListener('abort', finish);
      resolve();
    };
    const timer = setTimeout(finish, ms);
    signal?.addEventListener('abort', finish, { once: true });
  });
}

/**
 * Start a job, follow its progress and resolve with its result.
 * `onProgress` receives only newly reported messages; aborting the signal
 * cancels the job on the server through `DELETE /api/jobs/{id}`.
 */
export async function runJob<T>(
  start: () => Promise<JobStart>,
  onProgress?: (messages: ProgressMessage[]) => void,
  options: RunJobOptions = {},
): Promise<T> {
  const { job_id: jobId } = await start();
  const intervalMs = options.intervalMs ?? 1000;
  const signal = options.signal;
  let reported = 0;

  const cancel = async (): Promise<void> => {
    try {
      await api.cancelJob(jobId);
    } catch {
      // Best effort: the job is gone or the server already stopped it.
    }
  };

  for (;;) {
    if (signal?.aborted === true) {
      await cancel();
      throw new ApiError('cancelled', 'the job was cancelled', 0);
    }
    const state = await api.job<T>(jobId);
    if (state.progress.length > reported) {
      onProgress?.(state.progress.slice(reported));
      reported = state.progress.length;
    }
    if (state.state === 'done') {
      if (state.result === null || state.result === undefined) throw invalidResponse();
      return state.result;
    }
    if (state.state === 'error') {
      throw new ApiError(
        state.error?.code ?? 'internal',
        state.error?.message ?? 'the job failed',
        0,
      );
    }
    await sleep(intervalMs, signal);
  }
}
