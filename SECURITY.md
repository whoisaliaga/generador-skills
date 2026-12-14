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
- **Stale checks** (`skillgen stale`) send package names to the same public registries, and call your AI only
  for skills that changed since the last check.
- **Update** also sends package names to the public registries (crates.io, npm, PyPI, GitHub Releases,
  endoflife.date) and, when a Tavily key is set, short search queries to Tavily.
- Review the text of a skill before running `update` or `suggest` if it contains anything private.

## The local web interface

`skillgen serve` starts a web interface on your own machine. It is built so another website open in
your browser cannot use it:

- It listens on `127.0.0.1` only, never on a network interface.
- Every request to the API needs a random per-run token. The token is in the link the command prints, in
  the part after `#`, which browsers never send over the network. The page keeps it in memory only (never in
  `localStorage`, a cookie or the address bar) and the server never sets a cookie.
- It rejects any request whose `Host` or `Origin` is not `127.0.0.1` or `localhost` on its own port, which
  blocks DNS-rebinding and cross-site requests, and it never sends CORS headers.
- The page runs under a strict Content-Security-Policy (no inline scripts, no third-party hosts).
- The API never returns a secret: only whether it is set, where it came from and its length.
- It stops by itself after 30 minutes without use. Do not share the link: it contains the token.

## Using your Claude or ChatGPT subscription

With `SKILLGEN_PROVIDER=claude-cli` or `codex-cli`, skillgen runs **your own installed** Claude Code or Codex
program with **your own login**. skillgen never reads, copies, stores or forwards those credentials, and it
runs the program with its tools turned off, in an empty temporary folder, with your text sent on standard
input rather than on the command line. Your skill text then goes to that vendor like any other use of the
program. Anthropic's and OpenAI's terms decide how a subscription may be used by tools such as this one; the
Claude route is the one Anthropic documents for the unmodified `claude` program, and the Codex route is a
grey area you take responsibility for, which `skillgen check` reminds you of.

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
**Security → Report a vulnerability** on this repository. Include the version (`skillgen --version`), what you did, and what you expected. You will get a
reply as soon as the maintainer can; there is no bug bounty.

If a key was exposed, revoke it at the provider first, then report.
