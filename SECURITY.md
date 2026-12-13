# Security

skillgen reads API keys (`LLM_API_KEY`, and optionally `TAVILY_API_KEY` and `GITHUB_TOKEN`) and sends
text to the services behind them. This page says what it does with them and how to report a problem.

## What skillgen does with your secrets

- Keys are read from the environment, a project dotenv file, or the private
  `credentials` file in your user config directory (created by `skillgen init`).
- They are **never** written to a skill, to `skillgen.toml`, to logs, or to the output of any command
  (text or `--json`). `skillgen check` shows only whether a key is set, where it came from and its length.
  A `skillgen.toml` that contains `api_key` is rejected.
- Keys are sent only to the service they belong to: the LLM gateway you configure (`LLM_API_BASE_URL`),
  Tavily, and GitHub. Nothing is sent anywhere else and there is no telemetry.
- The `credentials` file is created readable only by you (mode 0600 on Linux and macOS), and
  `skillgen check` fails if it is readable by other users.

## What leaves your machine

- **Create / update / suggest** send the skill text and your request to your LLM gateway.
- **Update** also sends package names to the public registries (crates.io, npm, PyPI, GitHub Releases,
  endoflife.date) and, when a Tavily key is set, short search queries to Tavily.
- Review the text of a skill before running `update` or `suggest` if it contains anything private.

## Writing files

skillgen writes a skill file only when you confirm it: `y` in the TUI, `--yes` for `update`, or the
`create` command itself. Writes are atomic (temp file, then rename). It never writes the Gentle Shell
skill registry.

## Installing safely

`install.sh` downloads a release archive and verifies its SHA-256 against the `SHA256SUMS` file of the
same release before installing; on a mismatch it installs nothing. Read the script before piping it to
a shell if you prefer: `curl -fsSL <url> -o install.sh && less install.sh && sh install.sh`.

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's private vulnerability reporting:
**Security → Report a vulnerability** on this repository. Include the version (`skillgen --version` is not
available yet; use the release tag or commit), what you did, and what you expected. You will get a
reply as soon as the maintainer can; there is no bug bounty.

If a key was exposed, revoke it at the provider first, then report.
