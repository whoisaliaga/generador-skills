# skillgen

Terminal tool (Rust + ratatui) that generates [Pi](https://github.com/) skills with an LLM.

## Run

```bash
# LLM_API_KEY goes in the dotenv file (see below) or your shell
cargo run --bin skillgen
```

Fill the form, press Enter to generate, review the preview, then `s` to save
`<output dir>/<name>/SKILL.md` (`o` overwrites an existing one).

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
- `skillgen-tui`: form, prompt, reply parsing and the `skillgen` binary

Update mode and market research are planned (see `odd/tasks/skillgen.md`).
