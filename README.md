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
Web search (Tavily) is planned and not implemented yet, so only registry-backed version
claims are checked today.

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
- `skillgen-update`: claim extraction, verification, minimal patches, diff, update pipeline
- `skillgen-tui`: form, update flow state, prompt, reply parsing and the `skillgen` binary

Web search as a source is planned (see `odd/tasks/skillgen.md`).
