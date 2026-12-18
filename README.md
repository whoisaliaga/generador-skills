# skillgen

[![ci](https://github.com/whoisaliaga/generador-skills/actions/workflows/ci.yml/badge.svg)](https://github.com/whoisaliaga/generador-skills/actions/workflows/ci.yml)

Create and update Pi agent skills from your terminal or a local web page, checked against the
current state of the market.

- **Create with the AI.** Describe the idea in your own words; the AI interviews you, proposes the
  name, trigger phrases and content, and you adjust and save. It comes out in the Gentle Pi skill
  style (one-line `Trigger:` description, `license`, `metadata`, six sections) and is linted first.
- **Update** an existing skill. skillgen extracts the version claims it makes ("use clap 3"), checks
  them against crates.io, npm, PyPI, GitHub Releases and endoflife.date, falls back to web search for
  what those cannot confirm, and shows you a diff. Every correction carries a source URL; nothing is
  written until you confirm.
- **Stay up to date.** `skillgen stale` tells you which skills may need updating (with a desktop
  notification if you want), without calling the AI again for unchanged skills.
- **Suggest** topics the market covers and your skill does not, each backed by a search result.
- **Your choice of AI:** an LLM API gateway, OpenCode Go, any OpenAI-compatible endpoint, or your own
  installed Claude Code or Codex with your own login.
- Use it in the **terminal UI**, the **web interface** (`skillgen serve`, local to your machine), or
  as **plain commands with `--json`** for agents.

## Install

**Linux and macOS** — one line, verifies the download's checksum:

```bash
curl -fsSL https://raw.githubusercontent.com/whoisaliaga/generador-skills/main/install.sh | sh
```

Then `skillgen setup` guides you through the keys (hidden input, with an explanation of why each
tool is used).

It installs `skillgen` into `~/.local/bin` (set `SKILLGEN_INSTALL_DIR` to change it). To read the
script first: `curl -fsSL <url> -o install.sh && less install.sh && sh install.sh`.

**Windows** — download `skillgen-<version>-x86_64-pc-windows-msvc.zip` from the
[releases page](https://github.com/whoisaliaga/generador-skills/releases), unzip it and put
`skillgen.exe` on your `PATH`. (The Windows build is produced by CI; it has not been exercised by hand
yet, so please report problems.)

**With Rust** — compiles it for you (Rust 1.82 or newer):

```bash
cargo install --git https://github.com/whoisaliaga/generador-skills skillgen --locked
```

Check it worked: `skillgen --version`.

## Quick start

```bash
skillgen setup             # 1. the guided wizard: explains each tool, asks for the keys with
                           #    hidden input, saves them privately and offers to test them
skillgen check --live      # 2. confirms every key is accepted (never prints a key)
skillgen                   # 3. the interactive UI: c = create, g = guided create, u = update
skillgen serve             # 4. the same features in a local web app (127.0.0.1 only)
```

`skillgen init` is the non-interactive alternative: it only creates the config folder and a
private `credentials` file for you to edit by hand.

The wizard prints the path of the `credentials` file. Any OpenAI-compatible gateway works for
`LLM_API_KEY` (the default is `https://api.llmapi.ai`). You can also use your own Claude
subscription or OpenAI Codex login through the vendor CLIs: set `SKILLGEN_PROVIDER=claude-cli` (or
`codex-cli`) and no API key is needed. See [Choosing the AI](docs/reference.md#choosing-the-ai). `TAVILY_API_KEY` (web search) and `GITHUB_TOKEN`
(higher GitHub rate limit) are optional. `skillgen check` shows where each setting comes from.

Skills are saved to `~/.agents/skills/<name>/SKILL.md`, a folder Pi reads. Run `/reload` in your Pi
session to pick up a new one.

## Commands

| Command | What it does |
| --- | --- |
| `skillgen` | interactive UI (create, guided create, update, review diffs, topics) |
| `skillgen create --name N --purpose "..."` | generate a skill without the UI (`--dry-run` prints it) |
| `skillgen create --idea "..."` | let the AI propose the whole skill from a rough idea (`--guided` interviews you first) |
| `skillgen create --idea "..." --guided` | interactive AI interview, then review and confirm the proposal |
| `skillgen stale [--notify]` | check installed skills for outdated versions using the cached verdicts |
| `skillgen update <path> [--yes]` | check a skill against the market; shows the diff, writes only with `--yes` |
| `skillgen suggest <path>` | topics the skill is missing, each with a source (never edits the skill) |
| `skillgen lint <path>` | validate a skill against the Pi loader and the Gentle style guide |
| `skillgen check [--live]` | diagnose keys and settings without printing a secret |
| `skillgen setup` | guided terminal wizard: explanations, hidden input, validation, live test |
| `skillgen init [--force]` | create the user config folder (non-interactive) |
| `skillgen serve [--port N] [--no-open]` | local web interface on `127.0.0.1` (the printed link carries a per-run token) |
| `--json` | with the commands above: one machine-readable object on stdout |

Every command's flags, exit codes and JSON fields are in the [reference](docs/reference.md).

## Stay up to date

`skillgen stale` re-checks your installed skills without spending tokens on every run: claims are
cached per skill and only re-extracted when the skill body changes, and registry lookups are
throttled to once a day (`--interval-hours` / `--force` control that). It prints one line per
skill plus a summary, exits 3 with `--fail-on-outdated` when something is outdated, and
`--notify` sends a desktop notice (no shell, errors only noted). `skillgen stale --schedule-help`
prints ready-to-paste cron, systemd and launchd snippets that run it daily without installing
anything. The TUI start screen also shows a one-line banner from the cache (no network, no
model): a warning naming outdated skills, or a dim tip to run `skillgen stale` before any skill
has been checked.

## Using it from an agent

Agents call the commands and read `--json`:

```bash
skillgen update ~/.agents/skills/my-skill --json | jq '.items[] | select(.verdict=="outdated")'
```

Exit codes are stable: `0` ok, `1` the command could not do its job, `2` usage error.

## Your keys and your data

- Keys live in your environment or in a private file in your config folder, are never written into a
  skill or printed, and are only sent to the service they belong to.
- Nothing is written to a skill without your confirmation, and writes are atomic.
- There is no telemetry.

Details, including what leaves your machine, are in [SECURITY.md](SECURITY.md).

## More

- [Reference](docs/reference.md) — all commands, flags, lint rules, JSON schema, configuration.
- [Contributing](CONTRIBUTING.md) · [Changelog](CHANGELOG.md) · [License: Apache-2.0](LICENSE)
