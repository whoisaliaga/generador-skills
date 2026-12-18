# skillgen reference

The complete reference: every command, flag, exit code, rule code and JSON field. For a short
introduction and the install steps, see the [README](../README.md).

## Run

```bash
# First time only: create the user config directory (see Configuration below).
# The key comes from your shell, ./.env or <config dir>/credentials.
cargo run --bin skillgen
```

The start screen offers `c` (create), `g` (guided create), `u` (update) and Esc/`q` (quit).
It also shows a one-line banner read from the staleness cache only (no network, no model, no
writes): a warning naming the skills whose cached verdict is outdated (`Press u to update`), a
dim tip to run `skillgen stale` when no skill has a cached verdict yet, or nothing when every
known skill is current. A missing or corrupt cache shows nothing and never blocks the menu.

**Create:** fill the form, press Enter to generate, review the preview, then `s` to save
`<output dir>/<name>/SKILL.md` (`o` overwrites an existing one; the output dir defaults to
`~/.agents/skills`, see below). The preview runs the linter
(see `skillgen lint` below) and shows `Lint: ok` or `Lint: N errors, M warnings` with the first
findings. Warnings never block saving; with lint errors, `s`/`o` asks for a second key press
(`y` saves, any other key cancels and writes nothing).

Useful before anything else: `skillgen --version` (`-V`) prints `skillgen <version>` and
`skillgen --help` (`-h`, or `skillgen help`) prints the usage on stdout; both exit 0 and read no
config file, dotenv file or network. `--json` with either is a usage error (exit 2).

### Output format (Gentle Pi style guide)

Created skills follow the Gentle Pi skill style guide:

```yaml
---
name: my-skill
description: "Trigger: phrases users will say. What the skill does."
license: Apache-2.0
metadata:
  author: skillgen
  version: "1.0"
---
```

The prompt asks the model for a one-line `Trigger: ...` description and a body with exactly
these `## ` sections, in order: Activation Contract, Hard Rules, Decision Gates, Execution Steps,
Output Contract, References, within about 450 tokens. The model may not comply; the preview lint
shows when it did not. `license` and `author` come from `skillgen.toml` (defaults `Apache-2.0`
and `skillgen`); `version` is always `"1.0"` for a new skill.

**Update:** pick one of the skills in the output directory (↑↓ + Enter; a file that cannot be
parsed is shown with its error). skillgen asks the LLM for the version claims in the skill
(package + stated version) and checks each one against the official registries:
crates.io, npm, PyPI, GitHub Releases and endoflife.date. Each claim is shown as current,
outdated (with the latest version and the source URL) or unverified with the reason.
For outdated claims the LLM proposes a minimal edit of only that fragment.

- Space accepts or rejects a proposed change; claims without a change cannot be toggled.
- `d` or Enter shows the diff (removed lines red, added lines green).
- `y` in the diff writes the file (frontmatter kept as is); Esc goes back without writing.
  Nothing is ever written without `y`.
- Claims that cannot be verified are left untouched. If nothing is outdated, skillgen says
  "Nothing to update: all checked claims are current or unverified" and writes nothing.

`GITHUB_TOKEN` (shell, `./.env` or the user credentials file) is optional; it only raises the
GitHub API rate limit.

**Web search fallback (Tavily).** When `TAVILY_API_KEY` is set and not blank (shell, `./.env` or
the user credentials file; earlier sources win), update mode also searches the web, but only for
claims the registries
cannot verify: registry claims that came back unverified, plus `web` claims (time-sensitive
facts no registry covers, such as a recommended tool or a default; the LLM is allowed to
extract those only when web search is on). Registry-verified claims are never searched.

- Each search spends **1 Tavily credit**. At most 8 claims are searched per run; the rest stay
  unverified with the reason "web search skipped: limit of 8 searches per run reached".
- The LLM judges the claim using only the returned results. The evidence URL shown on the review
  screen always comes from those search results: if the model cites any other URL, gives none,
  or calls a claim outdated without the new value, the claim stays unverified. Search errors,
  inconclusive results and bad replies also leave the claim unverified and untouched.
- Without `TAVILY_API_KEY` nothing changes: no search is made and only registry-backed version
  claims are checked, exactly as before.
- `TAVILY_BASE_URL` (optional) replaces `https://api.tavily.com`, e.g. to point at a local mock
  server for testing; it does nothing without the key.

Severity rule: an ERROR is a violation of a hard limit written in the Gentle style guide or the Pi skills spec (invalid name, description over 1024 characters, over 1000 estimated tokens) or a skill Pi cannot load; Pi itself may still load some of them with a warning. Everything else is a WARNING.

After every successful write (TUI save or update, `skillgen create`, `skillgen update --yes`)
skillgen shows: `Run /reload in your Pi session to pick it up (the skill registry refreshes on
its own).` skillgen never writes the skill registry file itself.

## Non-interactive: `skillgen create` and `skillgen update`

Both run without the TUI so an agent (e.g. Pi from bash) can call them. They load `./.env` and
`<config dir>/credentials` (see Configuration below), then `./skillgen.toml` if it exists, else
`<config dir>/config.toml`; running `skillgen update /some/skill` from a folder with none of those
fails with `LLM_API_KEY is not set` (exit 1) unless the variables are exported in the shell.

```bash
skillgen create --name my-skill --purpose "Review Rust error handling" \
  [--stack "anyhow, thiserror"] [--level intermediate] [--language English] \
  [--out DIR] [--overwrite] [--dry-run]
skillgen update ~/.agents/skills/my-skill          # shows rows + diff, writes nothing
skillgen update ~/.agents/skills/my-skill --yes    # writes the proposed changes
```

**`skillgen create`** uses the same prompt, reply parsing, lint and rendering as the TUI form.
`--level` and `--language` default to `intermediate` and `English`; `--out` beats
`SKILLGEN_OUT_DIR`, `skillgen.toml` and the default folder. It prints the lint findings and the
`summary:` line (same format as `skillgen lint`), then writes `<out>/<name>/SKILL.md` and prints
`Saved <path>` plus the /reload hint.

- An existing skill is never replaced without `--overwrite` (checked before calling the LLM).
- **Lint errors block the write** (exit 1): there is no interactive confirmation here. Use the
  TUI if you want to save a skill with lint errors anyway. Warnings never block.
- `--dry-run` prints the rendered SKILL.md to stdout (the lint report goes to stderr), writes
  nothing and shows no hint; it exits 1 if lint found errors.
- Exit codes: `0` written (or dry run ok), `1` runtime failure (LLM or config error, skill already
  exists, lint errors), `2` usage or validation error (unknown/missing flag value, invalid name,
  empty purpose).

### AI-guided creation: `--idea` and `--guided`

```bash
skillgen create --idea "a skill for reviewing Rust error handling"
skillgen create --idea "a skill for reviewing Rust error handling" --guided
```

`--idea` lets the AI propose the whole skill from one rough idea, with no questions: name,
purpose, stack, level, language and trigger phrases. The trigger phrases are appended to the
purpose as `Trigger phrases: a; b; c`, the proposal is printed on stderr (the same fields as the
JSON `proposal`), and the normal create flow (lint, `--dry-run`, `--overwrite`, `--out`, exit
codes) runs unchanged. Because the name is only known after the proposal, the already-exists
check runs after the proposal call and before the create call (with the same message and exit
code). `--idea` conflicts with `--name` and `--purpose`; `--stack`, `--level` and `--language`
override the proposed values.

`--idea ... --guided` adds an interactive interview before the proposal and requires an
interactive terminal (stdin and stdout must be a TTY; otherwise exit 2 with nothing called and
no model call). It prints the AI summary, then each question with its `why` and numbered
suggestions: type free text, type a number to pick a suggestion, or press Enter to skip. Then
the proposal is printed and you are asked `Continue with this proposal? [Y/n]`; `n` aborts with
exit 130 and writes nothing. Ctrl-C or Esc at any prompt also exits 130, writes nothing and
restores the terminal. `--json` is not allowed with `--guided` (usage error, exit 2).

**`skillgen update <path> [--yes]`** takes a `SKILL.md` or a skill folder and runs the same
pipeline as the TUI update mode (the five registries; Tavily web fallback only when
`TAVILY_API_KEY` is set). It prints one block per claim (with its `source:` line), then the diff
(`- ` removed, `+ ` added, two spaces unchanged).

- **Without `--yes` it never writes**; the last line is `dry run: pass --yes to write`.
- With `--yes` it writes every proposed change (the ones accepted by default in the TUI), keeps
  the frontmatter as is (extra keys included), and prints `Updated <path>` plus the /reload hint.
- Nothing to update: it says so, writes nothing and exits 0.
- Exit codes: `0` ok (dry run, nothing to update, written), `1` runtime failure (LLM/config error,
  malformed SKILL.md, write error), `2` usage error or unreadable path.

## Missing market topics: `skillgen suggest <path>`

```bash
skillgen suggest ~/.agents/skills/my-skill   # or the SKILL.md itself
```

A **report only**: it lists topics the market treats as important that the skill does not cover
yet. It **never edits or writes the skill** (or any other file); adding a topic is up to you.

- Market input is **Tavily web search only** (one search, 1 Tavily credit) for
  `"{name} {first 80 chars of description} best practices 2026"`; the LLM then compares the
  results with the skill body. It needs `LLM_API_KEY` and `TAVILY_API_KEY`. Without
  `TAVILY_API_KEY` it prints `suggest needs TAVILY_API_KEY (web search is the market source)` and
  exits 1 without calling the LLM.
- At most **5** suggestions. Each must cite a URL that is **exactly** one of the search results;
  a suggestion citing any other page (or with no title or reason) is dropped, never shown.
- Output per suggestion: `- <title>`, `  <why>`, `  source: <url>`; with none,
  `No new topics found.`; then a count line such as `Suggestions: 2 topics`.
- Exit codes: `0` ok (with or without suggestions), `1` runtime failure (no Tavily key, search or
  LLM error, bad model reply, malformed SKILL.md), `2` usage error or unreadable path.

In the TUI update mode the review screen shows the same count under its title once the analysis
is done (`Topics: needs TAVILY_API_KEY` when no key is set). Press `t` to open a read-only
**Topics** screen (title, why, `source: <url>` per suggestion; ↑↓ scroll, Esc back). Topics cannot
be selected or accepted and are never written.

Unknown subcommands or flags print the usage and exit 2.

## Stay up to date: `skillgen stale`

```bash
skillgen stale [--force] [--notify] [--fail-on-outdated] [--interval-hours N] [--schedule-help]
```

Checks every installed skill (`<output dir>/<name>/SKILL.md`) for outdated version claims using
the same staleness cache as the web interface (`SKILLGEN_CACHE_DIR`, then
`$XDG_CACHE_HOME/skillgen`, `~/.cache/skillgen`, `%LOCALAPPDATA%\skillgen`). Claims are
re-extracted only when the skill body changed, and a skill is re-checked at most once a day
(`--interval-hours N` changes that to N positive hours; `--force` ignores the interval). Registry
lookups happen only when a check is due; web claims are never sent to a registry source.

Each skill gets one line on stdout:

```text
<name>: current
<name>: outdated (clap 3 -> 4, react 17 -> 19)
<name>: not checked yet
<name>: error: <message>
```

followed by the summary text. Exit codes: `0` ok; `3` when `--fail-on-outdated` is passed and
at least one skill is outdated; `1` a runtime failure that stopped the whole run (unreadable
skills folder, or the provider is not configured while a skill needed a model call and none
could be checked); `2` usage error (unknown/duplicate flag, bad interval). A per-skill error
never aborts the others.

`--notify` sends a desktop notification when (and only when) something is outdated, through
`notify-send` on Linux or `osascript` on macOS, as a program with separate arguments (no shell);
a missing notifier or any failure is only a note on stderr and never changes the exit code. The
body is the summary text and never contains secrets.

`--schedule-help` prints ready-to-paste cron, systemd user service/timer and macOS launchd
plist snippets that run `skillgen stale --notify`, then exits 0 without reading config, without
network and without installing or changing anything. Scheduled jobs have no shell environment,
so the keys must live in the user config folder (run `skillgen setup`). The snippets use the
absolute path of the running executable (or `skillgen` when it cannot be resolved):

```text
# cron
0 9 * * * /usr/local/bin/skillgen stale --notify

# systemd user service + timer
[Service]
ExecStart=/usr/local/bin/skillgen stale --notify
[Timer]
OnCalendar=*-*-* 09:00:00

# macOS launchd (~/Library/LaunchAgents/com.skillgen.stale.plist)
<plist version="1.0">
  ... com.skillgen.stale ...
</plist>
```

`--json` (schema `skillgen/1`, command `stale`) prints one object on stdout and the human text
on stderr, with the same exit codes:

```text
stale:   {"ok":bool,
          "summary":{"text":str, "outdated_skills":N, "outdated_claims":N, "errors":N,
                     "checked_skills":N},
          "skills":[{"name":str, "path":str, "state":"current|outdated|unknown|error",
                     "checked":bool, "llm_used":bool,
                     "outdated":[{"subject":str, "registry":str, "stated":str,
                                  "latest":str, "source_url":str}],
                     "error":str|null}]}
```

`state` is `current`, `outdated`, `unknown` (no cached verdict) or `error`; `checked` is true
only when the check ran on this invocation (false when the cached verdict was reused).

## Install once, run anywhere: `skillgen init`

Installed use should not depend on the directory you happen to be in. `skillgen init` creates the
user config directory (mode `0700`), a commented `config.toml` and a `credentials` file (mode
`0600`):

```bash
skillgen init           # creates what is missing, keeps existing files
skillgen init --force   # rewrites both files (the old ones are replaced)
```

`--force` is atomic: the new content goes to a private temp file in the same directory (mode
`0600` from the start) and is renamed over the target, so an interrupted write never truncates the
credentials you already had.

The directory is, in order: `SKILLGEN_CONFIG_DIR` when set (the explicit override), then
`$XDG_CONFIG_HOME/skillgen`, then `~/.config/skillgen`, then `%APPDATA%\skillgen`, then
`%USERPROFILE%\AppData\Roaming\skillgen`. With none of those available it exits 1 and says to set
`SKILLGEN_CONFIG_DIR`.

If the config directory already exists and is writable by group or others
(`mode & 0o022 != 0`), `init` does not change its mode: it still creates the missing files, exits
0, prints a warning on stderr with the exact fix (`chmod 700 <dir>`) and adds it to the `warnings`
array of its `--json` object.

Only `LLM_API_KEY=` is active in `credentials`; `TAVILY_API_KEY` and `GITHUB_TOKEN` are
commented out. The header says where to get each key and that the file must stay private. The
command prints which files it created or kept, then the next steps: edit the credentials file and
run `skillgen check --live`. Exit codes: `0` ok, `1` I/O failure or no resolvable config
directory, `2` usage.

## Guided setup: `skillgen setup`

```bash
skillgen setup
```

A wizard for a first run. It needs an interactive terminal (stdin **and** stdout are terminals);
with a pipe or a redirect it prints this on stderr and exits `2` without creating or writing
anything:

```text
skillgen setup needs an interactive terminal; use `skillgen init` and edit the credentials file, or export the variables
```

`setup --json` is a usage error (exit `2`): an interactive wizard has no JSON form.

Every step prints a short heading, then a plain explanation of why that tool is used, then the
prompt. Enter accepts the default, and Ctrl-C or Esc cancels. A cancellation exits `130` and
writes nothing from the current step; the steps already saved stay saved. Exit codes: `0` done
(verified or declined), `1` a runtime failure or a required value abandoned after three attempts,
`2` no interactive terminal or a usage error, `130` cancelled.

1. **Welcome.** What skillgen needs, that nothing leaves the machine except the requests to the
   services you pick, and where the files go: the config directory and its `credentials` file are
   printed, and created with the same atomic private writers `skillgen init` uses (mode `0700` for
   the directory, `0600` for the files). Existing files are kept.
2. **Which AI should answer.** A numbered menu built from the same provider list the web interface
   uses, each with its explanation; the default is the provider you already configured. Type a
   number or the provider name. For `claude-cli`/`codex-cli` it prints the vendor notice, checks
   that the program is on `PATH` (and, if you agree, runs `claude auth status` / `codex login
   status`) and needs no key at all; a missing binary shows where to install it and lets you pick
   another provider. `openai-compatible` also asks for the base URL (must start with `http://` or
   `https://`); `opencode-go` notes that its key looks like `oc_sk_...`.
3. **The AI key.** Shows the key's purpose and where to get it (the same text as `GET
   /api/status`), then asks for the value with **hidden input**: no character, no asterisk, no
   length is written to the screen. The value is validated with the same rules as the web API (not
   empty, at most 512 characters, no whitespace, no quotes, no line break); a rejected value is
   never repeated, only the rule is explained, and you get three attempts. A key that is already
   set is shown only as `already set (N characters, from <origin>)` with a keep/replace question.
   A saved key goes through `set_credential` (atomic, mode `0600`, other lines preserved).
4. **Optional tools.** Tavily (web search: verifies the claims the registries cannot, powers
   `skillgen suggest`, has a free tier and each search spends one credit) and a GitHub token
   (optional, only raises the GitHub API rate limit from 60 to 5000 requests per hour, needs no
   scopes). Enter alone skips either one and writes nothing for it.
5. **Model and skills folder.** Shows the model default, the skills folder (`~/.agents/skills`, the
   folder Pi reads) and lets you accept both with Enter or type another value. Only the keys you
   actually set (`provider`, `model`, `base_url`, `out_dir`) are written to `config.toml` with
   `write_config_atomic`; every other line and comment of the file is kept.
6. **Verify.** Asks `Test the connections now? [Y/n]` (default yes). When a Tavily key is set it
   warns first that the Tavily test spends one credit. It then runs the same checks as `skillgen
   check --live` and prints `service: OK` or the detail for each one; a key is never printed.
   Finally it summarises which files and key names were saved and says to run `skillgen`.

Hidden input is read in raw mode with `ratatui::crossterm`: Backspace edits, Enter submits,
Ctrl-C/Esc cancels, a bracketed paste (or Ctrl-V) of a key works and its line breaks are dropped,
and raw mode is always restored by a guard, including on an early return or a panic.

## Choosing the AI

`skillgen` can ask five different providers. Select one with `SKILLGEN_PROVIDER` (shell, `./.env`
or `<config dir>/credentials`) or with the `provider` key in `skillgen.toml`/`config.toml`; the
environment wins, then the settings file, then the default.

| Provider | Transport | Needs | Default base URL |
| --- | --- | --- | --- |
| `llmapi` (default) | HTTP, OpenAI-compatible | `LLM_API_KEY` | `https://api.llmapi.ai` |
| `openai-compatible` | HTTP, OpenAI-compatible | `LLM_API_KEY` + a base URL | none: `base_url`/`LLM_API_BASE_URL` is required |
| `opencode-go` | HTTP, OpenAI-compatible | `OPENCODE_API_KEY` (`oc_sk_...`) | `https://opencode.ai/inference/go/openai` |
| `claude-cli` | your own `claude` binary | Claude Code installed and logged in | none |
| `codex-cli` | your own `codex` binary | the OpenAI Codex CLI installed and logged in | none |

```bash
# Use your Claude subscription without an API key:
SKILLGEN_PROVIDER=claude-cli skillgen create --name my-skill --purpose "..."
# or persistently, in <config dir>/config.toml:
# provider = "claude-cli"
```

The HTTP providers send `POST {base_url}/v1/chat/completions` with
`Authorization: Bearer $KEY`. `opencode-go` also sends one opaque `x-opencode-session` header per
process. Model default: `gpt-4o` for the HTTP providers only; the CLI providers pass no model
unless you set `LLM_API_MODEL`/`model`, and then use it.

**Why the CLI routes exist.** Anthropic does not allow third-party applications to route requests
through a Claude plan's credentials or to store them, but it does allow the end user to run their
own installed, unmodified `claude` binary with their own login. So `claude-cli` runs
`claude -p --tools "" --output-format json --strict-mcp-config --disable-slash-commands
--system-prompt-file <private temp file>`: the user prompt goes on stdin, the system prompt goes
through a 0600 temporary file, both are removed afterwards, and the child runs in a fresh empty
temporary directory. `skillgen` never reads, copies or forwards the login: no auth variable is set,
stripped or read, and no credential file is touched.

OpenAI's sanctioned third-party route for ChatGPT plans (Sign in with ChatGPT) is not available to
a Rust CLI, so `codex-cli` runs `codex exec --sandbox read-only --ignore-user-config
--skip-git-repo-check --ephemeral -C <temp dir> -` with your own login. It is opt-in, and
`skillgen check` always prints this notice while it is active:

> codex-cli uses your own ChatGPT login through the codex CLI. OpenAI's terms restrict how ChatGPT
> plans may be used by third-party tools; you are responsible for using it within them.

`claude-cli` prints: "claude-cli runs your own installed Claude Code with your own login; skillgen
never reads or stores your credentials."

**What `check` reports.** The active provider with its source (`env SKILLGEN_PROVIDER (shell)`,
the settings file, or `default`), whether it needs a key, and for the CLI providers whether the
binary is on `PATH`. With `--live` it also runs `claude auth status` / `codex login status` (exit 0
= logged in) and, for `opencode-go`, `GET {base}/v1/models` with the key and session header (404 =
reachable, key not verified; 401/403 = key rejected). A missing binary, a CLI that is not logged in
and an unknown provider name are `PROBLEM`s (exit 1). `--json` adds
`settings.provider: {name, source, requires_key, binary_found, logged_in}`; `logged_in` is `null`
unless `--live` ran. No secret value is ever printed.

**Troubleshooting.** `LLM_API_KEY is not set` → set the key for the active HTTP provider.
`OPENCODE_API_KEY is not set` → `opencode-go` needs its own key. `LLM_API_BASE_URL is not set; the
openai-compatible provider needs a base URL` → set `base_url` in the settings file or
`LLM_API_BASE_URL`. `` `claude` was not found on PATH `` → install Claude Code from
https://code.claude.com; `` `codex` was not found on PATH `` → install the OpenAI Codex CLI. `not
logged in` → run `claude auth login` or `codex login`. `unknown provider "x"` lists the valid
names.

## Check your setup: `skillgen check`

```bash
skillgen check          # offline: no network call
skillgen check --live   # also asks each service whether it accepts the key
```

`skillgen check` does not open the TUI: it prints a report and exits with code 0 when everything
it checked is fine and 1 when there is at least one problem (unknown arguments print the usage and
exit 2). It **never prints a secret value** or any part of it.

For each of `LLM_API_KEY` (required), `TAVILY_API_KEY` and `GITHUB_TOKEN` (optional) it shows:

- `status`: `set, from shell` (exported before skillgen started), `set, from dotenv file` (only
  present after loading `./.env`), `set, from user credentials file` (only present after loading
  `<config dir>/credentials`) or `unset`. A missing
  `LLM_API_KEY` is a problem; missing optional keys are only `info` (`TAVILY_API_KEY` enables the
  web search fallback of update mode).
- `length`: number of characters of the value.
- `expected prefix` (Tavily only): `ok` when the key starts with `tvly-`, otherwise `mismatch`.
- `format`: `ok`, or one `PROBLEM:` line per issue: empty or only whitespace, leading or trailing
  whitespace, wrapped in quotes, contains a newline or carriage return, contains inner spaces.

Then the settings: the resolved `config dir` (or `none` when it cannot be resolved), the
credentials file state, whether `./.env` was loaded, which settings file was used (`skillgen.toml`,
`user config.toml` or none) and whether it was parsed (its parse error is shown as a `PROBLEM:`),
and the effective `out_dir`, `model` and `base_url` with the source that won (`env VAR (shell)`,
`env VAR (dotenv file)`, `env VAR (user credentials file)`, `skillgen.toml`/`user config.toml`
or `default`; for `out_dir` the default says whether it came from `HOME`, `USERPROFILE`, or
neither was set). The last line is the summary with the exit code.

On Unix, when `<config dir>/credentials` exists and is readable by group or others
(`mode & 0o077 != 0`), `check` prints a `PROBLEM:` line with the exact fix
`chmod 600 <path>` and exits 1. The config directory itself is checked too: when it is writable by
group or others (`mode & 0o022 != 0`, so another local user could swap `credentials` or
`config.toml`), `check` prints a `PROBLEM:` with the fix `chmod 700 <dir>` and exits 1. The TUI
and the other subcommands never fail because of either permission problem. Both checks are
skipped on Windows.

`--live` is opt-in; without it no connection is made. For every key that is set and well-formed it
asks the service, with a short timeout, and prints `OK` or the HTTP status with a hint (401/403 =
key rejected, 404 = wrong base URL, timeout/connection error = cannot reach). Response bodies are
never printed.

- LLM API: `GET {base_url}/v1/models` (no token cost).
- Tavily: one real minimal search, which **spends 1 Tavily credit** (a notice is printed first).
- GitHub: `GET https://api.github.com/rate_limit`.

## Lint a skill: `skillgen lint <path>`

```bash
skillgen lint ~/.agents/skills/my-skill          # a skill folder (uses its SKILL.md)
skillgen lint ~/.agents/skills/my-skill/SKILL.md # or the file itself
```

Prints one line per finding (`ERROR code: message` or `WARN code: message`, errors first), then
`summary: N errors, M warnings, ~T tokens (estimate)`. Exit code: `0` no errors (warnings
allowed), `1` at least one error, `2` usage error or unreadable file. It reads only that file (no
dotenv file, no config, no network). The folder name used for `name-folder-mismatch` is the folder
given, or the parent folder of a `SKILL.md`; other `.md` files skip that check.

Token counts are an **estimate**: `ceil(characters / 4)` of the whole file, not a real tokenizer.

| Code | Severity | Meaning |
| --- | --- | --- |
| `frontmatter-missing` | ERROR | file does not start with `---` frontmatter, or it is not closed (Pi does not load it) |
| `name-invalid` | ERROR | `name` is not 1-64 lowercase letters, digits and single hyphens (no leading/trailing hyphen) |
| `description-missing` | ERROR | no `description`, or it is empty (Pi does not load it) |
| `description-too-long` | ERROR | `description` over 1024 characters |
| `budget-hard` | ERROR | over ~1000 tokens (style guide hard max) |
| `name-missing` | WARN | no `name`; Pi falls back to the folder name |
| `name-folder-mismatch` | WARN | `name` differs from the skill folder |
| `description-not-trigger` | WARN | `description` does not start with `Trigger:` |
| `description-multiline` | WARN | `description` is a folded/block scalar or wraps over several lines |
| `description-unquoted` | WARN | `description` is not a quoted string |
| `license-missing` | WARN | no `license` |
| `metadata-author-missing` | WARN | no `metadata.author` |
| `metadata-version-missing` | WARN | no `metadata.version` |
| `metadata-version-unquoted` | WARN | `metadata.version` is not a quoted string |
| `section-missing` | WARN | one of the six required sections is missing (one finding per section) |
| `section-order` | WARN | the required sections are out of order |
| `section-keywords` | WARN | a `Keywords` section is present |
| `budget-recommended` | WARN | over ~700 tokens (recommended max) |
| `budget-target` | WARN | over ~450 tokens (target 180-450) |

Headings count at any level and case-insensitively; headings inside code fences are ignored.
The frontmatter is read line by line (no YAML library), so unusual YAML may be misread.

## JSON output (`--json`)

`skillgen create|stale|update|suggest|lint|check|init` accept `--json` anywhere after (or right before)
the subcommand, e.g. `skillgen update --json path --yes` or `skillgen lint path --json`. Without
`--json` every command behaves exactly as described above.

Rules (stable schema `skillgen/1`):

- **stdout carries exactly one JSON object** per invocation and nothing else (pretty-printed, no
  ANSI colours). Everything a human would read (lint lines, claim rows, diff, `Saved`/`Updated`,
  the /reload hint, notes, warnings, errors, the dry-run SKILL.md text) goes to **stderr**.
- Every object has `"schema": "skillgen/1"` and `"command"` (`create`, `stale`, `update`,
  `suggest`, `lint`, `check` or `init`).
- **Exit codes are the same as without `--json`.** A runtime failure still prints its object
  (`ok: false`, `error` set where the schema has it).
- Usage errors (unknown subcommand, bad or repeated flag, `--json` twice, `--json` with no
  subcommand) print the usage text on stderr, exit `2` and print **no** JSON.
- `check --json` never contains a secret value or any part of one: only its length.

```text
create:  {"ok":bool, "path":string|null, "written":bool, "dry_run":bool,
          "lint":{"errors":N, "warnings":N, "tokens":N,
                  "findings":[{"severity":"error|warning", "code":str, "message":str}]} | null,
          "error":string|null,
          "proposal":{"name":str, "purpose":str, "stack":str, "level":str, "language":str,
                      "triggers":[str], "notes":str} | null}
update:  {"ok":bool, "path":string, "written":bool,
          "items":[{"subject":str, "registry":str, "stated":str,
                    "verdict":"current|outdated|unverified", "latest":str|null,
                    "source_url":str|null, "reason":str|null, "changed":bool,
                    "old":str|null, "new":str|null}],
          "diff":"<unified diff text>", "error":string|null}
suggest: {"ok":bool, "path":string, "suggestions":[{"title":str, "why":str, "evidence_url":str}],
          "error":string|null}
lint:    {"ok":bool, "path":string, "errors":N, "warnings":N, "tokens":N,
          "findings":[{"severity":"error|warning", "code":str, "message":str}]}
check:   {"ok":bool,
          "secrets":[{"name":str, "status":"set|unset",
                      "origin":"shell|dotenv|credentials|none", "length":N,
                      "format_ok":bool, "problems":[str]}],
          "settings":{"dotenv_loaded":bool, "toml_status":str,
                      "config_dir":str|null, "config_dir_mode":N|null,
                      "toml_source":"cwd|user|none",
                      "out_dir":{"value":str, "source":str}, "model":{"value":str, "source":str},
                      "base_url":{"value":str, "source":str}},
          "live":[{"service":str, "ok":bool, "detail":str}] | null, "problems":N}
init:    {"ok":bool, "config_dir":str|null, "created":[str], "kept":[str],
          "warnings":[str], "error":str|null}
stale:   {"ok":bool,
          "summary":{"text":str, "outdated_skills":N, "outdated_claims":N, "errors":N,
                     "checked_skills":N},
          "skills":[{"name":str, "path":str, "state":"current|outdated|unknown|error",
                     "checked":bool, "llm_used":bool,
                     "outdated":[{"subject":str, "registry":str, "stated":str,
                                  "latest":str, "source_url":str}],
                     "error":str|null}]}
```

Field notes:

- `ok` is `true` exactly when the exit code is `0`. `path` is the resolved `SKILL.md` file.
- `create`: `path` is `null` only when validation failed before a target was known; `lint` is
  `null` when no skill was generated (refused before or during the LLM call); `written` is `false`
  on every refusal (already exists, lint errors) and in a `--dry-run` (`dry_run: true`).
  `proposal` is the AI proposal of `create --idea` (effective values after `--stack`, `--level`,
  `--language` overrides) and `null` when `--idea` was not used; `--json` with `--guided` is a
  usage error (exit 2).
- `update`: `written` is `false` without `--yes`. `changed` is `true` for an accepted proposed
  change (`old` -> `new`). `reason` is the unverified reason, or why an outdated claim got no
  change. `diff` is one unified diff hunk of the whole file (`---`/`+++`/`@@` headers, lines
  prefixed by space, `-` or `+`); `""` when there is nothing to update.
- `stale`: `path` is the skill's `SKILL.md`; `state` is `current`, `outdated`, `unknown` (no
  cached verdict) or `error`; `checked` is true only when the check ran on this invocation
  (false when the cached verdict was reused); `outdated` lists the outdated claims with their
  source URLs; `error` is per-skill and never aborts the others.
- `lint`: an unreadable file gives `ok: false` with zero counts and `findings: []` (exit 2; the
  reason is on stderr).
- `check`: `problems` per secret are the same messages as the text report (including
  `required but not set`); `format_ok` is `false` on a format problem or a Tavily prefix mismatch.
  `origin` is `shell`, `dotenv`, `credentials` or `none`. `toml_status` is `not_found`, `parsed`
  or `invalid: <reason>`; `toml_source` says which settings file won (`cwd` = `./skillgen.toml`,
  `user` = `<config dir>/config.toml`, `none` = defaults) and `config_dir` is `null` when it
  cannot be resolved. `config_dir_mode` is the directory's permission bits on Unix (`null` when
  unknown or not applicable). `live` is `null` without `--live`; `detail` is the same text as the report
  line. `problems` is the total count that decides the exit code (it also counts a malformed
  credentials file, a credentials file readable by group or others and a config directory
  writable by group or others).
- `init`: `created` and `kept` are file paths; `ok` is `false` with `error` set (exit 1) when the
  config directory cannot be resolved or a file cannot be written. `warnings` is always present
  (empty when nothing needs a manual fix) and holds, for example, the `chmod 700 <dir>` hint for a
  pre-existing config directory writable by group or others. `--json` still never prints a
  secret value.

Example: an agent checks a skill and reads the proposed changes.

```bash
skillgen update ~/.agents/skills/my-skill --json 2>/dev/null \
  | jq -r '.items[] | select(.verdict == "outdated") | "\(.subject): \(.stated) -> \(.latest) (\(.source_url))"'
# apply them once reviewed:
skillgen update ~/.agents/skills/my-skill --yes --json | jq '.written'
```

## Where skills are saved (and "export")

Saving writes the final file, so exporting to Pi means saving straight into the folder Pi reads
skills from. By default that is `~/.agents/skills` (`$HOME/.agents/skills`; `USERPROFILE` when
`HOME` is not set; `./skills` only when neither is set). To use another folder, set it once in the
settings file; an existing settings file with `out_dir` keeps winning over the default:

```toml
out_dir = "/path/to/your/pi/skills"
# model = "gpt-4o"
# base_url = "https://api.llmapi.ai"
# license = "Apache-2.0"   # frontmatter license of created skills
# author = "skillgen"      # frontmatter metadata.author of created skills
```

Unknown keys are rejected. There are two settings files and **only one is used**:

1. `./skillgen.toml` in the directory you run from, when it exists: the project-level override.
2. Otherwise `<config dir>/config.toml`, created by `skillgen init` (see Configuration below).

The first existing file wins entirely; values are never merged across the two.

### Secrets

The API key is only read from `LLM_API_KEY`; a settings file that contains `api_key` is rejected.
Secrets are looked up in this order (a variable already set always wins):

1. your shell environment;
2. `./.env` in the directory you run from, when it exists (the project-level override);
3. `<config dir>/credentials` (the installed, machine-level file; `chmod 600`).

```bash
skillgen init    # creates <config dir>/config.toml and <config dir>/credentials
```

The config directory is, in order: `SKILLGEN_CONFIG_DIR` when set, `$XDG_CONFIG_HOME/skillgen`,
`~/.config/skillgen`, `%APPDATA%\skillgen`, `%USERPROFILE%\AppData\Roaming\skillgen`. So an
installed binary works from any folder once `skillgen init` has run. On Unix the directory is
created with mode `0700` and `credentials` with `0600`; if the credentials file is readable by
group or others, `skillgen check` warns and exits 1 with the exact fix
`chmod 600 <path>` (never printed with any value). This check is skipped on Windows.

Precedence for values: shell variables > the `.env` file in the current directory >
`<config dir>/credentials` (secrets only) and `./skillgen.toml` > `<config dir>/config.toml` >
defaults (`~/.agents/skills`, `gpt-4o`, `https://api.llmapi.ai`). For `skillgen create`, `--out`
beats all of them.

## Web interface: `skillgen serve`

```bash
skillgen serve [--port N] [--no-open]
```

Starts the same features (setup with explanations, AI-guided creation, update review, staleness)
in a local web app. It binds `127.0.0.1` only, never `0.0.0.0`. The default port is `4747`; when it
is busy the server picks a free random port and prints which. On startup it prints

```
skillgen web: http://127.0.0.1:<port>/#token=<64 hex characters>
This link contains this session's token: do not share it or paste it anywhere.
```

The token travels in the URL fragment (browsers never send it to the server), lives only in the
app's memory and is required in the `X-Skillgen-Token` header of every `/api` request. Open the
link in a browser; `--no-open` skips the attempt to launch the default browser. Everything after
`serve` is a usage error (`--json` included; exit 2).

Defences, all from the [API contract](web-api.md#security-model-read-this-first): a request whose
`Host` is not `127.0.0.1:<port>`/`localhost:<port>` or whose `Origin` is not the local app is
rejected with 403 (DNS rebinding); there are no CORS headers ever; `OPTIONS` is 405; the page
carries a strict CSP plus `nosniff`, `no-referrer` and `X-Frame-Options: DENY`; `/api` responses
are `Cache-Control: no-store`; bodies are limited to 1 MiB and must be JSON; unknown JSON fields
are rejected. Secrets are written only through the same atomic, mode-`0600` credentials writer as
`skillgen init`, take effect immediately, and are never returned, logged or shown: status reports
only `set`/`unset`, origin and length. The server exits after 30 minutes without an authenticated
request.

`GET /api/status` also returns `problem_list`: the permission problems
`skillgen check` would report for the config directory the server uses (a group- or
other-writable config directory, a `credentials` file readable by group or others, Unix only).
Both come from the same predicates and carry the same message text as the CLI, so a clean web
status matches a clean `check` exit; `problems` counts them together with the secret and provider
problems.

Staleness data lives in `$XDG_CACHE_HOME/skillgen`, `~/.cache/skillgen` or
`%LOCALAPPDATA%\skillgen`. Slow operations are jobs: `POST` returns a `job_id`, the app polls
`GET /api/jobs/{id}`, at most two run at once (429 `busy`) and finished jobs are kept 10 minutes.

The React app in `web/` is embedded in the binary at build time. Build it first when working from
source; without `web/dist` the binary still builds and serves a page that says how to build it:

```bash
cd web && npm ci && npm run build && cd ..
cargo build -p skillgen
skillgen serve
```

## Layout

- `skillgen-core`: skill model, name validation, SKILL.md rendering, linter
- `skillgen-export`: writes the Pi SKILL.md
- `skillgen-llm`: client for the OpenAI-compatible LLM API gateway
- `skillgen-research`: registry sources (crates.io, npm, PyPI, GitHub Releases, endoflife.date)
  and the Tavily web search client
- `skillgen-update`: claim extraction, verification (registries, then web fallback), minimal
  patches, diff, update pipeline
- `skillgen` (crates/skillgen): form, update flow state, prompt, reply parsing and the `skillgen` binary
