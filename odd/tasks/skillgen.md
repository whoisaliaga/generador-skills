# skillgen: Rust terminal tool that creates/updates Pi skills
MVP: workspace, Skill model, LLM API client, Pi SKILL.md exporter, ratatui create flow.
Update mode and market research follow after the MVP.

## Specs
- S1: "debe ser en terminal (rust como base)" — Cargo workspace, binary `skillgen`.
- S2: "me cree la skills o me actualice una skill segun el estado actual del mercado" — modes create (MVP) and update (later).
- S3: "TUI interactiva (ratatui)" — interactive preference questionnaire.
- S4: "Usamos para Pi" — output is SKILL.md (YAML frontmatter `name`, `description` + markdown body) in `<dir>/<name>/SKILL.md`.
- S5: "Llamando a un LLM (API)" via LLM API gateway: OpenAI-compatible `POST {base_url}/v1/chat/completions`, `Authorization: Bearer $LLM_API_KEY`, default base_url `https://api.llmapi.ai`; model configurable; key only from env, never written to files.
- S6: "Ambas" (docs oficiales + búsqueda web, con fuentes citadas) — post-MVP, `Source` trait.
- S7: Update mode shows a diff and asks confirmation before writing — post-MVP.

## Tasks
- T1 S1: workspace + `skillgen-core` Skill model, name validation, SKILL.md render — inline — commit: 84773f3
- T2 S4: Pi exporter writes `<dir>/<name>/SKILL.md` — inline — commit: 692cc34
- T3 S5: `skillgen-llm` client (chat completions, usage parse, env key, config base_url/model) tested with a local mock server — inline — commit: pending
- T4 S2,S3: `skillgen-tui` create flow + `skillgen` binary — inline — commit: pending
- T5 S6,S7: update mode + market research — post-MVP, not started

## Log
- L1: "Quier elaborar un proyecto para generar skills segun mis necesidades, debe ser en terminal (rust como base), que segun mi preferencia, me cree la skills o me actualice una skill segun el estado actual del mercado."
- L2: Answers: Multi-formato; Ambas; Llamando a un LLM (API); TUI interactiva (ratatui).
- L3: "Usamos para Pi" (output format = Pi SKILL.md; multi-format deferred).
- L4: Provider "LLM API": unified gateway, OpenAI-compatible, `https://api.llmapi.ai/v1/chat/completions`, Bearer `$LLM_API_KEY`.
- L5: "Listo, procede. Te daré el repositorio: https://github.com/whoisaliaga/generador-skills.git"
