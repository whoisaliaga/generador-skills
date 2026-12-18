# skillgen web: API contract and security model

`skillgen serve` starts a local web interface. The React app in `web/` and the Rust server share this
contract. Change the contract first, then both sides. Everything runs on the user's machine: there is no
hosted service.

## Security model (read this first)

The server handles API keys, so it must resist other websites the user has open in the same browser.

| Threat | Defence |
| --- | --- |
| Another machine reaches the server | Bind to `127.0.0.1` only (never `0.0.0.0`). |
| A web page in another tab calls the API (CSRF) | Every `/api` request needs the header `X-Skillgen-Token`; the token is random per run and never set as a cookie. No CORS headers are ever sent. |
| DNS rebinding (a hostile domain resolves to 127.0.0.1) | Reject any request whose `Host` is not `127.0.0.1:<port>` or `localhost:<port>`; reject a present `Origin` that is not `http://127.0.0.1:<port>` or `http://localhost:<port>`. |
| Token leaks through logs or Referer | The token is delivered in the URL **fragment** (`http://127.0.0.1:PORT/#token=<hex>`), which browsers never send to servers. The app reads it into memory and immediately removes it from the address bar. It is never stored in `localStorage`, `sessionStorage` or a cookie. Compare tokens in constant time. |
| A secret is read back by the page | The API never returns a secret value: only `set`/`unset`, origin and length. |
| Script injection | Strict CSP on the page: `default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'`. No inline scripts, no CDN, no external fonts. |
| Cached sensitive responses | `Cache-Control: no-store` on every `/api` response. |
| Oversized or malformed input | Body limit 1 MiB; JSON only; unknown fields rejected; names validated. |
| Forgotten server | The server exits after 30 minutes without an authenticated request. |

Secrets are written only through the same atomic, mode-0600 credentials writer the CLI uses
(`skillgen init`), and never appear in any response, log or error message.

## Conventions

- All bodies are UTF-8 JSON. Every response has `Content-Type: application/json` and one of:
  - success: `{"ok": true, "data": <payload>}`
  - failure: `{"ok": false, "error": {"code": "<code>", "message": "<human text>"}}`
- HTTP status: 200 success, 400 `bad_request`, 401 `unauthorized`, 403 `forbidden_origin`,
  404 `not_found`, 409 `conflict`, 413 `too_large`, 422 `lint_errors`, 429 `busy`,
  502 `provider_error`, 503 `not_configured`, 500 `internal`. Two transport errors have their own
  code: 405 `method_not_allowed` (any `OPTIONS` request, or a known path with the wrong method)
  and 415 `unsupported_media_type` (a body that is not `application/json`). A job cancelled with
  `DELETE /api/jobs/{id}` ends in `state: "error"` with code `cancelled`.
- Static files (the app itself) are served without a token from `/`. Everything under `/api` needs it.
- Skills are addressed by `name` (the folder name inside the configured skills folder), never by
  a filesystem path. The server resolves and validates the name; a name with `/`, `..` or a dot
  prefix is `bad_request`.
- Slow operations (anything that calls an AI or the network) are **jobs**: the `POST` returns
  immediately with `{"job_id": "<id>"}` and the app polls `GET /api/jobs/{id}` about once a second.

## Jobs

`GET /api/jobs/{id}` returns

```json
{ "id": "j1", "kind": "create", "state": "running|done|error",
  "progress": [{ "at": 1710000000, "message": "Asking the AI to write the skill" }],
  "result": null, "error": null }
```

`result` holds the payload documented per endpoint when `state` is `done`; `error` is
`{code, message}` when `state` is `error`. `DELETE /api/jobs/{id}` cancels best-effort and
returns `{ "cancelled": true }`. At most 2 jobs run at once, otherwise `429 busy`. Finished jobs are kept
for 10 minutes.

## Setup and status

### `GET /api/status`

```json
{
  "version": "0.2.0",
  "provider": { "name": "llmapi", "source": "default|env|toml", "requires_key": true },
  "providers": [
    { "name": "llmapi", "label": "LLM API gateway", "kind": "http", "needs_key": "LLM_API_KEY",
      "explain": "An OpenAI-compatible gateway; you pay per use with an API key." },
    { "name": "openai-compatible", "label": "Your own OpenAI-compatible endpoint", "kind": "http",
      "needs_key": "LLM_API_KEY",
      "explain": "Any OpenAI-compatible server you point skillgen at with base_url." },
    { "name": "opencode-go", "label": "OpenCode Go", "kind": "http", "needs_key": "OPENCODE_API_KEY",
      "explain": "OpenCode Go's own endpoint; needs an oc_sk_ key from that account." }
  ],
  "secrets": [
    { "name": "LLM_API_KEY", "label": "AI key", "required": true, "status": "set|unset",
      "origin": "shell|dotenv|credentials|none", "length": 34, "problems": [],
      "purpose": "skillgen sends the text of a skill to that AI when it writes or revises one; the key stays only in your private credentials file",
      "get_it": "Sign in at llmapi.ai, open the API keys page and copy your key (it looks like sk-...)." }
  ],
  "settings": {
    "config_dir": "/home/u/.config/skillgen",
    "out_dir": { "value": "/home/u/.agents/skills", "source": "default|env|toml" },
    "model": { "value": "gpt-4o", "source": "default|env|toml" },
    "base_url": { "value": "https://api.llmapi.ai", "source": "default|env|toml" }
  },
  "problem_list": [
    { "code": "config-dir-writable",
      "message": "writable by group or others, so another local user could replace your credentials or config.toml; fix: chmod 700 /home/u/.config/skillgen" },
    { "code": "credentials-readable",
      "message": "readable by group or others; fix: chmod 600 /home/u/.config/skillgen/credentials" }
  ],
  "problems": 2
}
```

`secrets[]` always lists `LLM_API_KEY`, `OPENCODE_API_KEY`, `TAVILY_API_KEY`, `GITHUB_TOKEN`
with their `purpose` text (why skillgen uses that tool) and concrete `get_it` instructions so the app
and the terminal wizard explain the same thing. `LLM_API_KEY`'s `get_it` follows the active
provider (llmapi or your own OpenAI-compatible server). `required` depends on the active provider.
`providers[]` always lists the three API providers (`llmapi`, `openai-compatible`, `opencode-go`);
the subscription CLI routes were removed in 0.2.1, so a `provider` of `claude-cli` or `codex-cli` is
reported as unknown and `PUT /api/settings` rejects it with the three valid names.

`problem_list` is the permission part of what `skillgen check` reports, for the config directory this
server actually uses. It is built from the same predicates and carries the same message text the CLI
prints (so the app never paraphrases it), and it is empty when that directory is private. Codes:

| `code` | Reported when (Unix only; `check` and this endpoint report nothing on Windows) |
| --- | --- |
| `config-dir-writable` | The config directory is writable by group or others (`mode & 0o022 != 0`). The message ends with `fix: chmod 700 <config dir>`. |
| `credentials-readable` | `<config dir>/credentials` is readable by group or others (`mode & 0o077 != 0`). The message ends with `fix: chmod 600 <credentials>`. |

`problems` counts every problem the app should surface: each item of `problem_list`, the per-secret
problems (a missing required key or a value problem) and the provider problems. The app shows
`problem_list` messages as a warning block and uses `problems` for the checklist, so "no problems" in
the web matches a clean `skillgen check` exit. No member of this payload ever contains a secret value.

### `PUT /api/secrets/{name}`

Body `{"value": "<secret>"}`. `name` must be one of the four names above (else `bad_request`). The value
is trimmed and validated (no whitespace inside, no quotes, no newline, not empty, at most 512 characters);
a bad value is `bad_request` with a message that never repeats the value. Writes the credentials
file atomically (0600). Response `{"name": "...", "status": "set", "length": 34}`.

### `DELETE /api/secrets/{name}`

Removes the line from the credentials file. Response `{"name": "...", "status": "unset"}`.

### `PUT /api/settings`

Body: any of `{"provider", "model", "base_url", "out_dir"}`. Unknown providers (including the removed
`claude-cli`/`codex-cli`) are `bad_request` with the three valid names. Writes `config.toml`
atomically. Response is the `settings` object plus `provider` (`{name, source, requires_key}`).

### `POST /api/check/live`

Asks each configured service whether it accepts its key (the same checks as `skillgen check --live`).
Response `{"services": [{"service": "LLM API", "ok": true, "detail": "key accepted"}]}`.
Details never contain a key. Tavily's check spends one credit; the app must say so before calling.

## Skills

### `GET /api/skills`

```json
[{ "name": "rust-cli", "description": "Trigger: ...", "lint": {"errors": 0, "warnings": 1, "tokens": 640},
   "stale": { "state": "unknown|current|outdated|error", "checked_at": 1710000000,
              "outdated": [{ "subject": "clap", "registry": "crates.io", "stated": "3",
                             "latest": "4", "source_url": "https://crates.io/crates/clap" }] } }]
```

### `GET /api/skills/{name}`

`{ "name", "path", "raw": "<SKILL.md text>", "lint": { "errors", "warnings", "tokens", "findings": [{"severity","code","message"}] } }`

### `POST /api/skills`

Saves a skill. Body `{"name", "raw", "overwrite": false, "confirm_errors": false}`.
`409 conflict` when it exists and `overwrite` is false. `422 lint_errors` (with the lint object in
`error.details`) when lint has errors and `confirm_errors` is false. Response
`{"path": "...", "reload_hint": "Run /reload in your Pi session to pick it up ..."}`.

## Creating with the AI (guided)

### `POST /api/guide/interview` (job)

Body `{"idea": "rough idea in the user's words"}`. Result
`{"summary": "...", "questions": [{"id": "q1", "question": "...", "why": "...", "suggestions": ["..."]}]}`.
An empty question list means the AI needs nothing more.

### `POST /api/guide/proposal` (job)

Body `{"idea", "summary", "questions": [...], "answers": [{"id": "q1", "text": "..."}]}`. Result
`{"name", "purpose", "stack", "level", "language", "triggers": ["..."], "notes": "..."}`.

### `POST /api/create` (job)

Body `{"name", "purpose", "stack", "level", "language"}` (usually the edited proposal). Result
`{"raw": "<SKILL.md>", "lint": {...}, "shortened": false, "usage": {"total_tokens": 1234}|null}`.
Nothing is written; the app shows a preview and then calls `POST /api/skills`.

## Updating

### `POST /api/update/analyze` (job)

Body `{"name"}`. Result

```json
{ "analysis_id": "a1", "file_hash": "<fnv1a>",
  "items": [{ "id": "i1", "subject": "clap", "registry": "crates.io", "stated": "3",
              "verdict": "current|outdated|unverified", "latest": "4", "source_url": "https://...",
              "reason": null, "changed": true, "old": "Use clap 3.", "new": "Use clap 4." }],
  "diff": [{ "kind": "same|removed|added", "text": "..." }] }
```

### `POST /api/update/apply`

Body `{"analysis_id": "a1", "accepted": ["i1"]}`. The server re-reads the file and answers
`409 conflict` if its hash differs from `file_hash` (the skill changed since the analysis). Writes only
the accepted changes. Response `{"path", "applied": 1, "reload_hint"}`.

### `POST /api/suggest` (job)

Body `{"name"}`. Needs a Tavily key (`503 not_configured` otherwise). Result
`{"suggestions": [{"title", "why", "evidence_url"}]}`. Report only; nothing is written.

## Staleness

### `GET /api/stale`

`{"statuses": [{"name", "state", "checked_at", "outdated": [...]}], "summary": {"text": "2 skills may be outdated: ...", "outdated_skills": 2, "checked_skills": 3}}`.
Served from the cache; it never calls the AI.

`checked_skills` counts the skills that have a real verdict (checked now, or reused from the cache).
When it is `0`, `text` says `No skills have been checked yet. Run `skillgen stale` to check them.`
instead of claiming everything is current; the app keeps its own neutral message in that case.

### `POST /api/stale/refresh` (job)

Body `{"force": false}`. Re-checks the skills that are due (or all with `force`).

## Frontend rules that follow from this contract

- Never put a secret, or the token, in `localStorage`, `sessionStorage`, a cookie or the URL after boot.
- No inline scripts or styles, no third-party hosts (the CSP forbids them).
- After saving a secret, clear the input and show only `set` and the length.
- Show the `reload_hint` after every write.
- Always show a job's `progress` messages; never block the UI on a job.
