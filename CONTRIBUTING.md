# Contributing

Thanks for helping. skillgen is a small Rust workspace; this page gets you from clone to a passing
pull request.

## Set up

```bash
git clone https://github.com/whoisaliaga/generador-skills
cd generador-skills
cargo build
cargo test --workspace
```

You need a recent stable Rust toolchain (1.82 or newer). Tests never touch the network or your real
configuration, so you do not need any API key to run them.

## Layout

| Crate | What it owns |
| --- | --- |
| `skillgen-core` | the `Skill` model, SKILL.md parsing/rendering, the lint engine |
| `skillgen-export` | listing, reading and atomically writing skills |
| `skillgen-llm` | the OpenAI-compatible LLM gateway client |
| `skillgen-research` | registry sources and the Tavily web search |
| `skillgen-update` | claim extraction, verification, patches, topic suggestions |
| `skillgen` (`crates/skillgen`) | the `skillgen` binary: TUI, subcommands, `--json`, config |

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

CI runs the same three on Linux and macOS.

## Conventions

- **Tests first.** Write a test that fails for the right reason, then the code that makes it pass. A
  behaviour change without a test will be asked for one.
- **Fakes, not the network.** Use the injected `ask` closures, fake `Source`/`WebSearch` types and
  `127.0.0.1` mock servers. Tests that need the real internet are `#[ignore]`.
- **Never print a secret.** No key, token or any part of one in output, errors, `Debug` or fixtures.
  New output needs a test that searches it for a fake key.
- **Nothing is written without confirmation.** Anything that changes a skill file goes through the
  existing confirm-then-write path.
- **Small commits.** Keep each commit around 400 changed lines or fewer, with its tests and docs, and
  use [Conventional Commits](https://www.conventionalcommits.org) (`feat:`, `fix:`, `docs:`, `chore:`).
  Run `cargo fmt` before committing, not in a separate sweeping commit that hides the real change.
- **Docs.** If you add or change a command, flag or message, update `docs/reference.md` (and the command table in `README.md` if it changes).

## Reporting bugs

Open an issue with the command you ran, what you expected, and what happened. Run
`skillgen check --json` and paste the output: it never contains secrets. For a security problem, see
[SECURITY.md](SECURITY.md) instead.
