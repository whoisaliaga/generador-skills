// TypeScript mirror of docs/web-api.md. The contract changes first, then this file.
// Every field here is part of the JSON contract the Rust server must implement.

export type ErrorCode =
  | 'bad_request'
  | 'unauthorized'
  | 'forbidden_origin'
  | 'not_found'
  | 'conflict'
  | 'too_large'
  | 'lint_errors'
  | 'busy'
  | 'provider_error'
  | 'not_configured'
  | 'internal'
  // client-side only: never sent by the server
  | 'network'
  | 'invalid_response'
  | 'cancelled';

export type SourceKind = 'default' | 'env' | 'toml';
export type SecretStatus = 'set' | 'unset';
export type SecretOrigin = 'shell' | 'dotenv' | 'credentials' | 'none';
export type ProviderKind = 'http' | 'cli';
export type StaleState = 'unknown' | 'current' | 'outdated' | 'error';
export type DiffKind = 'same' | 'removed' | 'added';
export type Verdict = 'current' | 'outdated' | 'unverified';
export type JobStateValue = 'running' | 'done' | 'error';

export interface SecretInfo {
  name: string;
  label: string;
  required: boolean;
  status: SecretStatus;
  origin: SecretOrigin;
  length: number | null;
  problems: string[];
  purpose: string;
  get_it: string;
}

export interface ProviderInfo {
  name: string;
  label: string;
  kind: ProviderKind;
  needs_key: string | null;
  explain: string;
}

export interface ActiveProvider {
  name: string;
  source: SourceKind;
  requires_key: boolean;
  binary_found: boolean | null;
  logged_in: boolean | null;
  notice: string | null;
}

export interface SettingValue {
  value: string;
  source: SourceKind;
}

export interface Settings {
  config_dir: string;
  out_dir: SettingValue;
  model: SettingValue;
  base_url: SettingValue;
}

/** Problems `skillgen check` would also report. The message is the server's exact text. */
export interface ProblemItem {
  code: 'config-dir-writable' | 'credentials-readable';
  message: string;
}

export interface Status {
  version: string;
  provider: ActiveProvider;
  providers: ProviderInfo[];
  secrets: SecretInfo[];
  settings: Settings;
  problem_list: ProblemItem[];
  problems: number;
}

export interface LintFinding {
  severity: 'error' | 'warning';
  code: string;
  message: string;
}

export interface Lint {
  errors: number;
  warnings: number;
  tokens: number;
  findings?: LintFinding[];
}

export interface DetailedLint extends Lint {
  findings: LintFinding[];
}

export interface OutdatedItem {
  subject: string;
  registry: string;
  stated: string;
  latest: string;
  source_url: string;
}

export interface StaleStatus {
  name: string;
  state: StaleState;
  checked_at: number | null;
  outdated: OutdatedItem[];
}

export interface SkillSummary {
  name: string;
  description: string;
  lint: Lint;
  stale: StaleStatus;
}

export interface SkillDetail {
  name: string;
  path: string;
  raw: string;
  lint: DetailedLint;
}

export interface StaleOverview {
  statuses: StaleStatus[];
  summary: { text: string; outdated_skills: number; checked_skills: number };
}

export interface SecretSaveResult {
  name: string;
  status: SecretStatus;
  length?: number;
}

export interface SettingsSaveResult extends Settings {
  provider: ActiveProvider;
}

export interface LiveService {
  service: string;
  ok: boolean;
  detail: string;
}

export interface LiveCheckResult {
  services: LiveService[];
}

export interface ProgressMessage {
  at: number;
  message: string;
}

export interface JobError {
  code: ErrorCode;
  message: string;
}

export interface JobState<T = unknown> {
  id: string;
  kind: string;
  state: JobStateValue;
  progress: ProgressMessage[];
  result: T | null;
  error: JobError | null;
}

export interface JobStart {
  job_id: string;
}

export interface CancelResult {
  cancelled: boolean;
}

export interface InterviewQuestion {
  id: string;
  question: string;
  why: string;
  suggestions: string[];
}

export interface InterviewResult {
  summary: string;
  questions: InterviewQuestion[];
}

export interface Answer {
  id: string;
  text: string;
}

export interface Proposal {
  name: string;
  purpose: string;
  stack: string;
  level: string;
  language: string;
  triggers: string[];
  notes: string;
}

export interface CreateBody {
  name: string;
  purpose: string;
  stack: string;
  level: string;
  language: string;
}

export interface CreateResult {
  raw: string;
  lint: Lint;
  shortened: boolean;
  usage: { total_tokens: number } | null;
}

export interface SaveSkillBody {
  name: string;
  raw: string;
  overwrite: boolean;
  confirm_errors: boolean;
}

export interface SaveSkillResult {
  path: string;
  reload_hint: string;
}

export interface DiffLine {
  kind: DiffKind;
  text: string;
}

export interface UpdateItem {
  id: string;
  subject: string;
  registry: string;
  stated: string;
  verdict: Verdict;
  latest: string | null;
  source_url: string | null;
  reason: string | null;
  changed: boolean;
  old: string | null;
  new: string | null;
}

export interface UpdateAnalysis {
  analysis_id: string;
  file_hash: string;
  items: UpdateItem[];
  diff: DiffLine[];
}

export interface ApplyUpdateBody {
  analysis_id: string;
  accepted: string[];
}

export interface ApplyUpdateResult {
  path: string;
  applied: number;
  reload_hint: string;
}

export interface Suggestion {
  title: string;
  why: string;
  evidence_url: string;
}

export interface SuggestResult {
  suggestions: Suggestion[];
}

export interface SettingsPatch {
  provider?: string;
  model?: string;
  base_url?: string;
  out_dir?: string;
}
