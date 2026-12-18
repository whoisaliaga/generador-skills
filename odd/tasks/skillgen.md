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
- S9: Adopt the Gentle Pi skill style guide (gentle-pi docs/skill-style-guide.md) as output format: frontmatter `name` (kebab-case, <=64, equals folder name), `description` one quoted physical line `Trigger: {phrases}. {What it does}.` (<=1024), `license`, `metadata.author`, `metadata.version`; body sections in order: Activation Contract, Hard Rules, Decision Gates, Execution Steps, Output Contract, References; token budget target 180-450, recommended max 700, hard max 1000.
- S10: `skillgen check [--live]`: diagnostic that reports each of LLM_API_KEY, TAVILY_API_KEY, GITHUB_TOKEN as set/unset, origin (shell or dotenv file), length and format problems, never the value; `--live` asks each service whether it accepts the key (LLM API GET /v1/models, Tavily minimal search, GitHub /rate_limit); effective out_dir, model and base URL with their origin.
- S11: `skillgen lint <path>`: validates Pi rules (name regex, <=64, <=1024, name equals folder) and the S9 rules.
- S12: non-interactive subcommands `create`, `update <path> --yes`, `check`, `lint` so the Pi agent can call the tool from bash.
- S13: default output folder `~/.agents/skills`, configurable via out_dir; after writing print a hint to run /reload; never write .atl/skill-registry.md (owned by the Gentle Shell extension).
- S14: Anyone can install and run it: user-level config that works from any directory (`skillgen init` creates it), secrets file readable only by the user, `check` warns when it is not.
- S15: Easy download: one-line installer with checksum verification, prebuilt binaries (Linux, macOS, Windows), package named `skillgen`, release workflow dry-run before publishing.
- S16: Public repo hygiene: quickstart README, CHANGELOG, CONTRIBUTING, SECURITY, default branch `main`.
- S17: "quiero que el pegado de las api y token sea mediante la terminal, y qué explique por qué se usan esas herramientas" — `skillgen setup`: interactive wizard, hidden input, explains why each tool/key is used, saves through the atomic private credentials writer.
- S18: "necesito que la IA me ayude a crear, es decir, no debemos asegurarnos que el usuario vaya escribir correctamente la skills" — guided creation: the AI interviews the user from a rough idea, proposes name, trigger phrases and content; the user only confirms or adjusts.
- S19: "tambien debe notificar cuando una skill debe actualizarce" — staleness check across installed skills with a notification (TUI banner, `skillgen stale`, optional desktop notice and scheduled run); re-checks must not spend LLM tokens each time.
- S20: "soporte para usar la suscripción de claude, opencode go o chat gpt como modelos de ia" — selectable AI provider through API keys only (user decision in L15): OpenAI-compatible HTTP (LLM API, OpenCode Go) and any OpenAI-compatible endpoint; the subscription CLI routes (`claude-cli`, `codex-cli`) were removed in 0.2.1.
- S21: "Si usamos para que tenga una interfaz web con react y que puedas trabajar desde esa interfaz" — local web interface (`skillgen serve`, 127.0.0.1 only, React app embedded in the binary) covering setup with explanations, AI-guided creation, update review and staleness; shares the engines and the JSON contract in docs/web-api.md; user chose "Local, pero priorizarla ya".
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
- T5d S3,S7: TUI update mode (pick existing skill, per-change accept/reject with source, confirm before write) — inline — commit: f4a2b27 (slice 1), 291c392 (slices 2-3)
- T8 S10: `skillgen check [--live]` — worker — commit: 02a60db
- T5e S6: Tavily web search source (key `TAVILY_API_KEY`, user is registering) — inline — commit: 229f8c9

- T9 S9,S11: Gentle-style output (prompt, render with license/metadata, validation) + `skillgen lint` — commit: b7f7766
- T10 S12,S13: non-interactive subcommands + default `~/.agents/skills` + /reload hint — commit: 506bffe

- T5g S8: quality fixes from the real run: patch keeps the author's version precision; review row puts the evidence URL on its own line — inline — commit: 6e4bc57

- T5f S6,S8: `skillgen suggest <path>` + TUI `t` topics screen: market topics missing from a skill, each backed by a search-result URL, report only, never writes — worker — commit: 7c78c1f
- T5h S9,S11: lint accepts section headings with trailing text (found by a real LLM run) — inline — commit: b8db0c6
- T5i S9: create prompt states a 600-token hard limit and a reply over it is sent back once for shortening — inline — commit: 8350113

- T11 S14: config discovery (shell > ./dotenv file > user config dir; ./skillgen.toml > user config.toml), `skillgen init`, secrets-file permission check — worker — commit: 22f31f9
- T12 S15: package rename to `skillgen`, release workflow (checksums, Windows, dry run), install.sh — inline — commit: 8fe08af
- T13 S16: README quickstart, CHANGELOG, CONTRIBUTING, SECURITY, main branch — inline — commit: 16d3b07

- T15 S20: provider abstraction: HTTP (LLM API, OpenCode Go with `x-opencode-session`), `claude -p` and `codex exec` CLI backends, `provider` in config, check/doctor support — worker — commit: 20e8df7
- T16 S17: `skillgen setup` interactive wizard with hidden input and explanations — worker — commit: 36c4000
- T17 S18: AI-guided creation (interview, proposal, review) in TUI and CLI — worker — commit: 31de510
- T18 S19: staleness: claim cache, `skillgen stale`, TUI banner, optional notification — worker — commit: 31de510

- T19 S21: API contract and security model (docs/web-api.md) — inline — commit: 0b533e1
- T20 S21: React + Vite + TypeScript frontend in web/ against the contract, with a mock server and tests — worker — commit: 3dc3292
- T21 S21: Rust server (module in crates/skillgen), embedded assets, `skillgen serve`, token/Host/Origin/CSP defences, jobs, endpoints — worker (after T15) — commit: df62a9f

- T14 S14: review follow-ups (config dir permissions, atomic init --force) + --version/--help — inline — commit: 7c78030
- T22 S15: release workflow builds the web interface before Rust and asserts the binary serves the app; CI web job — inline — commit: 42f76ab
- T23 S21: web UI polish from the real-browser test (Apply disabled after success, header, honest stale wording, single save) — worker — commit: d9f5997
- T24 S19,S21: web status reports permission problems like check; stale summary honest (known/checked_skills) — worker — commit: eebe0d0
- T25 S14,S15: SECURITY and CHANGELOG 0.2.0 — inline — commit: 106c76d
- T26 S17: skillgen setup terminal wizard — worker — commit: 36c4000
- T27 S20: provider abstraction — worker — commit: 20e8df7
- T28 S21: web API contract (docs/web-api.md) — inline — commit: 0b533e1
- T29 S19: staleness engine + guided-creation engine (guide.rs, stale.rs) — worker — commit: 7574a60

## Log
- L1: "Quier elaborar un proyecto para generar skills segun mis necesidades, debe ser en terminal (rust como base), que segun mi preferencia, me cree la skills o me actualice una skill segun el estado actual del mercado."
- L2: Answers: Multi-formato; Ambas; Llamando a un LLM (API); TUI interactiva (ratatui).
- L3: "Usamos para Pi" (output format = Pi SKILL.md; multi-format deferred).
- L4: Provider "LLM API": unified gateway, OpenAI-compatible, `https://api.llmapi.ai/v1/chat/completions`, Bearer `$LLM_API_KEY`.
- L5: "Listo, procede. Te daré el repositorio: https://github.com/whoisaliaga/generador-skills.git"
- L6: User asked for a dotenv-style file to place skills, where skills are saved, and an export option. Creating dotenv files was blocked by the safety policy; user chose "Config sin dotenv" (skillgen.toml; the key stays in the LLM_API_KEY env var).
- L7: "Docs oficiales y busqueda web. Qué me recomiendas para lo de cómo comparar una skills existente con lo nuevo? Y si empieza hacer los commit al repo que te pase" — pushed branch feat/skillgen-mvp; recommended claim-based comparison.
- L8: "No tengo ninguna, existe una opción gratuita? Cual de las opciones de docs oficiales son las mejores?" then "Listo, mientras me registro con Tavily." — go ahead with T5 starting at registry sources (no key needed); Tavily later.
- L9: After a proposal to integrate with Gentle Shell skills (adopt the Gentle style guide, `check`, `lint`, non-interactive subcommands, default ~/.agents/skills): "Si, adoptemos, y para lo siguiente si." — order: T8 check, T5e Tavily, T9 format+lint, T10 subcommands.
- L10: "quiero que acabes todo y avisame cuando lo hayas hecho." — real LLM runs executed: create (format OK, ~670-690 tokens) and update (clap 3 -> clap 4, dry-run then --yes).
- L11: "Toma la mejor desición posible. La de mejor ingieneria. Quiero tener un proyecto listo, no solamente para usarlo yo, sino para que cualquiera pueda usarlo. Y que sea sencillo de descargar." — user delegates engineering decisions; goal: public-ready and easy to download.
- L12: "Ya me gustaria que el pegado de las api y token sea mediante la terminal, y qué explique por qué se usan esas herramientas? Me entiendes? Ahora yo necesito que la IA me ayude a crear, es decir, no debemos asegurarnos que el usuario vaya escribir correctamente la skills, y tambien debe notificar cuando una skill debe actualizarce. Además, tambien debe dar el soporte para usar la suscripción de claude, opencode go o chat gpt como modelos de ia." then "Listo, avisame cualquier cosa".
- L13: Research (official docs): Anthropic forbids third-party apps from routing requests through Claude plan credentials or storing/intermediating them, but allows the end user running the unmodified `claude` binary with their own login; supported headless route is `claude -p --tools "" --output-format json`, login check `claude auth status`. ChatGPT: sanctioned third-party route is Sign in with ChatGPT (not open to a Rust CLI); `codex exec` with the user's own login is the pragmatic route and a ToS grey zone, so it ships as an opt-in with a notice. OpenCode Go is plain HTTP: base `https://opencode.ai/inference/go/openai`, key `oc_sk_...`, required header `x-opencode-session`. Local machine: `claude` 2.1.339 and `opencode` installed, `codex` not.
- L14: "Si usamos para que tenga una interfaz web con react y que puedas trabajar desde esa interfaz. Te parece la idea?" — answered with local-only recommendation; user chose "Local, pero priorizarla ya" (value local_now).
- L15: User feedback: add a real graphical/terminal design (colored `setup` UI), keep only API-key linking (remove `claude-cli`/`codex-cli`), and clarify the hidden key prompt. Also make Ctrl+V paste from the clipboard in hidden input without inserting a literal `v`.
