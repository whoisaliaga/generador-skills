# skillgen

Terminal tool (Rust + ratatui) that generates [Pi](https://github.com/) skills with an LLM.

## Run

```bash
export LLM_API_KEY=...                         # required
export LLM_API_BASE_URL=https://api.llmapi.ai  # optional (default shown)
export LLM_API_MODEL=gpt-4o                    # optional (default shown)
cargo run --bin skillgen
```

Fill the form, press Enter to generate, review the preview, then `s` to save
`<output dir>/<name>/SKILL.md` (`o` overwrites an existing one).
The key is read only from the environment and is never written to disk.

## Layout

- `skillgen-core`: skill model, name validation, SKILL.md rendering
- `skillgen-export`: writes the Pi SKILL.md
- `skillgen-llm`: client for the OpenAI-compatible LLM API gateway
- `skillgen-tui`: form, prompt, reply parsing and the `skillgen` binary

Update mode and market research are planned (see `odd/tasks/skillgen.md`).
