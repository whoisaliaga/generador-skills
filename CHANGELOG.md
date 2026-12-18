# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org).

## [Unreleased]

## [0.2.1]

### Removed
- Subscription CLI providers (`claude-cli` and `codex-cli`) are gone: skillgen now links to the AI
  only through API keys (`llmapi`, `openai-compatible`, `opencode-go`). A config that still names a
  removed provider fails with the list of valid names. The `binary_found`, `logged_in` and `notice`
  fields were removed from the provider status and JSON shape.

### Changed
- `skillgen setup` is a designed terminal interface: rule-delimited steps, colored badge and
  headings, green prompts and ok lines, yellow warnings, red errors, with a plain `NO_COLOR`
  fallback and one clean header.
- `skillgen setup` explains each key in concrete terms (chosen provider, where to get it) and
  accepts Ctrl+V through the system clipboard without ever inserting a literal `v`; Ctrl+U clears
  the buffer, other Ctrl+letter combos are ignored, and nothing typed or pasted is echoed. The
  wizard ends with a pointer to `skillgen serve`.
- Docs, README and the web setup page follow the API-only provider list and shared secret texts.

## [0.2.0]

### Added
- **Local web interface:** `skillgen serve` opens a React app on `127.0.0.1` to set up keys, create skills
  with the AI, review updates and see which skills are stale. It is built into the binary, protected by a
  per-run token, strict `Host`/`Origin` checks and a strict CSP, and never shows a secret back.
- **Choose your AI:** besides LLM API, any OpenAI-compatible endpoint and OpenCode Go, you can use your own
  installed Claude Code (`claude-cli`) or Codex (`codex-cli`) with your own login. skillgen never touches
  those credentials.
- **`skillgen setup`:** a terminal wizard that explains why each tool is used, asks for keys with hidden
  input and saves them privately.
- **AI-guided creation:** you no longer have to write the skill spec correctly. `skillgen create --idea` lets
  the AI propose everything, `--guided` lets it interview you, and the TUI (`g`) and the web do the same.
- **Stay up to date:** `skillgen stale` checks your skills against the registries without calling the AI
  again unless a skill changed, can send a desktop notification (`--notify`), prints cron/systemd/launchd
  snippets (`--schedule-help`), and the TUI start screen shows a banner when skills may be outdated.
- `skillgen init`, a user-level config folder that works from any directory, `--version` and `--help`.

### Changed
- Credentials are written atomically with owner-only permissions, and `skillgen check` fails when the config
  folder is writable by other users or the credentials file is readable by them.
- The config folder is resolved once, so a project dotenv file cannot redirect where credentials are read
  from (found by the native code review).
- The package is now named `skillgen`; release archives ship for Linux, macOS and Windows with checksums.


## [0.1.0]

First public release.

### Added
- Terminal UI (ratatui) to **create** a skill from your preferences and to **update** an existing one.
- Output in the Gentle Pi skill style: one-line `Trigger:` description, `license` and `metadata`,
  and the six standard sections; a reply over the token budget is sent back once for shortening.
- `skillgen lint`: checks the Pi loader rules and the Gentle style guide, with stable rule codes.
- **Update mode** that compares claims, not text: package versions are checked against crates.io, npm,
  PyPI, GitHub Releases and endoflife.date; what they cannot confirm is searched with Tavily (optional).
  Every correction carries a source URL that came from a real result; nothing is written without
  confirmation, and extra frontmatter keys are preserved.
- `skillgen suggest`: topics the market covers and the skill does not, each with a source (report only).
- Non-interactive `create`, `update`, `suggest`, `lint` and `check`, with `--json` output (schema
  `skillgen/1`) so an agent can call them.
- `skillgen check [--live]`: diagnoses keys and settings without ever printing a secret.
- Configuration from the environment, a project dotenv file and `skillgen.toml`.
- Default skills folder `~/.agents/skills`, with a reminder to run `/reload` in Pi.

[Unreleased]: https://github.com/whoisaliaga/generador-skills/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/whoisaliaga/generador-skills/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/whoisaliaga/generador-skills/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/whoisaliaga/generador-skills/releases/tag/v0.1.0
