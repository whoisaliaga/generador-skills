import type {
  CreateResult,
  SkillSummary,
  StaleOverview,
  Status,
  SuggestResult,
  UpdateAnalysis,
} from '../api/types';

const RELOAD_HINT =
  'Run /reload in your Pi session to pick it up (the skill registry refreshes on its own).';

const SECRET_TEXT: Record<string, { label: string; purpose: string; get_it: string; required: boolean }> = {
  LLM_API_KEY: {
    label: 'AI key',
    purpose:
      'skillgen sends the text of a skill to that AI when it writes or revises one; the key stays only in your private credentials file',
    get_it: 'Sign in at llmapi.ai, open the API keys page and copy your key (it looks like sk-...).',
    required: true,
  },
  OPENCODE_API_KEY: {
    label: 'OpenCode Go key',
    purpose: 'Lets skillgen ask OpenCode Go when that provider is selected.',
    get_it: 'In your OpenCode Go account, create a personal API key (it starts with oc_sk_...).',
    required: false,
  },
  TAVILY_API_KEY: {
    label: 'Tavily key',
    purpose: 'Searches the web in update mode and for the market topics a skill is missing.',
    get_it: 'tavily.com → dashboard → API keys, it starts with tvly-...',
    required: false,
  },
  GITHUB_TOKEN: {
    label: 'GitHub token',
    purpose: 'Only raises the GitHub API rate limit when release versions are checked.',
    get_it: 'GitHub → Settings → Developer settings → Personal access tokens (classic), no scopes needed',
    required: false,
  },
};

export function statusFixture(overrides: Partial<Status> = {}): Status {
  const base: Status = {
    version: '0.2.0',
    provider: {
      name: 'llmapi',
      source: 'default',
      requires_key: true,
    },
    providers: [
      {
        name: 'llmapi',
        label: 'LLM API gateway',
        kind: 'http',
        needs_key: 'LLM_API_KEY',
        explain: 'An OpenAI-compatible gateway; you pay per use with an API key.',
      },
      {
        name: 'openai-compatible',
        label: 'Your own OpenAI-compatible endpoint',
        kind: 'http',
        needs_key: 'LLM_API_KEY',
        explain: 'Any OpenAI-compatible server you point skillgen at with base_url.',
      },
      {
        name: 'opencode-go',
        label: 'OpenCode Go',
        kind: 'http',
        needs_key: 'OPENCODE_API_KEY',
        explain: "OpenCode Go's own endpoint; needs an oc_sk_ key from that account.",
      },
    ],
    secrets: (['LLM_API_KEY', 'OPENCODE_API_KEY', 'TAVILY_API_KEY', 'GITHUB_TOKEN'] as const).map(
      (name) => ({
        name,
        label: SECRET_TEXT[name]!.label,
        required: SECRET_TEXT[name]!.required,
        status: 'unset' as const,
        origin: 'none' as const,
        length: null,
        problems: [],
        purpose: SECRET_TEXT[name]!.purpose,
        get_it: SECRET_TEXT[name]!.get_it,
      }),
    ),
    settings: {
      config_dir: '/home/u/.config/skillgen',
      out_dir: { value: '/home/u/.agents/skills', source: 'default' },
      model: { value: 'gpt-4o', source: 'default' },
      base_url: { value: 'https://api.llmapi.ai', source: 'default' },
    },
    problem_list: [],
    problems: 0,
  };
  return { ...base, ...overrides };
}

export function setSecret(status: Status, name: string, length: number): Status {
  return {
    ...status,
    secrets: status.secrets.map((secret) =>
      secret.name === name
        ? { ...secret, status: 'set' as const, origin: 'credentials' as const, length }
        : secret,
    ),
  };
}

export const skillsFixture: SkillSummary[] = [
  {
    name: 'rust-cli',
    description: 'Trigger: create a rust cli. Builds Rust command line tools with clap.',
    lint: { errors: 0, warnings: 1, tokens: 640 },
    stale: {
      name: 'rust-cli',
      state: 'outdated',
      checked_at: 1_710_000_000,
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
    description: 'Trigger: write a pi skill. Authors skills in the Gentle style.',
    lint: { errors: 0, warnings: 0, tokens: 410 },
    stale: { name: 'pi-skill-authoring', state: 'current', checked_at: 1_710_000_100, outdated: [] },
  },
  {
    name: 'frontend-notes',
    description: 'Trigger: react notes. Notes about React.',
    lint: { errors: 2, warnings: 3, tokens: 1200 },
    stale: { name: 'frontend-notes', state: 'unknown', checked_at: null, outdated: [] },
  },
  {
    name: 'broken-check',
    description: 'Trigger: broken. A skill whose staleness check failed.',
    lint: { errors: 0, warnings: 0, tokens: 200 },
    stale: { name: 'broken-check', state: 'error', checked_at: 1_710_000_200, outdated: [] },
  },
];

export const staleFixture: StaleOverview = {
  statuses: skillsFixture.map((skill) => skill.stale),
  summary: {
    text: '1 skill may be outdated: rust-cli (clap 3 -> 4).',
    outdated_skills: 1,
    checked_skills: 2,
  },
};

export const skillDetailFixture = {
  name: 'rust-cli',
  path: '/home/u/.agents/skills/rust-cli/SKILL.md',
  raw: '---\nname: rust-cli\n---\n# Rust CLI\n',
  lint: { errors: 0, warnings: 1, tokens: 640, findings: [] },
};

export const createResultFixture: CreateResult = {
  raw: '---\nname: rust-cli\n---\n# Rust CLI\n\nUse clap 4.\n',
  lint: {
    errors: 0,
    warnings: 0,
    tokens: 420,
    findings: [],
  },
  shortened: false,
  usage: { total_tokens: 1234 },
};

export const analysisFixture: UpdateAnalysis = {
  analysis_id: 'a1',
  file_hash: 'fnv1a-abc',
  items: [
    {
      id: 'i1',
      subject: 'clap',
      registry: 'crates.io',
      stated: '3',
      verdict: 'outdated',
      latest: '4',
      source_url: 'https://crates.io/crates/clap',
      reason: null,
      changed: true,
      old: 'Use clap 3.',
      new: 'Use clap 4.',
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
  ],
  diff: [
    { kind: 'same', text: '# Rust CLI' },
    { kind: 'removed', text: 'Use clap 3.' },
    { kind: 'added', text: 'Use clap 4.' },
  ],
};

export const suggestFixture: SuggestResult = {
  suggestions: [
    {
      title: 'clap derive macros',
      why: 'The market documents derive-based parsing and this skill only shows the builder API.',
      evidence_url: 'https://docs.rs/clap/latest/clap/_derive/index.html',
    },
  ],
};

export const saveResultFixture = {
  path: '/home/u/.agents/skills/rust-cli/SKILL.md',
  reload_hint: RELOAD_HINT,
};

export const SECRET_VALUE = 'tvly-very-secret-value';
export const TOKEN = 'deadbeef0123';
