#!/usr/bin/env node
// Mock implementation of docs/web-api.md for the web frontend.
// Node 20+, no dependencies. In-memory state, canned but realistic data.
// It enforces the same defences the Rust server will: Host allow-list, Origin
// check, X-Skillgen-Token on /api, no CORS headers, no-store on /api, the page
// CSP, a 1 MiB body limit and only same-origin static assets.
import http from 'node:http';
import { randomBytes, timingSafeEqual } from 'node:crypto';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { dirname, extname, join, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const DIST = resolve(HERE, '..', 'dist');
const HOST = '127.0.0.1';
const PORT = Number.parseInt(process.env.PORT ?? '', 10) || 0;
const BODY_LIMIT = 1024 * 1024;
const TOKEN = randomBytes(16).toString('hex');
const RELOAD_HINT =
  'Run /reload in your Pi session to pick it up (the skill registry refreshes on its own).';

const CSP =
  "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; " +
  "connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

// The Vite dev server is the only extra origin the mock accepts; the real
// server only answers its own 127.0.0.1:<port> origin.
const DEV_ORIGINS = ['http://localhost:5173', 'http://127.0.0.1:5173'];

const SECRETS = {
  LLM_API_KEY: {
    label: 'AI key',
    purpose: 'Lets skillgen ask an AI to write and revise skills.',
    get_it: 'From your AI gateway dashboard (for example https://api.llmapi.ai).',
    required: true,
  },
  OPENCODE_API_KEY: {
    label: 'OpenCode key',
    purpose: 'Lets the opencode-go provider answer with your own OpenCode Go subscription.',
    get_it: 'From your OpenCode Go account page.',
    required: false,
  },
  TAVILY_API_KEY: {
    label: 'Tavily key',
    purpose: 'Lets skillgen search the web for market topics and to cite sources.',
    get_it: 'From your Tavily dashboard after signing up (the free plan includes credits).',
    required: false,
  },
  GITHUB_TOKEN: {
    label: 'GitHub token',
    purpose: 'Raises the GitHub API limit when checking release versions.',
    get_it: 'From GitHub: Settings, Developer settings, Personal access tokens.',
    required: false,
  },
};

const PROVIDERS = [
  {
    name: 'llmapi',
    label: 'LLM API gateway',
    kind: 'http',
    needs_key: 'LLM_API_KEY',
    explain: 'An OpenAI-compatible gateway; you pay per use with an API key.',
    notice: null,
  },
  {
    name: 'opencode-go',
    label: 'OpenCode Go (OpenAI-compatible)',
    kind: 'http',
    needs_key: 'OPENCODE_API_KEY',
    explain: 'Your OpenCode Go subscription over its OpenAI-compatible endpoint.',
    notice: null,
  },
  {
    name: 'claude-cli',
    label: 'Claude subscription (Claude Code)',
    kind: 'cli',
    needs_key: null,
    explain:
      'Runs your own installed Claude Code with your own login. skillgen never reads or stores your credentials.',
    notice:
      'claude-cli runs your own installed Claude Code with your own login; skillgen never reads or stores your credentials.',
  },
  {
    name: 'codex-cli',
    label: 'ChatGPT subscription (Codex CLI)',
    kind: 'cli',
    needs_key: null,
    explain: 'Runs your own installed codex CLI with your own ChatGPT login.',
    notice:
      "codex-cli uses your own ChatGPT login through the codex CLI. OpenAI's terms restrict how ChatGPT plans may be used by third-party tools; you are responsible for using it within them.",
  },
];

const USER = process.env.USER ?? 'u';
const state = {
  provider: { name: 'llmapi', source: 'default' },
  secrets: Object.fromEntries(
    Object.keys(SECRETS).map((name) => [name, { status: 'unset', origin: 'none', length: null }]),
  ),
  settings: {
    config_dir: `/home/${USER}/.config/skillgen`,
    out_dir: { value: `/home/${USER}/.agents/skills`, source: 'default' },
    model: { value: 'gpt-4o', source: 'default' },
    base_url: { value: 'https://api.llmapi.ai', source: 'default' },
  },
  skills: [
    {
      name: 'rust-cli',
      description: 'Trigger: create a rust cli. Builds Rust command line tools with clap.',
      raw: [
        '---',
        'name: rust-cli',
        'description: "Trigger: create a rust cli. Builds Rust command line tools with clap."',
        'license: MIT',
        'metadata:',
        '  author: skillgen',
        '  version: 1.0.0',
        '---',
        '# Rust CLI',
        '',
        '## Activation Contract',
        '',
        'Use when the user asks for a Rust command line tool.',
        '',
        '## Hard Rules',
        '',
        '- Use clap 3.',
        '- Keep argument parsing in one place.',
        '',
        '## Execution Steps',
        '',
        '1. Create the Cargo project.',
        '2. Add clap 3.',
        '3. Write the parser.',
        '',
      ].join('\n'),
      lint: { errors: 0, warnings: 1, tokens: 640 },
      stale: {
        name: 'rust-cli',
        state: 'outdated',
        checked_at: Math.floor(Date.now() / 1000) - 3600,
        outdated: [
          {
            subject: 'clap',
            registry: 'crates.io',
            stated: '3',
            latest: '4',
            source_url: 'https://crates.io/crates/clap',
          },
        ],
      },
    },
    {
      name: 'pi-skill-authoring',
      description: 'Trigger: write a pi skill. Authors Pi skills in the Gentle style.',
      raw: '---\nname: pi-skill-authoring\ndescription: "Trigger: write a pi skill. Authors Pi skills in the Gentle style."\n---\n# Pi skill authoring\n\n## Activation Contract\n\nUse when writing a SKILL.md.\n',
      lint: { errors: 0, warnings: 0, tokens: 410 },
      stale: { name: 'pi-skill-authoring', state: 'current', checked_at: Math.floor(Date.now() / 1000) - 7200, outdated: [] },
    },
    {
      name: 'frontend-notes',
      description: 'Trigger: react notes. Loose notes about React components.',
      raw: '---\nname: frontend-notes\ndescription: "Trigger: react notes. Loose notes about React components."\n---\n# Frontend notes\n\nAd hoc notes without the required sections.\n',
      lint: { errors: 2, warnings: 3, tokens: 1200 },
      stale: { name: 'frontend-notes', state: 'unknown', checked_at: null, outdated: [] },
    },
    {
      name: 'broken-check',
      description: 'Trigger: broken. A skill whose staleness check failed.',
      raw: '---\nname: broken-check\ndescription: "Trigger: broken. A skill whose staleness check failed."\n---\n# Broken check\n',
      lint: { errors: 0, warnings: 0, tokens: 200 },
      stale: { name: 'broken-check', state: 'error', checked_at: Math.floor(Date.now() / 1000) - 600, outdated: [] },
    },
  ],
  jobs: new Map(),
  analyses: new Map(),
  jobSeq: 0,
  analysisSeq: 0,
};

let port = PORT;

/* ------------------------------------------------------------------ */
/* Contract helpers                                                    */
/* ------------------------------------------------------------------ */

function send(res, status, body, headers = {}) {
  const text = typeof body === 'string' ? body : JSON.stringify(body);
  res.writeHead(status, {
    'Content-Type': typeof body === 'string' ? 'text/html; charset=utf-8' : 'application/json; charset=utf-8',
    'Cache-Control': 'no-store',
    ...headers,
  });
  res.end(text);
}

function ok(res, data) {
  send(res, 200, { ok: true, data });
}

function fail(res, status, code, message, details) {
  const error = { code, message };
  if (details !== undefined) error.details = details;
  send(res, status, { ok: false, error });
}

function readBody(req) {
  return new Promise((resolvePromise, rejectPromise) => {
    const chunks = [];
    let size = 0;
    let tooLarge = false;
    req.on('data', (chunk) => {
      size += chunk.length;
      if (size > BODY_LIMIT) {
        tooLarge = true;
        return;
      }
      chunks.push(chunk);
    });
    req.on('end', () => {
      if (tooLarge) {
        rejectPromise(Object.assign(new Error('the body is over 1 MiB'), { status: 413, code: 'too_large' }));
        return;
      }
      resolvePromise(Buffer.concat(chunks).toString('utf8'));
    });
    req.on('error', rejectPromise);
  });
}

async function jsonBody(req) {
  const contentType = String(req.headers['content-type'] ?? '');
  if (!contentType.toLowerCase().startsWith('application/json')) {
    throw Object.assign(new Error('the body must be JSON'), { status: 400, code: 'bad_request' });
  }
  const text = await readBody(req);
  if (text.trim() === '') return {};
  try {
    const parsed = JSON.parse(text);
    if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
      throw new Error('not an object');
    }
    return parsed;
  } catch {
    throw Object.assign(new Error('the body must be valid JSON'), { status: 400, code: 'bad_request' });
  }
}

function checkFields(body, allowed) {
  for (const key of Object.keys(body)) {
    if (!allowed.includes(key)) {
      throw Object.assign(new Error(`unknown field: ${key}`), { status: 400, code: 'bad_request' });
    }
  }
}

function validSkillName(name) {
  return (
    typeof name === 'string' &&
    name !== '' &&
    !name.includes('/') &&
    !name.includes('..') &&
    !name.startsWith('.') &&
    name.length <= 64
  );
}

/* ------------------------------------------------------------------ */
/* Status, secrets, settings                                           */
/* ------------------------------------------------------------------ */

function secretList() {
  return Object.entries(SECRETS).map(([name, meta]) => {
    const current = state.secrets[name];
    return {
      name,
      label: meta.label,
      required: meta.required,
      status: current.status,
      origin: current.origin,
      length: current.length,
      problems: [],
      purpose: meta.purpose,
      get_it: meta.get_it,
    };
  });
}

function activeProvider() {
  const meta = PROVIDERS.find((provider) => provider.name === state.provider.name) ?? PROVIDERS[0];
  return {
    name: meta.name,
    source: state.provider.source,
    requires_key: meta.kind === 'http',
    binary_found: meta.kind === 'cli' ? true : null,
    logged_in: meta.kind === 'cli' ? true : null,
    notice: meta.notice,
  };
}

function statusPayload() {
  const active = activeProvider();
  const missing = Object.keys(SECRETS).filter(
    (name) => SECRETS[name].required && state.secrets[name].status === 'unset',
  ).length;
  // The fixture keeps one permission problem so the app and the smoke test always exercise the
  // warning block: the same sentence `skillgen check` prints for a group-writable config dir.
  const problemList = [
    {
      code: 'config-dir-writable',
      message: `writable by group or others, so another local user could replace your credentials or config.toml; fix: chmod 700 ${state.settings.config_dir}`,
    },
  ];
  return {
    version: '0.2.0',
    provider: active,
    providers: providersPayload(),
    secrets: secretList(),
    settings: state.settings,
    problem_list: problemList,
    problems: missing + problemList.length,
  };
}

// `providers[]` has no `notice` field in the contract; the notice hangs off the
// active provider instead. Keep the payload exact.
function providersPayload() {
  return PROVIDERS.map((provider) => ({
    name: provider.name,
    label: provider.label,
    kind: provider.kind,
    needs_key: provider.needs_key,
    explain: provider.explain,
  }));
}

function validateSecretValue(value) {
  if (typeof value !== 'string') return 'the value must be a string';
  const trimmed = value.trim();
  if (trimmed === '') return 'the value must not be empty';
  if (trimmed.length > 512) return 'the value must be at most 512 characters';
  if (/\s/.test(trimmed)) return 'the value must not contain whitespace';
  if (/["'`\n\r]/.test(trimmed)) return 'the value must not contain quotes or newlines';
  return null;
}

/* ------------------------------------------------------------------ */
/* Jobs                                                                */
/* ------------------------------------------------------------------ */

function runningJobs() {
  let count = 0;
  for (const job of state.jobs.values()) if (job.state === 'running') count += 1;
  return count;
}

function pruneJobs() {
  const cutoff = Date.now() - 10 * 60 * 1000;
  for (const [id, job] of state.jobs) {
    if (job.state !== 'running' && job.finishedAt !== undefined && job.finishedAt < cutoff) {
      state.jobs.delete(id);
    }
  }
}

function startJob(kind, messages, buildResult) {
  pruneJobs();
  if (runningJobs() >= 2) return null;
  const id = `j${++state.jobSeq}`;
  const job = {
    id,
    kind,
    state: 'running',
    progress: [],
    result: null,
    error: null,
    timers: [],
  };
  state.jobs.set(id, job);
  const step = 140;
  messages.forEach((message, index) => {
    job.timers.push(
      setTimeout(() => {
        if (job.state === 'running') job.progress.push({ at: nowSeconds(), message });
      }, step * (index + 1)),
    );
  });
  const total = 300 + Math.floor(Math.random() * 500);
  job.timers.push(
    setTimeout(() => {
      if (job.state !== 'running') return;
      try {
        job.result = buildResult();
        job.state = 'done';
      } catch (failure) {
        job.state = 'error';
        job.error = failure.jobError ?? { code: 'provider_error', message: String(failure.message) };
      }
      job.finishedAt = Date.now();
    }, total),
  );
  return id;
}

function jobPayload(job) {
  return {
    id: job.id,
    kind: job.kind,
    state: job.state,
    progress: job.progress,
    result: job.result,
    error: job.error,
  };
}

function cancelJob(job) {
  for (const timer of job.timers) clearTimeout(timer);
  job.timers = [];
  if (job.state === 'running') {
    job.state = 'error';
    job.error = { code: 'cancelled', message: 'the job was cancelled' };
    job.finishedAt = Date.now();
  }
}

function nowSeconds() {
  return Math.floor(Date.now() / 1000);
}

/* ------------------------------------------------------------------ */
/* Guided creation and lint                                            */
/* ------------------------------------------------------------------ */

function lintSkill(name, raw) {
  const findings = [];
  let errors = 0;
  let warnings = 0;
  const error = (code, message) => {
    errors += 1;
    findings.push({ severity: 'error', code, message });
  };
  const warn = (code, message) => {
    warnings += 1;
    findings.push({ severity: 'warning', code, message });
  };

  const frontmatter = /^---\n([\s\S]*?)\n---\n/.exec(raw);
  if (!frontmatter) {
    error('frontmatter-missing', 'the file must start with YAML frontmatter');
  } else {
    const nameMatch = /^name:\s*(.+)$/m.exec(frontmatter[1]);
    if (!nameMatch || nameMatch[1].trim() !== name) {
      error('name-mismatch', 'the frontmatter name must equal the folder name');
    }
    const description = /^description:\s*(.+)$/m.exec(frontmatter[1]);
    if (!description) {
      error('description-missing', 'the frontmatter needs a description');
    } else if (!description[1].includes('Trigger:')) {
      error('description-trigger', 'the description must start with "Trigger: "');
    }
  }

  for (const section of ['Activation Contract', 'Hard Rules', 'Execution Steps']) {
    if (!raw.includes(`## ${section}`)) warn('section-missing', `the body has no "${section}" section`);
  }

  return { errors, warnings, tokens: Math.ceil(raw.length / 4), findings };
}

function renderSkill(body) {
  const triggers = (body.triggers ?? []).join(', ') || body.purpose;
  return [
    '---',
    `name: ${body.name}`,
    `description: "Trigger: ${triggers}. ${body.purpose}."`,
    'license: MIT',
    'metadata:',
    '  author: skillgen',
    '  version: 1.0.0',
    '---',
    `# ${body.name}`,
    '',
    '## Activation Contract',
    '',
    `Use when the user asks to ${body.purpose.toLowerCase()}.`,
    '',
    '## Hard Rules',
    '',
    `- Target the stack: ${body.stack || 'not specified'}.`,
    `- Assume this level: ${body.level || 'intermediate'}.`,
    `- Reply in this language: ${body.language || 'English'}.`,
    '',
    '## Decision Gates',
    '',
    '- If the request is unrelated, say so and stop.',
    '',
    '## Execution Steps',
    '',
    '1. Read the request and confirm the stack.',
    '2. Apply the rules above in order.',
    '3. Report what changed.',
    '',
    '## Output Contract',
    '',
    'Return a short summary and the files you touched.',
    '',
    '## References',
    '',
    '- Project documentation.',
    '',
  ].join('\n');
}

function interviewResult() {
  return {
    summary: 'A skill that helps write Rust command line tools with clap.',
    questions: [
      {
        id: 'q1',
        question: 'Which stack versions should the skill target?',
        why: 'Versions end up in the Hard Rules, and stale versions are what update mode fixes.',
        suggestions: ['Rust 1.82 and clap 4', 'Rust 1.82 and clap 3', 'Latest stable Rust'],
      },
      {
        id: 'q2',
        question: 'Who is the audience?',
        why: 'The level decides how much explanation the skill gives.',
        suggestions: ['Beginners', 'Intermediate developers', 'Experts'],
      },
    ],
  };
}

/* ------------------------------------------------------------------ */
/* Update                                                              */
/* ------------------------------------------------------------------ */

function findSkill(name) {
  return state.skills.find((skill) => skill.name === name);
}

function buildAnalysis(skill) {
  const analysisId = `a${++state.analysisSeq}`;
  const hasClap3 = skill.raw.includes('clap 3');
  const items = [
    {
      id: 'i1',
      subject: 'clap',
      registry: 'crates.io',
      stated: '3',
      verdict: 'outdated',
      latest: '4',
      source_url: 'https://crates.io/crates/clap',
      reason: null,
      changed: hasClap3,
      old: hasClap3 ? 'Use clap 3.' : null,
      new: hasClap3 ? 'Use clap 4.' : null,
    },
    {
      id: 'i2',
      subject: 'rust',
      registry: 'endoflife.date',
      stated: '1.82',
      verdict: 'current',
      latest: '1.82',
      source_url: 'https://endoflife.date/rust',
      reason: null,
      changed: false,
      old: null,
      new: null,
    },
    {
      id: 'i3',
      subject: 'internal-policy',
      registry: 'web',
      stated: 'team rule',
      verdict: 'unverified',
      latest: null,
      source_url: null,
      reason: 'No source could confirm this claim, so it is left untouched.',
      changed: false,
      old: null,
      new: null,
    },
  ];
  const diff = skill.raw
    .split('\n')
    .map((text) => ({ kind: 'same', text }));
  if (hasClap3) {
    const index = diff.findIndex((line) => line.text.includes('clap 3'));
    if (index >= 0) {
      const original = diff[index].text;
      diff[index] = { kind: 'removed', text: original };
      diff.splice(index + 1, 0, { kind: 'added', text: original.split('clap 3').join('clap 4') });
    }
  }
  const analysis = {
    analysis_id: analysisId,
    file_hash: fnv1a(skill.raw),
    items,
    diff,
  };
  state.analyses.set(analysisId, { name: skill.name, fileHash: analysis.file_hash, accepted: [] });
  return analysis;
}

function fnv1a(text) {
  let hash = 0x811c9dc5;
  for (let index = 0; index < text.length; index += 1) {
    hash ^= text.charCodeAt(index);
    hash = Math.imul(hash, 0x01000193) >>> 0;
  }
  return hash.toString(16).padStart(8, '0');
}

/* ------------------------------------------------------------------ */
/* Router                                                              */
/* ------------------------------------------------------------------ */

async function handleApi(req, res, url) {
  const path = url.pathname;
  const method = req.method ?? 'GET';

  if (path === '/api/status' && method === 'GET') {
    const payload = statusPayload();
    payload.providers = providersPayload();
    return ok(res, payload);
  }

  if (path.startsWith('/api/secrets/') && (method === 'PUT' || method === 'DELETE')) {
    const name = decodeURIComponent(path.slice('/api/secrets/'.length));
    if (!(name in SECRETS)) return fail(res, 400, 'bad_request', 'unknown secret name');
    if (method === 'PUT') {
      const body = await jsonBody(req);
      checkFields(body, ['value']);
      const problem = validateSecretValue(body.value);
      if (problem) return fail(res, 400, 'bad_request', problem);
      // Only the fact that it is set and its length are ever kept or returned.
      state.secrets[name] = { status: 'set', origin: 'credentials', length: body.value.trim().length };
      return ok(res, { name, status: 'set', length: state.secrets[name].length });
    }
    state.secrets[name] = { status: 'unset', origin: 'none', length: null };
    return ok(res, { name, status: 'unset' });
  }

  if (path === '/api/settings' && method === 'PUT') {
    const body = await jsonBody(req);
    checkFields(body, ['provider', 'model', 'base_url', 'out_dir']);
    if (body.provider !== undefined) {
      if (!PROVIDERS.some((provider) => provider.name === body.provider)) {
        return fail(res, 400, 'bad_request', 'unknown provider');
      }
      state.provider = { name: body.provider, source: 'toml' };
    }
    for (const key of ['model', 'base_url', 'out_dir']) {
      if (body[key] !== undefined) {
        if (typeof body[key] !== 'string') return fail(res, 400, 'bad_request', `${key} must be a string`);
        state.settings[key] = { value: body[key], source: 'toml' };
      }
    }
    return ok(res, { ...state.settings, provider: activeProvider() });
  }

  if (path === '/api/check/live' && method === 'POST') {
    await jsonBody(req);
    const services = [
      {
        service: 'LLM API',
        ok: state.secrets.LLM_API_KEY.status === 'set',
        detail: state.secrets.LLM_API_KEY.status === 'set' ? 'key accepted' : 'no key configured',
      },
      {
        service: 'Tavily',
        ok: state.secrets.TAVILY_API_KEY.status === 'set',
        detail: state.secrets.TAVILY_API_KEY.status === 'set' ? 'search accepted (1 credit spent)' : 'no key configured',
      },
      {
        service: 'GitHub',
        ok: state.secrets.GITHUB_TOKEN.status === 'set',
        detail: state.secrets.GITHUB_TOKEN.status === 'set' ? 'rate limit 5000/h' : 'anonymous limit 60/h',
      },
    ];
    return ok(res, { services });
  }

  if (path === '/api/skills' && method === 'GET') {
    return ok(
      res,
      state.skills.map((skill) => ({
        name: skill.name,
        description: skill.description,
        lint: skill.lint,
        stale: skill.stale,
      })),
    );
  }

  if (path === '/api/skills' && method === 'POST') {
    const body = await jsonBody(req);
    checkFields(body, ['name', 'raw', 'overwrite', 'confirm_errors']);
    if (!validSkillName(body.name)) return fail(res, 400, 'bad_request', 'invalid skill name');
    if (typeof body.raw !== 'string' || body.raw === '') return fail(res, 400, 'bad_request', 'raw must be a string');
    const existing = findSkill(body.name);
    if (existing && body.overwrite !== true) {
      return fail(res, 409, 'conflict', `the skill ${body.name} already exists`);
    }
    const lint = lintSkill(body.name, body.raw);
    if (lint.errors > 0 && body.confirm_errors !== true) {
      return fail(res, 422, 'lint_errors', 'the skill has lint errors', lint);
    }
    const description = /^description:\s*(.+)$/m.exec(body.raw)?.[1]?.replace(/^"|"$/g, '') ?? '';
    const record = {
      name: body.name,
      description,
      raw: body.raw,
      lint: { errors: lint.errors, warnings: lint.warnings, tokens: lint.tokens },
      stale: { name: body.name, state: 'unknown', checked_at: null, outdated: [] },
    };
    if (existing) Object.assign(existing, record);
    else state.skills.push(record);
    const path = `${state.settings.out_dir.value}/${body.name}/SKILL.md`;
    return ok(res, { path, reload_hint: RELOAD_HINT });
  }

  if (path.startsWith('/api/skills/') && method === 'GET') {
    const name = decodeURIComponent(path.slice('/api/skills/'.length));
    if (!validSkillName(name)) return fail(res, 400, 'bad_request', 'invalid skill name');
    const skill = findSkill(name);
    if (!skill) return fail(res, 404, 'not_found', 'no such skill');
    return ok(res, {
      name: skill.name,
      path: `${state.settings.out_dir.value}/${skill.name}/SKILL.md`,
      raw: skill.raw,
      lint: { ...skill.lint, findings: lintSkill(skill.name, skill.raw).findings },
    });
  }

  if (path === '/api/stale' && method === 'GET') {
    const statuses = state.skills.map((skill) => skill.stale);
    const outdatedSkills = statuses.filter((status) => status.state === 'outdated');
    const summary =
      outdatedSkills.length === 0
        ? `All ${statuses.length} skills look up to date.`
        : `${outdatedSkills.length} skill${outdatedSkills.length === 1 ? '' : 's'} may be outdated: ${outdatedSkills
            .map((status) => status.name)
            .join(', ')}.`;
    const checkedSkills = statuses.filter((status) => status.state !== 'unknown').length;
    return ok(res, {
      statuses,
      summary: {
        text: summary,
        outdated_skills: outdatedSkills.length,
        checked_skills: checkedSkills,
      },
    });
  }

  if (path === '/api/stale/refresh' && method === 'POST') {
    const body = await jsonBody(req);
    checkFields(body, ['force']);
    const jobId = startJob(
      'stale',
      ['Listing installed skills', 'Checking registries', 'Updating the staleness cache'],
      () => {
        state.skills.forEach((skill) => {
          if (skill.stale.state === 'unknown' || body.force === true) {
            skill.stale = {
              ...skill.stale,
              state: skill.stale.outdated.length > 0 ? 'outdated' : 'current',
              checked_at: nowSeconds(),
            };
          }
        });
        return { checked: state.skills.length };
      },
    );
    return jobId ? ok(res, { job_id: jobId }) : fail(res, 429, 'busy', 'two jobs are already running');
  }

  if (path === '/api/guide/interview' && method === 'POST') {
    const body = await jsonBody(req);
    checkFields(body, ['idea']);
    if (typeof body.idea !== 'string' || body.idea.trim() === '') {
      return fail(res, 400, 'bad_request', 'idea must not be empty');
    }
    const jobId = startJob('interview', ['Reading the idea', 'Asking the AI for questions'], interviewResult);
    return jobId ? ok(res, { job_id: jobId }) : fail(res, 429, 'busy', 'two jobs are already running');
  }

  if (path === '/api/guide/proposal' && method === 'POST') {
    const body = await jsonBody(req);
    checkFields(body, ['idea', 'summary', 'questions', 'answers']);
    const jobId = startJob('proposal', ['Collecting the answers', 'Asking the AI for a proposal'], () => ({
      name: 'rust-cli-args',
      purpose: 'Build Rust command line tools with clap',
      stack: 'Rust 1.82, clap 4',
      level: 'intermediate',
      language: 'Rust',
      triggers: ['create a rust cli', 'add clap arguments'],
      notes: 'Prefer the derive API.',
    }));
    return jobId ? ok(res, { job_id: jobId }) : fail(res, 429, 'busy', 'two jobs are already running');
  }

  if (path === '/api/create' && method === 'POST') {
    const body = await jsonBody(req);
    checkFields(body, ['name', 'purpose', 'stack', 'level', 'language']);
    if (!validSkillName(body.name)) return fail(res, 400, 'bad_request', 'invalid skill name');
    if (typeof body.purpose !== 'string' || body.purpose.trim() === '') {
      return fail(res, 400, 'bad_request', 'purpose must not be empty');
    }
    const jobId = startJob('create', ['Drafting the skill', 'Checking the token budget', 'Linting the reply'], () => {
      const raw = renderSkill(body);
      const lint = lintSkill(body.name, raw);
      return {
        raw,
        lint: { errors: lint.errors, warnings: lint.warnings, tokens: lint.tokens, findings: lint.findings },
        shortened: false,
        usage: { total_tokens: 1234 },
      };
    });
    return jobId ? ok(res, { job_id: jobId }) : fail(res, 429, 'busy', 'two jobs are already running');
  }

  if (path === '/api/update/analyze' && method === 'POST') {
    const body = await jsonBody(req);
    checkFields(body, ['name']);
    if (!validSkillName(body.name)) return fail(res, 400, 'bad_request', 'invalid skill name');
    const skill = findSkill(body.name);
    if (!skill) return fail(res, 404, 'not_found', 'no such skill');
    const jobId = startJob('update', ['Extracting claims', 'Checking registries', 'Comparing with the skill'], () =>
      buildAnalysis(skill),
    );
    return jobId ? ok(res, { job_id: jobId }) : fail(res, 429, 'busy', 'two jobs are already running');
  }

  if (path === '/api/update/apply' && method === 'POST') {
    const body = await jsonBody(req);
    checkFields(body, ['analysis_id', 'accepted']);
    if (!Array.isArray(body.accepted)) return fail(res, 400, 'bad_request', 'accepted must be an array');
    const analysis = state.analyses.get(body.analysis_id);
    if (!analysis) return fail(res, 404, 'not_found', 'unknown analysis');
    const skill = findSkill(analysis.name);
    if (!skill) return fail(res, 404, 'not_found', 'no such skill');
    // ?conflict=1 exercises the "skill changed since the analysis" path.
    if (url.searchParams.get('conflict') === '1' || fnv1a(skill.raw) !== analysis.fileHash) {
      return fail(res, 409, 'conflict', 'the skill changed since the analysis');
    }
    let applied = 0;
    if (body.accepted.includes('i1') && skill.raw.includes('clap 3')) {
      skill.raw = skill.raw.replaceAll('clap 3', 'clap 4').replaceAll('Use clap 3.', 'Use clap 4.');
      skill.stale = { ...skill.stale, state: 'current', checked_at: nowSeconds(), outdated: [] };
      applied += 1;
    }
    analysis.fileHash = fnv1a(skill.raw);
    return ok(res, {
      path: `${state.settings.out_dir.value}/${skill.name}/SKILL.md`,
      applied,
      reload_hint: RELOAD_HINT,
    });
  }

  if (path === '/api/suggest' && method === 'POST') {
    const body = await jsonBody(req);
    checkFields(body, ['name']);
    if (state.secrets.TAVILY_API_KEY.status !== 'set') {
      return fail(res, 503, 'not_configured', 'suggest needs a Tavily key; add TAVILY_API_KEY in setup');
    }
    const jobId = startJob('suggest', ['Searching the web', 'Filtering topics already covered'], () => ({
      suggestions: [
        {
          title: 'clap derive macros',
          why: 'The market documents derive-based parsing and this skill only shows the builder API.',
          evidence_url: 'https://docs.rs/clap/latest/clap/_derive/index.html',
        },
        {
          title: 'clap value parsers',
          why: 'Custom value parsers appear in the current documentation and are missing here.',
          evidence_url: 'https://docs.rs/clap/latest/clap/builder/struct.Arg.html',
        },
      ],
    }));
    return jobId ? ok(res, { job_id: jobId }) : fail(res, 429, 'busy', 'two jobs are already running');
  }

  if (path.startsWith('/api/jobs/')) {
    const id = decodeURIComponent(path.slice('/api/jobs/'.length));
    const job = state.jobs.get(id);
    if (!job) return fail(res, 404, 'not_found', 'unknown job');
    if (method === 'GET') return ok(res, jobPayload(job));
    if (method === 'DELETE') {
      cancelJob(job);
      return ok(res, { cancelled: true });
    }
  }

  return fail(res, 404, 'not_found', 'unknown endpoint');
}

/* ------------------------------------------------------------------ */
/* Static files                                                        */
/* ------------------------------------------------------------------ */

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.ico': 'image/x-icon',
  '.json': 'application/json; charset=utf-8',
  '.webmanifest': 'application/manifest+json',
};

function serveStatic(req, res, url) {
  const pathname = decodeURIComponent(url.pathname);
  const relative = pathname === '/' ? 'index.html' : pathname.replace(/^\/+/, '');
  const candidate = resolve(DIST, relative);
  const insideDist = candidate === DIST || candidate.startsWith(DIST + sep);
  if (insideDist && existsSync(candidate) && statSync(candidate).isFile()) {
    const body = readFileSync(candidate);
    const headers = {
      'Content-Type': MIME[extname(candidate)] ?? 'application/octet-stream',
    };
    if (candidate.endsWith('.html')) headers['Content-Security-Policy'] = CSP;
    if (candidate.endsWith('.html')) headers['Cache-Control'] = 'no-store';
    res.writeHead(200, headers);
    res.end(body);
    return;
  }
  // SPA fallback: any other GET path renders the app shell.
  const index = join(DIST, 'index.html');
  if (!existsSync(index)) {
    res.writeHead(503, { 'Content-Type': 'text/plain; charset=utf-8' });
    res.end('web/dist is missing: run `npm run build` first\n');
    return;
  }
  res.writeHead(200, {
    'Content-Type': MIME['.html'],
    'Content-Security-Policy': CSP,
    'Cache-Control': 'no-store',
  });
  res.end(readFileSync(index));
}

/* ------------------------------------------------------------------ */
/* Server                                                              */
/* ------------------------------------------------------------------ */

function hostAllowed(host) {
  return host === `127.0.0.1:${port}` || host === `localhost:${port}`;
}

function originAllowed(origin) {
  if (origin === undefined) return true;
  return (
    origin === `http://127.0.0.1:${port}` ||
    origin === `http://localhost:${port}` ||
    DEV_ORIGINS.includes(origin)
  );
}

function tokenMatches(header) {
  if (typeof header !== 'string') return false;
  const given = Buffer.from(header);
  const expected = Buffer.from(TOKEN);
  if (given.length !== expected.length) return false;
  return timingSafeEqual(given, expected);
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url ?? '/', `http://${req.headers.host ?? '127.0.0.1'}`);

  // Host allow-list defeats DNS rebinding; Origin check defeats cross-site calls.
  if (!hostAllowed(String(req.headers.host ?? ''))) {
    return fail(res, 403, 'forbidden_origin', 'Host header is not the local server');
  }
  if (!originAllowed(req.headers.origin)) {
    return fail(res, 403, 'forbidden_origin', 'Origin is not the local server');
  }

  const isApi = url.pathname === '/api' || url.pathname.startsWith('/api/');
  if (isApi) {
    res.setHeader('Cache-Control', 'no-store');
    if (!tokenMatches(req.headers['x-skillgen-token'])) {
      return fail(res, 401, 'unauthorized', 'missing or wrong X-Skillgen-Token');
    }
    try {
      await handleApi(req, res, url);
    } catch (failure) {
      if (failure && failure.status !== undefined) {
        return fail(res, failure.status, failure.code ?? 'bad_request', failure.message);
      }
      console.error(failure);
      return fail(res, 500, 'internal', 'the mock server failed');
    }
    return;
  }

  if (req.method !== 'GET' && req.method !== 'HEAD') {
    return fail(res, 404, 'not_found', 'only GET is served outside /api');
  }
  serveStatic(req, res, url);
});

server.listen(PORT, HOST, () => {
  port = server.address().port;
  console.log('skillgen web mock (docs/web-api.md)');
  console.log(`open: http://${HOST}:${port}/#token=${TOKEN}`);
  console.log(`dist: ${DIST}${existsSync(join(DIST, 'index.html')) ? '' : ' (missing: run npm run build)'}`);
  console.log(`token: ${TOKEN}`);
});
