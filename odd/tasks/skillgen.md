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
- S8: Update compares claims, not text: extract verifiable claims from the existing skill, check each against sources (registries first, web search second), classify as current / outdated (with corrected value and source URL) / unverified (left untouched), list missing market topics, apply minimal patches, and review each change with its source. Never invent a source.
- S7: Update mode shows a diff and asks confirmation before writing — post-MVP.

## Tasks
- T1 S1: workspace + `skillgen-core` Skill model, name validation, SKILL.md render — inline — commit: 84773f3
- T2 S4: Pi exporter writes `<dir>/<name>/SKILL.md` — inline — commit: 692cc34
- T3 S5: `skillgen-llm` client (chat completions, usage parse, env key, config base_url/model) tested with a local mock server — inline — commit: d4b0963
- T4 S2,S3: `skillgen-tui` create flow + `skillgen` binary — inline — commit: 65afeb5
- T6 S4,S5: `skillgen.toml` config (out_dir, model, base_url; never the key); env vars override file — inline — commit: 8012c97
- T7 S5: load dotenv file at startup, shell vars win — inline — commit: b01c9c7
- T5a S6,S8: `skillgen-research` crate: `Source` trait + registry sources (crates.io, npm, PyPI, GitHub Releases, endoflife.date), base URLs injectable, tested with a local mock server — inline — commit: 5fce1fc
- T5b S8: claims: LLM extracts claims as JSON, verifier classifies current/outdated/unverified against sources — inline — commit: 2d49cb4
- T5c S7,S8: minimal patch generation + line diff — inline — commit: 36bbfc9
- T5d S3,S7: TUI update mode (pick existing skill, per-change accept/reject with source, confirm before write) — inline — commit: f4a2b27 (slice 1 of 3: parse/list/splice)
- T5e S6: Tavily web search source (key `TAVILY_API_KEY`, user is registering) — inline — commit: pending

## Log
- L1: "Quier elaborar un proyecto para generar skills segun mis necesidades, debe ser en terminal (rust como base), que segun mi preferencia, me cree la skills o me actualice una skill segun el estado actual del mercado."
- L2: Answers: Multi-formato; Ambas; Llamando a un LLM (API); TUI interactiva (ratatui).
- L3: "Usamos para Pi" (output format = Pi SKILL.md; multi-format deferred).
- L4: Provider "LLM API": unified gateway, OpenAI-compatible, `https://api.llmapi.ai/v1/chat/completions`, Bearer `$LLM_API_KEY`.
- L5: "Listo, procede. Te daré el repositorio: https://github.com/whoisaliaga/generador-skills.git"
- L6: User asked for a dotenv-style file to place skills, where skills are saved, and an export option. Creating dotenv files was blocked by the safety policy; user chose "Config sin dotenv" (skillgen.toml; the key stays in the LLM_API_KEY env var).
- L7: "Docs oficiales y busqueda web. Qué me recomiendas para lo de cómo comparar una skills existente con lo nuevo? Y si empieza hacer los commit al repo que te pase" — pushed branch feat/skillgen-mvp; recommended claim-based comparison.
- L8: "No tengo ninguna, existe una opción gratuita? Cual de las opciones de docs oficiales son las mejores?" then "Listo, mientras me registro con Tavily." — go ahead with T5 starting at registry sources (no key needed); Tavily later.
