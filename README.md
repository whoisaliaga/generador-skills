# skillgen

Terminal tool (Rust + ratatui) that generates [Pi](https://github.com/) skills with an LLM.

## Run

```bash
export LLM_API_KEY=...   # required; never stored in files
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

Precedence: environment (`SKILLGEN_OUT_DIR`, `LLM_API_MODEL`, `LLM_API_BASE_URL`) > `skillgen.toml` > defaults
(`./skills`, `gpt-4o`, `https://api.llmapi.ai`). The API key is only read from `LLM_API_KEY`;
a `skillgen.toml` that contains `api_key` is rejected.

## Layout

- `skillgen-core`: skill model, name validation, SKILL.md rendering
- `skillgen-export`: writes the Pi SKILL.md
- `skillgen-llm`: client for the OpenAI-compatible LLM API gateway
- `skillgen-tui`: form, prompt, reply parsing and the `skillgen` binary

Update mode and market research are planned (see `odd/tasks/skillgen.md`).
