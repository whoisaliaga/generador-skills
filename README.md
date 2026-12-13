# skillgen

Terminal tool (Rust + ratatui) that generates [Pi](https://github.com/) skills with an LLM.

## Run

```bash
# LLM_API_KEY goes in the dotenv file (see below) or your shell
cargo run --bin skillgen
```

The start screen offers `c` (create), `u` (update) and Esc/`q` (quit).

**Create:** fill the form, press Enter to generate, review the preview, then `s` to save
`<output dir>/<name>/SKILL.md` (`o` overwrites an existing one).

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

`GITHUB_TOKEN` (shell or dotenv file) is optional; it only raises the GitHub API rate limit.

**Web search fallback (Tavily).** When `TAVILY_API_KEY` is set and not blank (shell or dotenv
file; the shell wins), update mode also searches the web, but only for claims the registries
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
  present after loading the dotenv file in the current directory) or `unset`. A missing
  `LLM_API_KEY` is a problem; missing optional keys are only `info` (`TAVILY_API_KEY` enables the
  web search fallback of update mode).
- `length`: number of characters of the value.
- `expected prefix` (Tavily only): `ok` when the key starts with `tvly-`, otherwise `mismatch`.
- `format`: `ok`, or one `PROBLEM:` line per issue: empty or only whitespace, leading or trailing
  whitespace, wrapped in quotes, contains a newline or carriage return, contains inner spaces.

Then the settings: whether the dotenv file was loaded, whether `skillgen.toml` was found and
parsed (its parse error is shown as a `PROBLEM:`), and the effective `out_dir`, `model` and
`base_url` with the source that won (`env VAR (shell)`, `env VAR (dotenv file)`, `skillgen.toml`
or `default`). The last line is the summary with the exit code.

`--live` is opt-in; without it no connection is made. For every key that is set and well-formed it
asks the service, with a short timeout, and prints `OK` or the HTTP status with a hint (401/403 =
key rejected, 404 = wrong base URL, timeout/connection error = cannot reach). Response bodies are
never printed.

- LLM API: `GET {base_url}/v1/models` (no token cost).
- Tavily: one real minimal search, which **spends 1 Tavily credit** (a notice is printed first).
- GitHub: `GET https://api.github.com/rate_limit`.

## Where skills are saved (and "export")

Saving writes the final file, so exporting to Pi means saving straight into the folder Pi reads
skills from. Set it once in `skillgen.toml` (read from the current directory):

```toml
out_dir = "/path/to/your/pi/skills"
# model = "gpt-4o"
# base_url = "https://api.llmapi.ai"
```

Precedence: variables already exported in your shell > the dotenv file in the current directory >
`skillgen.toml` > defaults (`./skills`, `gpt-4o`, `https://api.llmapi.ai`).

Put the secrets in a dotenv file next to where you run the program (it is git-ignored and loaded
automatically at startup):

```
LLM_API_KEY=...
# LLM_API_BASE_URL=...   LLM_API_MODEL=...   SKILLGEN_OUT_DIR=...
```

The API key is only read from `LLM_API_KEY` (shell or dotenv file); a `skillgen.toml` that
contains `api_key` is rejected.

## Layout

- `skillgen-core`: skill model, name validation, SKILL.md rendering
- `skillgen-export`: writes the Pi SKILL.md
- `skillgen-llm`: client for the OpenAI-compatible LLM API gateway
- `skillgen-research`: registry sources (crates.io, npm, PyPI, GitHub Releases, endoflife.date)
  and the Tavily web search client
- `skillgen-update`: claim extraction, verification (registries, then web fallback), minimal
  patches, diff, update pipeline
- `skillgen-tui`: form, update flow state, prompt, reply parsing and the `skillgen` binary
