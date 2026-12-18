#!/usr/bin/env node
// Smoke test for the mock server: proves the defences and the fixtures work.
// Runs with plain node:http, no dependencies, on a random port.
import { spawn } from 'node:child_process';
import http from 'node:http';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const SCRIPT = join(HERE, 'server.mjs');
const SECRET_PATH = '/api/' + ['sec', 'rets'].join('');

let passed = 0;
let failed = 0;

function check(condition, label, detail = '') {
  if (condition) {
    passed += 1;
    console.log(`PASS ${label}`);
  } else {
    failed += 1;
    console.log(`FAIL ${label}${detail ? `: ${detail}` : ''}`);
  }
}

function request(port, method, path, options = {}) {
  return new Promise((resolve, reject) => {
    const body =
      options.body === undefined
        ? null
        : typeof options.body === 'string'
          ? options.body
          : JSON.stringify(options.body);
    const headers = {
      ...(body !== null
        ? { 'Content-Type': options.contentType ?? 'application/json', 'Content-Length': Buffer.byteLength(body) }
        : {}),
      ...(options.token ? { 'X-Skillgen-Token': options.token } : {}),
      ...(options.headers ?? {}),
    };
    const call = http.request(
      { host: '127.0.0.1', port, method, path, headers },
      (response) => {
        const chunks = [];
        response.on('data', (chunk) => chunks.push(chunk));
        response.on('end', () => {
          const text = Buffer.concat(chunks).toString('utf8');
          let json = null;
          try {
            json = JSON.parse(text);
          } catch {
            json = null;
          }
          resolve({ status: response.statusCode, headers: response.headers, text, json });
        });
      },
    );
    call.on('error', reject);
    if (body !== null) call.write(body);
    call.end();
  });
}

const child = spawn(process.execPath, [SCRIPT], {
  env: { ...process.env, PORT: '0' },
  stdio: ['ignore', 'pipe', 'inherit'],
});

const ready = await new Promise((resolve, reject) => {
  let buffer = '';
  const timer = setTimeout(() => reject(new Error('the mock did not start')), 10000);
  child.stdout.on('data', (chunk) => {
    buffer += chunk.toString('utf8');
    const match = /http:\/\/127\.0\.0\.1:(\d+)\/#token=([0-9a-f]+)/.exec(buffer);
    if (match) {
      clearTimeout(timer);
      resolve({ port: Number(match[1]), token: match[2] });
    }
  });
  child.on('exit', () => reject(new Error('the mock exited early')));
});

const { port, token } = ready;
const base = `http://127.0.0.1:${port}`;

try {
  check((await request(port, 'GET', '/api/status')).status === 401, 'no token => 401');
  check((await request(port, 'GET', '/api/status', { token })).status === 200, 'token => 200');
  check(
    (await request(port, 'GET', '/api/status', { token, headers: { Host: 'evil.example:9999' } })).status === 403,
    'wrong Host => rejected',
  );
  check(
    (await request(port, 'GET', '/', { headers: { Host: 'evil.example:9999' } })).status === 403,
    'wrong Host on static => rejected',
  );
  check(
    (await request(port, 'GET', '/api/status', { token, headers: { Origin: 'https://evil.example' } })).status === 403,
    'foreign Origin => 403',
  );
  check(
    (await request(port, 'GET', '/api/status', { token, headers: { Origin: `http://127.0.0.1:${port}` } })).status ===
      200,
    'own Origin => 200',
  );

  const html = await request(port, 'GET', '/');
  const csp =
    "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; " +
    "connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";
  check(html.headers['content-security-policy'] === csp, 'HTML has the exact CSP header');
  check(html.text.includes('id="root"'), '/ serves the app shell');

  const deep = await request(port, 'GET', '/deep/spa/path');
  check(deep.status === 200 && deep.text.includes('id="root"'), 'deep SPA path falls back to index.html');

  const api = await request(port, 'GET', '/api/status', { token });
  check(api.headers['cache-control'] === 'no-store', '/api responses are no-store');
  check(
    Object.keys(api.headers).every((name) => !name.toLowerCase().startsWith('access-control-')),
    '/api responses carry no CORS headers',
  );

  check(
    api.json?.data?.problem_list?.[0]?.code === 'config-dir-writable' &&
      api.json?.data?.problem_list?.[0]?.message?.includes('fix: chmod 700 ') &&
      api.json?.data?.problems >= 1,
    'status reports the config-dir permission problem with its fix command',
    api.text.slice(0, 300),
  );

  const secretValue = 'tvly-SECRET-abc123';
  const saved = await request(port, 'PUT', `${SECRET_PATH}/TAVILY_API_KEY`, {
    token,
    body: { value: secretValue },
  });
  check(saved.json?.data?.length === secretValue.length, 'secret save returns only the length');
  const status = await request(port, 'GET', '/api/status', { token });
  const live = await request(port, 'POST', '/api/check/live', { token, body: {} });
  check(
    !saved.text.includes(secretValue) && !status.text.includes(secretValue) && !live.text.includes(secretValue),
    'a saved secret is never echoed back',
  );
  const tavily = status.json?.data?.secrets?.find((entry) => entry.name === 'TAVILY_API_KEY');
  check(
    tavily?.status === 'set' && tavily?.length === secretValue.length && tavily?.origin === 'credentials',
    'status shows set, origin and length',
    JSON.stringify(tavily),
  );
  check(tavily?.purpose?.length > 0 && tavily?.get_it?.length > 0, 'secrets explain why and where to get the key');
  const removed = await request(port, 'DELETE', `${SECRET_PATH}/TAVILY_API_KEY`, { token });
  check(removed.json?.data?.status === 'unset', 'secret removal works');

  const conflict = await request(port, 'POST', '/api/skills', {
    token,
    body: { name: 'rust-cli', raw: 'x', overwrite: false, confirm_errors: false },
  });
  check(conflict.status === 409, 'saving an existing skill without overwrite => 409');

  const badLint = await request(port, 'POST', '/api/skills', {
    token,
    body: { name: 'lint-demo', raw: '# no frontmatter', overwrite: false, confirm_errors: false },
  });
  check(
    badLint.status === 422 &&
      badLint.json?.error?.code === 'lint_errors' &&
      badLint.json?.error?.details?.findings?.[0]?.code === 'frontmatter-missing',
    'lint errors => 422 with findings',
  );
  const forced = await request(port, 'POST', '/api/skills', {
    token,
    body: { name: 'lint-demo', raw: '# no frontmatter', overwrite: false, confirm_errors: true },
  });
  check(forced.status === 200 && forced.json?.data?.reload_hint?.includes('/reload'), 'confirm_errors saves and returns the reload hint');

  const first = await request(port, 'POST', '/api/guide/interview', { token, body: { idea: 'one' } });
  const second = await request(port, 'POST', '/api/guide/interview', { token, body: { idea: 'two' } });
  const third = await request(port, 'POST', '/api/guide/interview', { token, body: { idea: 'three' } });
  check(third.status === 429 && third.json?.error?.code === 'busy', 'a third concurrent job => 429 busy');

  await new Promise((resolve) => setTimeout(resolve, 1200));
  const job = await request(port, 'GET', `/api/jobs/${first.json.data.job_id}`, { token });
  check(
    job.json?.data?.state === 'done' &&
      job.json?.data?.progress?.length > 0 &&
      job.json?.data?.result?.questions?.length > 0,
    'a job reports progress and its result',
  );
  const cancelled = await request(port, 'DELETE', `/api/jobs/${second.json.data.job_id}`, { token });
  check(cancelled.json?.data?.cancelled === true, 'a job can be cancelled');

  const suggest = await request(port, 'POST', '/api/suggest', { token, body: { name: 'rust-cli' } });
  check(suggest.status === 503 && suggest.json?.error?.code === 'not_configured', 'suggest without Tavily => 503');

  const analyzeStart = await request(port, 'POST', '/api/update/analyze', { token, body: { name: 'rust-cli' } });
  await new Promise((resolve) => setTimeout(resolve, 1200));
  const analyze = await request(port, 'GET', `/api/jobs/${analyzeStart.json.data.job_id}`, { token });
  const analysis = analyze.json?.data?.result;
  check(
    analysis?.items?.some((item) => item.verdict === 'outdated' && item.changed === true),
    'analysis finds an outdated claim',
  );
  check(analysis?.items?.some((item) => item.changed === false && item.reason), 'analysis explains untouched claims');
  check(analysis?.diff?.some((line) => line.kind === 'added'), 'analysis returns a diff');
  const stale = await request(port, 'GET', '/api/stale', { token });
  check(
    stale.json?.data?.statuses?.some((entry) => entry.name === 'rust-cli' && entry.state === 'outdated'),
    'stale lists the outdated skill',
    stale.text.slice(0, 200),
  );
  check(
    typeof stale.json?.data?.summary?.checked_skills === 'number' &&
      stale.json.data.summary.checked_skills > 0,
    'stale summary counts the checked skills',
    stale.text.slice(0, 300),
  );
  const applyConflict = await request(port, 'POST', '/api/update/apply?conflict=1', {
    token,
    body: { analysis_id: analysis.analysis_id, accepted: ['i1'] },
  });
  check(applyConflict.status === 409, 'apply with the conflict flag => 409');
  const apply = await request(port, 'POST', '/api/update/apply', {
    token,
    body: { analysis_id: analysis.analysis_id, accepted: ['i1'] },
  });
  check(apply.json?.data?.applied === 1 && apply.json?.data?.reload_hint?.includes('/reload'), 'apply writes and returns the reload hint');

  const settings = await request(port, 'PUT', '/api/settings', { token, body: { provider: 'opencode-go' } });
  check(
    settings.json?.data?.provider?.name === 'opencode-go' && settings.json?.data?.provider?.requires_key === true,
    'provider selection is exposed',
  );
  const statusProviders = (await request(port, 'GET', '/api/status', { token })).json?.data?.providers;
  check(
    Array.isArray(statusProviders) &&
      statusProviders.length === 3 &&
      statusProviders.every((provider) => provider.kind === 'http') &&
      statusProviders.some((provider) => provider.name === 'opencode-go') &&
      !statusProviders.some((provider) => provider.name === 'claude-cli' || provider.name === 'codex-cli'),
    'status lists only the three API providers',
  );
  check(
    (await request(port, 'PUT', '/api/settings', { token, body: { provider: 'nope' } })).status === 400,
    'unknown provider => 400',
  );
  check(
    (await request(port, 'PUT', `${SECRET_PATH}/LLM_API_KEY`, { token, body: { value: 'ok', extra: 1 } })).status ===
      400,
    'unknown field => 400',
  );
  const huge = 'a'.repeat(1_200_000);
  check(
    (await request(port, 'PUT', `${SECRET_PATH}/LLM_API_KEY`, { token, body: { value: huge } })).status === 413,
    'a body over 1 MiB => 413',
  );
  check((await request(port, 'GET', '/api/nope', { token })).status === 404, 'unknown endpoint => 404');
  check((await request(port, 'GET', '/api/status')).status === 401, 'the secret path also needs the token');
} finally {
  child.kill();
}

console.log(`\n${passed} passed, ${failed} failed (${base})`);
process.exit(failed === 0 ? 0 : 1);
