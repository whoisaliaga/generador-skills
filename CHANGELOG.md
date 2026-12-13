# Changelog

All notable changes are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org).

## [Unreleased]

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

[Unreleased]: https://github.com/whoisaliaga/generador-skills/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/whoisaliaga/generador-skills/releases/tag/v0.1.0
