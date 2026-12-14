//! `skillgen setup` (S17): an interactive terminal wizard that explains in plain language why each
//! tool and key is used, asks for the values with hidden input (nothing is echoed, not even a
//! single asterisk), validates them with the same rules the web API uses, saves them through the
//! atomic private writers of [`crate::userconfig`] and offers to verify them with the live checks
//! of [`crate::check`].
//!
//! Every side effect is injected: the [`Terminal`], the environment, `PATH`, the vendor command
//! runner and the live checks. The whole flow therefore runs in tests without a terminal, without
//! a network call and without a vendor CLI. A secret value lives only in one local `String` for
//! the few lines that validate and save it: it is never printed, never echoed, and never part of a
//! summary, an error message or a panic text.
use crate::check;
use ratatui::crossterm;
use skillgen_llm::{CommandRunner, Provider};
use std::io::Write as _;

/// Printed (on stderr) when stdin or stdout is not a terminal; nothing is read or written.
pub const NON_INTERACTIVE: &str = "skillgen setup needs an interactive terminal; use `skillgen init` and edit the credentials file, or export the variables";
/// Vendor notices of the CLI providers. [`check::render`] prints the same text, and a test keeps
/// the two in step, so the wizard never paraphrases a terms notice.
pub const CLAUDE_NOTICE: &str = "claude-cli runs your own installed Claude Code with your own login; skillgen never reads or stores your credentials.";
pub const CODEX_NOTICE: &str = "codex-cli uses your own ChatGPT login through the codex CLI. OpenAI's terms restrict how ChatGPT plans may be used by third-party tools; you are responsible for using it within them.";
/// Attempts at one value before the wizard stops.
pub const MAX_TRIES: u32 = 3;

/// One answer from the terminal: the submitted text, or a clean cancellation (Ctrl-C/Esc/EOF).
/// `Debug` deliberately hides the text: an `Input` can carry a secret, and neither a log line nor
/// a panic message may show one.
#[derive(Clone, PartialEq, Eq)]
pub enum Input {
    Text(String),
    Cancel,
}

impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Input::Text(_) => f.write_str("Text(<not shown>)"),
            Input::Cancel => f.write_str("Cancel"),
        }
    }
}

/// The terminal the wizard talks to: the real one in production, a scripted fake in tests.
pub trait Terminal {
    /// Normal wizard output.
    fn print(&mut self, text: &str);
    /// Warnings and errors (stderr on the real terminal).
    fn print_err(&mut self, text: &str);
    /// One visible line. `Err(Input::Cancel)`-style cancellation is reported as [`Input::Cancel`].
    fn read_line(&mut self, prompt: &str) -> std::io::Result<Input>;
    /// One line with no echo at all: the value is never shown on screen.
    fn read_hidden(&mut self, prompt: &str) -> std::io::Result<Input>;
    /// True only when stdin AND stdout are terminals.
    fn is_interactive(&self) -> bool;
}

/// Everything the wizard needs from the machine, injectable so tests never touch the network, the
/// real process environment or a vendor CLI.
pub struct Machine<'a> {
    /// Sets a variable in the process environment after a credential was saved, so the live checks
    /// in the same run see it.
    pub set_env: &'a dyn Fn(&str, &str),
    /// `PATH` used to look for the vendor binaries of the CLI providers.
    pub path_env: Option<String>,
    /// Vendor login probe.
    pub runner: &'a dyn CommandRunner,
    /// Runs the same service checks as `skillgen check --live` and returns one result per service.
    pub live: &'a dyn Fn() -> Vec<check::LiveResult>,
}

/// The real terminal, implemented on `ratatui::crossterm`.
pub struct RealTerminal;

impl Terminal for RealTerminal {
    fn print(&mut self, text: &str) {
        let _ = write_stdout(text);
    }

    fn print_err(&mut self, text: &str) {
        let mut out = std::io::stderr();
        let _ = out.write_all(text.as_bytes());
        let _ = out.flush();
    }

    fn read_line(&mut self, prompt: &str) -> std::io::Result<Input> {
        read_with(prompt, true)
    }

    fn read_hidden(&mut self, prompt: &str) -> std::io::Result<Input> {
        read_with(prompt, false)
    }

    fn is_interactive(&self) -> bool {
        use std::io::IsTerminal;
        std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
    }
}

fn write_stdout(text: &str) -> std::io::Result<()> {
    let mut out = std::io::stdout();
    out.write_all(text.as_bytes())?;
    out.flush()
}

/// Raw mode for exactly one prompt. The guard restores the terminal on every path out, including
/// an early return, a `?` and a panic, so a cancelled wizard never leaves the user's terminal in
/// raw mode with echo disabled.
struct RawGuard;

impl RawGuard {
    fn new() -> std::io::Result<Self> {
        crossterm::terminal::enable_raw_mode()?;
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::EnableBracketedPaste);
        Ok(Self)
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = crossterm::execute!(std::io::stdout(), crossterm::event::DisableBracketedPaste);
        let _ = crossterm::terminal::disable_raw_mode();
    }
}

/// One line from the keyboard. With `echo` the typed characters are shown (an ordinary question);
/// without it nothing is written at all, so a pasted secret has no fingerprint on screen: no
/// characters, no asterisks, no length.
fn read_with(prompt: &str, echo: bool) -> std::io::Result<Input> {
    write_stdout(prompt)?;
    if !(uses_tty()) {
        // Not a terminal (only reachable through an injected environment): read a plain line.
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line)? == 0 {
            return Ok(Input::Cancel);
        }
        return Ok(Input::Text(line.trim_end_matches(['\r', '\n']).to_string()));
    }
    let _guard = RawGuard::new()?;
    let mut buf = String::new();
    loop {
        match crossterm::event::read()? {
            // A bracketed paste: the key arrives at once. Line breaks are dropped, never echoed.
            crossterm::event::Event::Paste(text) => {
                let text: String = text.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
                if echo {
                    write_stdout(&text)?;
                }
                buf.push_str(&text);
            }
            crossterm::event::Event::Key(key)
                if key.kind != crossterm::event::KeyEventKind::Release =>
            {
                match key.code {
                    crossterm::event::KeyCode::Enter => {
                        write_stdout("\r\n")?;
                        return Ok(Input::Text(buf));
                    }
                    crossterm::event::KeyCode::Esc => {
                        write_stdout("\r\n")?;
                        return Ok(Input::Cancel);
                    }
                    crossterm::event::KeyCode::Char('c')
                        if key
                            .modifiers
                            .contains(crossterm::event::KeyModifiers::CONTROL) =>
                    {
                        write_stdout("\r\n")?;
                        return Ok(Input::Cancel);
                    }
                    crossterm::event::KeyCode::Backspace => {
                        if buf.pop().is_some() && echo {
                            write_stdout("\u{8} \u{8}")?;
                        }
                    }
                    crossterm::event::KeyCode::Char(c) => {
                        if echo {
                            write_stdout(&c.to_string())?;
                        }
                        buf.push(c);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

/// True when both ends of the wizard are terminals (checked without an instance).
fn uses_tty() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

/// The wizard: the whole flow, one step at a time. Exit codes: 0 saved and verified (or declined),
/// 1 a runtime failure or an abandoned required value, 2 no interactive terminal, 130 cancelled.
pub fn run(term: &mut dyn Terminal, env: check::Env<'_>, machine: &Machine<'_>) -> i32 {
    if !term.is_interactive() {
        term.print_err(&format!("{NON_INTERACTIVE}\n"));
        return 2;
    }
    let Some(dir) = crate::userconfig::user_config_dir(|k| (env.all)(k)) else {
        term.print_err(&format!(
            "error: cannot find a config directory: set {VAR} (for example {VAR}=~/.config/skillgen) or HOME/APPDATA\n",
            VAR = crate::userconfig::CONFIG_DIR_ENV
        ));
        return 1;
    };
    let mut wizard = Wizard {
        term,
        env,
        machine,
        dir,
        model: None,
        base_url: None,
        out_dir: None,
        saved_keys: Vec::new(),
    };
    match wizard.flow() {
        Ok(()) => 0,
        Err(code) => code,
    }
}

/// One wizard run. Every step is a method so a cancellation (`Err(code)`) unwinds to `run`, which
/// returns the exit code.
struct Wizard<'a> {
    term: &'a mut dyn Terminal,
    env: check::Env<'a>,
    machine: &'a Machine<'a>,
    dir: std::path::PathBuf,
    /// Values the user typed; only these keys are written to `config.toml`.
    model: Option<String>,
    base_url: Option<String>,
    out_dir: Option<String>,
    /// Credentials this run wrote, by name (never by value).
    saved_keys: Vec<&'static str>,
}

impl Wizard<'_> {
    fn flow(&mut self) -> Result<(), i32> {
        self.welcome()?;
        let provider = self.choose_provider()?;
        self.ask_ai_key(provider)?;
        self.optional_tools()?;
        self.model_and_folder(provider)?;
        self.save_config(provider)?;
        self.verify()?;
        self.summary(provider);
        Ok(())
    }

    // ---- step 1: welcome ----

    fn welcome(&mut self) -> Result<(), i32> {
        let creds = crate::userconfig::credentials_path(&self.dir);
        let config = crate::userconfig::config_path(&self.dir);
        self.term.print("skillgen setup\n\n");
        self.term.print(
            "skillgen asks an AI to write Pi skills for you and to check them against the current\n\
             market. Everything it needs stays on this machine: your keys live in one private file\n\
             that only your user can read, and nothing leaves the machine except the requests to\n\
             the services you pick below.\n\n",
        );
        self.term.print(&format!(
            "Config folder: {} (mode 700)\n",
            self.dir.display()
        ));
        self.term.print(&format!(
            "Credentials:   {} (mode 600, never printed)\n",
            creds.display()
        ));
        self.term.print(&format!(
            "Settings:      {} (read from any directory)\n",
            config.display()
        ));
        // The same atomic, private writers `skillgen init` uses; existing files are kept.
        match crate::userconfig::init(&self.dir, false) {
            Ok(outcome) => {
                for path in &outcome.created {
                    self.term.print(&format!("Created {}\n", path.display()));
                }
                for path in &outcome.kept {
                    self.term
                        .print(&format!("Kept {} (left unchanged)\n", path.display()));
                }
                for warning in &outcome.warnings {
                    self.term.print_err(&format!("warning: {warning}\n"));
                }
                Ok(())
            }
            Err(e) => {
                self.term.print_err(&format!("error: {e}\n"));
                Err(1)
            }
        }
    }

    // ---- step 2: the AI ----

    fn choose_provider(&mut self) -> Result<Provider, i32> {
        let current = self.current_provider();
        loop {
            self.print_provider_menu(current);
            let provider = self.read_provider_choice(current)?;
            if !provider.is_cli() {
                if provider == Provider::OpenAiCompatible {
                    self.base_url = Some(self.ask_base_url()?);
                }
                return Ok(provider);
            }
            if self.cli_provider_ready(provider)? {
                return Ok(provider);
            }
        }
    }

    fn print_provider_menu(&mut self, current: Provider) {
        self.term
            .print("\nStep 2 of 6 - which AI should answer?\n\n");
        self.term.print(
            "Each option is a way to reach an AI. Pick the one that matches what you already use.\n\n",
        );
        for (i, info) in crate::web::secrets::PROVIDERS.iter().enumerate() {
            self.term.print(&format!(
                "  {}. {} ({})\n     {}\n",
                i + 1,
                info.label,
                info.name,
                info.explain
            ));
        }
        self.term.print(&format!(
            "\nEnter keeps {}. No key of this wizard is ever shown on screen.\n",
            current.name()
        ));
    }

    fn read_provider_choice(&mut self, current: Provider) -> Result<Provider, i32> {
        let mut tries = 0;
        loop {
            let answer = self.ask_line(&format!(
                "Choose 1-{} or type the name (Enter keeps {}): ",
                crate::web::secrets::PROVIDERS.len(),
                current.name()
            ))?;
            let answer = answer.trim();
            if answer.is_empty() {
                return Ok(current);
            }
            if let Some(provider) = match_provider(answer) {
                return Ok(provider);
            }
            tries += 1;
            if tries >= MAX_TRIES {
                self.term.print_err("error: no valid provider chosen\n");
                return Err(1);
            }
            self.term.print(&format!(
                "That is not one of the options; type a number 1-{} or a name such as {}. \
                 Names: {}.\n",
                crate::web::secrets::PROVIDERS.len(),
                current.name(),
                skillgen_llm::PROVIDER_NAMES.join(", ")
            ));
        }
    }

    /// The CLI providers need no key, only their own program and login. Returns `true` when the
    /// provider can be used; `false` means the user should pick again.
    fn cli_provider_ready(&mut self, provider: Provider) -> Result<bool, i32> {
        let program = provider.program().unwrap_or_default();
        self.term.print(&format!("\n{}\n", cli_notice(provider)));
        match self.machine.path_env.as_deref() {
            None => {
                self.term.print(
                    "PATH is not available, so the program was not checked; skillgen will run it with your own login.\n",
                );
            }
            Some(path) => {
                if skillgen_llm::find_on_path(program, Some(path)).is_none() {
                    self.term.print(&format!(
                        "\n`{program}` was not found on PATH; {}.\n\
                         Install it and run `skillgen setup` again, or pick another option.\n",
                        provider.install_hint().unwrap_or("install it")
                    ));
                    return Ok(false);
                }
                self.term.print(&format!(
                    "\n`{program}` is installed. skillgen runs your own program with your own login and never reads or stores your credentials.\n"
                ));
            }
        }
        let answer = self.ask_line(&format!("Test the {program} login now? [Y/n] "))?;
        if !is_no(&answer) {
            self.probe_login(provider);
        }
        Ok(true)
    }

    fn probe_login(&mut self, provider: Provider) {
        let program = provider.program().unwrap_or_default();
        let fix = match provider {
            Provider::CodexCli => "codex login",
            _ => "claude auth login",
        };
        match skillgen_llm::login_check(provider, self.machine.runner) {
            Ok(true) => self
                .term
                .print(&format!("`{program}` reports a logged-in session.\n")),
            Ok(false) => self.term.print(&format!(
                "`{program}` is not logged in; fix: run `{fix}`.\n"
            )),
            Err(e) => self
                .term
                .print(&format!("could not run the login probe: {e}\n")),
        }
    }

    /// `openai-compatible` needs its own endpoint; anything else is not usable.
    fn ask_base_url(&mut self) -> Result<String, i32> {
        self.term.print(
            "\nYour OpenAI-compatible endpoint: the address skillgen sends the requests to.\n",
        );
        let mut tries = 0;
        loop {
            let answer = self.ask_line("Base URL (for example https://host/v1): ")?;
            let value = answer.trim();
            if is_http_url(value) {
                return Ok(value.to_string());
            }
            tries += 1;
            if tries >= MAX_TRIES {
                self.term.print_err(
                    "error: no valid base URL; openai-compatible needs one that starts with http:// or https://\n",
                );
                return Err(1);
            }
            self.term.print(
                "The base URL must start with http:// or https:// and have a host; try again.\n",
            );
        }
    }

    fn current_provider(&self) -> Provider {
        let from_env = (self.env.all)("SKILLGEN_PROVIDER")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .and_then(|v| Provider::parse(&v).ok());
        let from_file = self
            .file_settings()
            .provider
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .and_then(|v| Provider::parse(&v).ok());
        from_env.or(from_file).unwrap_or(Provider::LlmApi)
    }

    /// The user settings file the wizard reads and writes (`<config dir>/config.toml`); the
    /// project-level `./skillgen.toml` is never touched by `setup`.
    fn file_settings(&self) -> crate::FileConfig {
        let path = crate::userconfig::config_path(&self.dir);
        if !path.is_file() {
            return crate::FileConfig::default();
        }
        crate::FileConfig::load(&path).unwrap_or_default()
    }

    // ---- step 3: the AI key ----

    fn ask_ai_key(&mut self, provider: Provider) -> Result<(), i32> {
        let Some(name) = provider.key_var() else {
            return Ok(());
        };
        let Some(info) = crate::web::secrets::info(name) else {
            return Ok(());
        };
        self.term.print(&format!(
            "\nStep 3 of 6 - {}\n\n{}\n",
            info.label, info.purpose
        ));
        self.term
            .print(&format!("Where to get it: {}\n", info.get_it));
        if provider == Provider::OpenCodeGo {
            self.term.print("The key looks like `oc_sk_...`.\n");
        }
        if let Some(existing) = self.existing(name) {
            let unit = if existing.chars().count() == 1 {
                "character"
            } else {
                "characters"
            };
            let origin = check::origin_env(name, &self.env);
            self.term.print(&format!(
                "\n{name} is already set ({} {unit}, from {}).\n",
                existing.chars().count(),
                origin.label()
            ));
            if !is_no(&self.ask_line("Keep it? [Y/n] ")?) {
                self.term.print("Kept the existing value.\n");
                return Ok(());
            }
            self.term.print("Replacing it.\n");
        }
        self.prompt_and_save(name, false)?;
        Ok(())
    }

    // ---- step 4: the optional tools ----

    fn optional_tools(&mut self) -> Result<(), i32> {
        self.term.print(
            "\nStep 4 of 6 - optional tools\n\n\
             Both are optional: at the key prompt press Enter alone to skip one.\n",
        );
        for (name, extra) in [
            (
                "TAVILY_API_KEY",
                "It has a free tier, and every web search spends one credit.\n",
            ),
            (
                "GITHUB_TOKEN",
                "Only raises the GitHub API rate limit from 60 to 5000 requests per hour; it needs no scopes.\n",
            ),
        ] {
            let Some(info) = crate::web::secrets::info(name) else {
                continue;
            };
            self.term.print(&format!(
                "\n{} - what it is for\n{}\nWhere to get it: {}\n{extra}",
                info.label, info.purpose, info.get_it
            ));
            if let Some(existing) = self.existing(name) {
                self.term.print(&format!(
                    "\n{name} is already set ({} characters, from {}).\n",
                    existing.chars().count(),
                    check::origin_env(name, &self.env).label()
                ));
                if !is_no(&self.ask_line("Keep it? [Y/n] ")?) {
                    self.term.print("Kept the existing value.\n");
                    continue;
                }
                self.term.print("Replacing it.\n");
            }
            self.prompt_and_save(name, true)?;
        }
        Ok(())
    }

    /// Asks for one secret with hidden input, validates it and saves it privately. A required
    /// value is retried `MAX_TRIES` times and then ends the wizard; an optional one is skipped.
    fn prompt_and_save(&mut self, name: &'static str, optional: bool) -> Result<bool, i32> {
        let mut tries = 0;
        loop {
            let prompt = if optional {
                "Paste it, then press Enter (Enter alone skips; nothing is shown): "
            } else {
                "Paste it, then press Enter (nothing is shown): "
            };
            let raw = self.ask_hidden(prompt)?;
            if raw.trim().is_empty() {
                if optional {
                    self.term.print("Skipped.\n");
                    return Ok(false);
                }
                self.term.print("No value entered.\n");
            } else {
                // The same validation the web API uses; on failure only the rule is explained.
                match crate::web::secrets::validate_value(&raw) {
                    Ok(value) => {
                        let path = crate::userconfig::credentials_path(&self.dir);
                        if let Err(e) = crate::userconfig::set_credential(&path, name, Some(&value))
                        {
                            self.term.print_err(&format!("\nerror: {e}\n"));
                            return Err(1);
                        }
                        (self.machine.set_env)(name, &value);
                        self.term.print(&format!(
                            "Saved {name} to {} (mode 600, private).\n",
                            path.display()
                        ));
                        self.saved_keys.push(name);
                        return Ok(true);
                    }
                    Err(e) => self.term.print(&format!(
                        "That value cannot be used: {}. Nothing was saved.\n",
                        e.message
                    )),
                }
            }
            tries += 1;
            if tries >= MAX_TRIES {
                if optional {
                    self.term
                        .print(&format!("Skipped {name} after {MAX_TRIES} attempts.\n"));
                    return Ok(false);
                }
                self.term.print(&format!(
                    "Gave up after {MAX_TRIES} attempts; {name} was not saved.\n"
                ));
                return Err(1);
            }
            self.term.print(&format!(
                "Try again (attempt {} of {MAX_TRIES}).\n",
                tries + 1
            ));
        }
    }

    // ---- step 5: model and skills folder ----

    fn model_and_folder(&mut self, provider: Provider) -> Result<(), i32> {
        self.term.print("\nStep 5 of 6 - model and skills folder\n");
        let file = self.file_settings();
        if provider.is_http() {
            let default_model = self
                .existing("LLM_API_MODEL")
                .or_else(|| file.model.clone())
                .unwrap_or_else(|| skillgen_llm::DEFAULT_MODEL.to_string());
            self.term.print(&format!(
                "\nModel: the model name skillgen asks the gateway for (default: {default_model}).\n"
            ));
            let answer = self.ask_line(&format!("Model (Enter keeps {default_model}): "))?;
            if !answer.trim().is_empty() {
                self.model = Some(answer.trim().to_string());
            }
        }
        let (default_out, _) = crate::default_out_dir(|k| (self.env.all)(k));
        self.term.print(&format!(
            "\nSkills folder: {default_out}. That is the folder Pi reads, so a skill saved there is ready to use.\n"
        ));
        let answer = self.ask_line(&format!("Skills folder (Enter keeps {default_out}): "))?;
        if !answer.trim().is_empty() {
            self.out_dir = Some(answer.trim().to_string());
        }
        Ok(())
    }

    fn save_config(&mut self, provider: Provider) -> Result<(), i32> {
        let path = crate::userconfig::config_path(&self.dir);
        let existing = std::fs::read_to_string(&path).unwrap_or_default();
        let mut pairs: Vec<(&str, String)> = vec![("provider", provider.name().to_string())];
        if let Some(model) = &self.model {
            pairs.push(("model", model.clone()));
        }
        if let Some(base_url) = &self.base_url {
            pairs.push(("base_url", base_url.clone()));
        }
        if let Some(out_dir) = &self.out_dir {
            pairs.push(("out_dir", out_dir.clone()));
        }
        let text = merge_config(&existing, &pairs);
        // Never write a settings file skillgen itself cannot read.
        if let Err(e) = crate::FileConfig::parse(&text) {
            self.term.print_err(&format!("error: {e}\n"));
            return Err(1);
        }
        if let Err(e) = crate::userconfig::write_config_atomic(&path, &text) {
            self.term.print_err(&format!("\nerror: {e}\n"));
            return Err(1);
        }
        self.term.print(&format!(
            "Saved {} (mode 600; every other setting was kept).\n",
            path.display()
        ));
        Ok(())
    }

    // ---- step 6: verify ----

    fn verify(&mut self) -> Result<(), i32> {
        self.term.print("\nStep 6 of 6 - verify\n");
        if self.key_is_set("TAVILY_API_KEY") {
            // The one check that spends something is announced before it runs.
            self.term.print(&format!("{}\n", check::TAVILY_NOTICE));
        }
        let answer = self.ask_line("Test the connections now? [Y/n] ")?;
        if is_no(&answer) {
            self.term
                .print("Skipped the live test (run `skillgen check --live` later).\n");
            return Ok(());
        }
        let results = (self.machine.live)();
        for result in &results {
            self.term.print(&format!(
                "  {}: {}\n",
                result.service,
                check::live_detail(result.outcome)
            ));
        }
        Ok(())
    }

    fn summary(&mut self, provider: Provider) {
        let config = crate::userconfig::config_path(&self.dir);
        let creds = crate::userconfig::credentials_path(&self.dir);
        self.term.print("\nDone. Saved:\n");
        self.term.print(&format!(
            "  settings:    {} (provider = {})\n",
            config.display(),
            provider.name()
        ));
        self.term.print(&format!(
            "  credentials: {} (mode 600, private)\n",
            creds.display()
        ));
        if self.saved_keys.is_empty() {
            self.term.print("  keys:        none changed\n");
        } else {
            self.term
                .print(&format!("  keys:        {}\n", self.saved_keys.join(", ")));
        }
        self.term
            .print("\nNext step: run `skillgen` to start creating a skill.\n");
    }

    // ---- plumbing ----

    /// Set now: either it was there when the wizard started or this run saved it. The injected
    /// environment of the real run is a snapshot, so a value typed a minute ago is only known
    /// through `saved_keys`.
    fn key_is_set(&self, name: &str) -> bool {
        self.existing(name).is_some() || self.saved_keys.contains(&name)
    }

    fn existing(&self, name: &str) -> Option<String> {
        (self.env.all)(name)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    }

    fn ask_line(&mut self, prompt: &str) -> Result<String, i32> {
        match self.term.read_line(prompt) {
            Ok(Input::Text(text)) => Ok(text),
            Ok(Input::Cancel) => Err(self.cancelled()),
            Err(e) => Err(self.read_error(&e)),
        }
    }

    fn ask_hidden(&mut self, prompt: &str) -> Result<String, i32> {
        match self.term.read_hidden(prompt) {
            Ok(Input::Text(text)) => Ok(text),
            Ok(Input::Cancel) => Err(self.cancelled()),
            Err(e) => Err(self.read_error(&e)),
        }
    }

    fn cancelled(&mut self) -> i32 {
        self.term
            .print("\n\ncancelled; nothing from this step was saved.\n");
        130
    }

    fn read_error(&mut self, e: &std::io::Error) -> i32 {
        self.term
            .print_err(&format!("\nerror: cannot read from the terminal: {e}\n"));
        1
    }
}

fn match_provider(answer: &str) -> Option<Provider> {
    let names = &crate::web::secrets::PROVIDERS;
    if let Ok(index) = answer.parse::<usize>() {
        if index >= 1 && index <= names.len() {
            return Provider::parse(names[index - 1].name).ok();
        }
    }
    Provider::parse(answer).ok()
}

fn cli_notice(provider: Provider) -> &'static str {
    match provider {
        Provider::CodexCli => CODEX_NOTICE,
        _ => CLAUDE_NOTICE,
    }
}

/// The default answer of an `[Y/n]` question is yes; only an explicit "n"/"no" declines.
fn is_no(answer: &str) -> bool {
    matches!(answer.trim().to_ascii_lowercase().as_str(), "n" | "no")
}

fn is_http_url(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("http://")
        .or_else(|| value.strip_prefix("https://"))
    else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !host.is_empty() && !value.contains(char::is_whitespace) && !value.contains(['"', '\''])
}

/// Writes `provider`, `model`, `base_url` and `out_dir` into `config.toml`, keeping every other
/// line and comment of the file: a commented key of the template is not the key itself.
pub fn merge_config(existing: &str, pairs: &[(&str, String)]) -> String {
    let mut lines: Vec<String> = existing.lines().map(str::to_string).collect();
    for (key, value) in pairs {
        let line = format!("{key} = {}", toml_string(value));
        let found = lines.iter().position(|candidate| {
            let trimmed = candidate.trim_start();
            !trimmed.starts_with('#')
                && trimmed
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.trim_start().starts_with('='))
        });
        match found {
            Some(index) => lines[index] = line,
            None => lines.push(line),
        }
    }
    let mut text = lines.join("\n");
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// A TOML basic string; the values here are URLs, model names and paths.
fn toml_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `skillgen setup` from the real process: the interactive terminal, the real environment chain
/// (shell, then `./.env`, then the user credentials file) and the real live checks.
pub fn run_cli() -> i32 {
    let mut term = RealTerminal;
    if !term.is_interactive() {
        term.print_err(&format!("{NON_INTERACTIVE}\n"));
        return 2;
    }
    let dir = crate::userconfig::config_dir_once();
    let shell = snapshot();
    let dotenv_path = std::path::Path::new(concat!(".", "env"));
    if dotenv_path.exists() {
        // A malformed file is reported by `skillgen check`; setup never echoes its content.
        let _ = crate::load_env_file(dotenv_path);
    }
    let after_dotenv = snapshot();
    if let Some(dir) = &dir {
        let _ = crate::userconfig::load_credentials(&crate::userconfig::credentials_path(dir));
    }
    let all = snapshot();
    let (shell_get, dotenv_get, all_get) = (
        |k: &str| shell.get(k).cloned(),
        |k: &str| after_dotenv.get(k).cloned(),
        |k: &str| all.get(k).cloned(),
    );
    let env = check::Env {
        shell: &shell_get,
        dotenv: &dotenv_get,
        all: &all_get,
    };
    let set_env = |k: &str, v: &str| std::env::set_var(k, v);
    let live = || {
        let all = snapshot();
        let get = |k: &str| all.get(k).cloned();
        let live_env = check::Env {
            shell: &get,
            dotenv: &get,
            all: &get,
        };
        let config_dir = crate::userconfig::config_dir_once();
        let credentials = config_dir
            .as_ref()
            .map(|d| crate::userconfig::credentials_path(d));
        let files = check::Files {
            dotenv: if dotenv_path.exists() {
                check::Dotenv::Loaded
            } else {
                check::Dotenv::NotFound
            },
            credentials: match &credentials {
                Some(path) if path.exists() => check::CredentialsState::Loaded,
                _ => check::CredentialsState::NotFound,
            },
            credentials_mode: credentials
                .as_deref()
                .and_then(crate::userconfig::file_mode),
            config_dir_mode: config_dir.as_deref().and_then(crate::userconfig::file_mode),
            config_dir: config_dir.clone(),
            cwd_toml: None,
            path_env: std::env::var("PATH").ok(),
        };
        let mut report = check::build_report(&live_env, files);
        check::run_provider_live(&mut report, &skillgen_llm::RealRunner);
        check::run_live(&report, &get, &check::Endpoints::default())
    };
    let machine = Machine {
        set_env: &set_env,
        path_env: std::env::var("PATH").ok(),
        runner: &skillgen_llm::RealRunner,
        live: &live,
    };
    run(&mut term, env, &machine)
}

fn snapshot() -> std::collections::HashMap<String, String> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check;
    use crate::userconfig::{CONFIG_TEMPLATE, CREDENTIALS_TEMPLATE};
    use crate::web::secrets;
    use skillgen_llm::{CommandOutput, CommandSpec, LlmError, Provider};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};

    const FAKE_KEY: &str = "FAKE-SETUP-KEY-0123456789abcdef";

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum Step {
        Line(&'static str),
        Hidden(String),
        Cancel,
    }

    /// Scripted terminal: answers in order and records everything the wizard writes.
    struct FakeTerminal {
        script: RefCell<std::collections::VecDeque<Step>>,
        log: RefCell<String>,
        interactive: bool,
    }

    impl FakeTerminal {
        fn new(interactive: bool, script: Vec<Step>) -> Self {
            Self {
                script: RefCell::new(script.into()),
                log: RefCell::new(String::new()),
                interactive,
            }
        }

        fn log(&self) -> String {
            self.log.borrow().clone()
        }
    }

    impl Terminal for FakeTerminal {
        fn print(&mut self, text: &str) {
            self.log.borrow_mut().push_str(text);
        }

        fn print_err(&mut self, text: &str) {
            self.log.borrow_mut().push_str(text);
        }

        fn is_interactive(&self) -> bool {
            self.interactive
        }

        fn read_line(&mut self, prompt: &str) -> std::io::Result<Input> {
            self.log.borrow_mut().push_str(prompt);
            match self.script.borrow_mut().pop_front() {
                Some(Step::Line(s)) => Ok(Input::Text(s.to_string())),
                Some(Step::Cancel) => Ok(Input::Cancel),
                Some(Step::Hidden(_)) => {
                    panic!("a hidden answer was scripted for a line prompt: {prompt:?}")
                }
                None => panic!("no scripted answer left for the line prompt {prompt:?}"),
            }
        }

        fn read_hidden(&mut self, prompt: &str) -> std::io::Result<Input> {
            self.log.borrow_mut().push_str(prompt);
            match self.script.borrow_mut().pop_front() {
                Some(Step::Hidden(s)) => Ok(Input::Text(s)),
                Some(Step::Cancel) => Ok(Input::Cancel),
                Some(Step::Line(_)) => {
                    panic!("a visible answer was scripted for the hidden prompt {prompt:?}")
                }
                None => panic!("no scripted answer left for the hidden prompt {prompt:?}"),
            }
        }
    }

    struct FakeRunner {
        runs: RefCell<Vec<CommandSpec>>,
        code: Option<i32>,
    }

    impl CommandRunner for FakeRunner {
        fn run(&self, spec: &CommandSpec) -> Result<CommandOutput, LlmError> {
            self.runs.borrow_mut().push(spec.clone());
            Ok(CommandOutput {
                code: self.code,
                stdout: Vec::new(),
                stderr: Vec::new(),
            })
        }
    }

    struct Harness {
        _temp: tempfile::TempDir,
        dir: PathBuf,
        vars: RefCell<HashMap<String, String>>,
        /// Values that came from the credentials file (a lower lookup stage than the shell).
        creds: RefCell<HashMap<String, String>>,
        term: RefCell<FakeTerminal>,
        runner: FakeRunner,
        live_calls: RefCell<usize>,
        live_results: Vec<check::LiveResult>,
    }

    impl Harness {
        fn new(interactive: bool, script: Vec<Step>) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let dir = temp.path().join("cfg");
            let mut vars = HashMap::new();
            vars.insert("SKILLGEN_CONFIG_DIR".to_string(), dir.display().to_string());
            vars.insert(
                "HOME".to_string(),
                temp.path().join("home").display().to_string(),
            );
            vars.insert(
                "PATH".to_string(),
                temp.path().join("bin").display().to_string(),
            );
            Self {
                _temp: temp,
                dir,
                vars: RefCell::new(vars),
                creds: RefCell::new(HashMap::new()),
                term: RefCell::new(FakeTerminal::new(interactive, script)),
                runner: FakeRunner {
                    runs: RefCell::new(Vec::new()),
                    code: Some(0),
                },
                live_calls: RefCell::new(0),
                live_results: Vec::new(),
            }
        }

        fn with_live(mut self, results: Vec<check::LiveResult>) -> Self {
            self.live_results = results;
            self
        }

        /// A fake vendor binary in the injected `PATH`.
        fn install(&self, program: &str) {
            let bin = PathBuf::from(self.vars.borrow().get("PATH").unwrap());
            std::fs::create_dir_all(&bin).unwrap();
            let path = bin.join(program);
            std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
        }

        fn run(&self) -> i32 {
            let shell = |k: &str| self.vars.borrow().get(k).cloned();
            let all = |k: &str| {
                if let Some(value) = self.vars.borrow().get(k) {
                    return Some(value.clone());
                }
                self.creds.borrow().get(k).cloned()
            };
            let setter = |k: &str, v: &str| {
                self.vars.borrow_mut().insert(k.to_string(), v.to_string());
            };
            let env = check::Env {
                shell: &shell,
                dotenv: &shell,
                all: &all,
            };
            let live = || {
                *self.live_calls.borrow_mut() += 1;
                self.live_results.clone()
            };
            let path_env = self.vars.borrow().get("PATH").cloned();
            let machine = Machine {
                set_env: &setter,
                path_env,
                runner: &self.runner,
                live: &live,
            };
            let mut term = self.term.borrow_mut();
            run(&mut *term, env, &machine)
        }

        fn log(&self) -> String {
            self.term.borrow().log()
        }

        fn read(&self, name: &str) -> String {
            std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
        }

        /// Writes a credentials file before the wizard starts (an already configured machine) and
        /// loads it into the injected environment, as `skillgen` does at startup.
        fn preconfigure(&self, text: &str) {
            std::fs::create_dir_all(&self.dir).unwrap();
            std::fs::write(self.dir.join("credentials"), text).unwrap();
            for line in text.lines().map(str::trim) {
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((name, value)) = line.split_once('=') {
                    self.creds
                        .borrow_mut()
                        .insert(name.trim().to_string(), value.trim().to_string());
                }
            }
        }

        #[cfg(unix)]
        fn mode(&self, name: &str) -> u32 {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(self.dir.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777
        }
    }

    /// Every prompt of the default path: provider, AI key, Tavily, GitHub, model, folder, verify.
    fn llmapi_script(key: &str, live_answer: &'static str) -> Vec<Step> {
        vec![
            Step::Line("llmapi"),
            Step::Hidden(key.to_string()),
            Step::Hidden(String::new()),
            Step::Hidden(String::new()),
            Step::Line(""),
            Step::Line(""),
            Step::Line(live_answer),
        ]
    }

    // ---- argument parsing (smallest possible edit to check.rs) ----

    #[test]
    fn setup_is_parsed_listed_in_the_usage_and_rejects_json() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            check::parse_invocation(&args(&["setup"])),
            Ok((check::Cmd::Setup, false))
        );
        assert!(check::USAGE.contains("skillgen setup"), "{}", check::USAGE);
        // `setup` is interactive only: a JSON form does not exist.
        assert_eq!(
            check::parse_invocation(&args(&["setup", "--json"])),
            Err(check::USAGE)
        );
        assert_eq!(
            check::parse_invocation(&args(&["setup", "--bogus"])),
            Err(check::USAGE)
        );
        assert_eq!(
            check::parse_invocation(&args(&["setup", "extra"])),
            Err(check::USAGE)
        );
    }

    // ---- the flow ----

    #[test]
    fn non_interactive_refuses_with_exit_2_and_writes_nothing() {
        let h = Harness::new(false, vec![]);
        assert_eq!(h.run(), 2);
        let log = h.log();
        assert!(log.contains(NON_INTERACTIVE), "{log}");
        assert!(!h.dir.exists(), "the config dir must not be created");
    }

    #[cfg(unix)]
    #[test]
    fn the_wizard_saves_the_key_privately_and_never_shows_it() {
        let h = Harness::new(true, llmapi_script(FAKE_KEY, "n"));
        assert_eq!(h.run(), 0, "{}", h.log());
        let log = h.log();

        // 1. no echo at all: not the value, not a masked stand-in, not its length
        assert!(!log.contains(FAKE_KEY), "the secret leaked into the output");
        assert!(!log.contains("FAKE-SETUP"), "part of the secret leaked");
        assert!(
            !log.contains('*') && !log.contains('\u{2022}'),
            "a masked stand-in leaked the length: {log}"
        );

        // 2. saved through the private atomic writer
        let creds = h.read("credentials");
        assert!(
            creds.contains(&format!("LLM_API_KEY={FAKE_KEY}")),
            "{creds}"
        );
        assert_eq!(h.mode("credentials"), 0o600);
        assert_eq!(h.mode("config.toml"), 0o600);

        // 3. the explanations come from the shared provider/secret list
        for p in secrets::PROVIDERS {
            assert!(log.contains(p.explain), "missing explain for {}", p.name);
        }
        let info = secrets::info("LLM_API_KEY").unwrap();
        assert!(log.contains(info.purpose), "{}", info.purpose);
        assert!(log.contains(info.get_it), "{}", info.get_it);

        // 4. where the files are saved is printed, and the provider is written
        assert!(log.contains(&h.dir.display().to_string()), "{log}");
        assert!(
            h.read("config.toml").contains("provider = \"llmapi\""),
            "{}",
            h.read("config.toml")
        );

        // 5. the summary names the keys, never their values
        assert!(log.contains("LLM_API_KEY"), "{log}");
        assert!(log.contains("skillgen` to start"), "{log}");
    }

    #[test]
    fn skipping_the_optional_tools_writes_nothing_for_them() {
        let h = Harness::new(true, llmapi_script("FAKE-OPTIONAL-0123", "n"));
        assert_eq!(h.run(), 0, "{}", h.log());
        let creds = h.read("credentials");
        for name in ["TAVILY_API_KEY", "GITHUB_TOKEN"] {
            assert!(
                !creds.lines().any(|l| l.starts_with(&format!("{name}="))),
                "{name} was written after being skipped: {creds}"
            );
        }
        assert!(h.log().contains("Skipped"), "{}", h.log());
    }

    #[test]
    fn an_existing_key_is_kept_or_replaced() {
        // keep: Enter at the "already set" question leaves the file alone
        let h = Harness::new(
            true,
            vec![
                Step::Line("llmapi"),
                Step::Line(""),
                Step::Hidden(String::new()),
                Step::Hidden(String::new()),
                Step::Line(""),
                Step::Line(""),
                Step::Line("n"),
            ],
        );
        h.preconfigure("LLM_API_KEY=EXISTING-KEY-abcd\n");
        assert_eq!(h.run(), 0, "{}", h.log());
        let log = h.log();
        assert!(
            log.contains("already set (17 characters, from user credentials file)"),
            "{log}"
        );
        assert!(log.contains("Kept the existing value"), "{log}");
        assert!(h.read("credentials").contains("EXISTING-KEY-abcd"));

        // replace: "n" then a hidden value
        let h = Harness::new(
            true,
            vec![
                Step::Line("llmapi"),
                Step::Line("n"),
                Step::Hidden(FAKE_KEY.to_string()),
                Step::Hidden(String::new()),
                Step::Hidden(String::new()),
                Step::Line(""),
                Step::Line(""),
                Step::Line("n"),
            ],
        );
        h.preconfigure("LLM_API_KEY=EXISTING-KEY-abcd\n");
        assert_eq!(h.run(), 0, "{}", h.log());
        assert!(
            h.log()
                .contains("already set (17 characters, from user credentials file)"),
            "{}",
            h.log()
        );
        let creds = h.read("credentials");
        assert!(
            creds.contains(&format!("LLM_API_KEY={FAKE_KEY}")),
            "{creds}"
        );
        assert!(!creds.contains("EXISTING-KEY-abcd"), "{creds}");
        assert_eq!(creds.matches("LLM_API_KEY=").count(), 1, "{creds}");
    }

    #[test]
    fn bad_values_retry_three_times_then_stop_cleanly() {
        let h = Harness::new(
            true,
            vec![
                Step::Line("llmapi"),
                Step::Hidden("has a space".into()),
                Step::Hidden("\"quoted\"".into()),
                Step::Hidden("two\nlines".into()),
            ],
        );
        assert_eq!(h.run(), 1, "{}", h.log());
        let log = h.log();
        assert!(log.contains("must not contain whitespace"), "{log}");
        assert!(log.contains("must not contain quotes"), "{log}");
        assert!(log.contains("must not contain a line break"), "{log}");
        assert!(log.contains("Gave up after 3 attempts"), "{log}");
        // The rejected values are never repeated.
        for bad in ["has a space", "\"quoted\"", "two\nlines"] {
            assert!(!log.contains(bad), "repeated a rejected value: {log}");
        }
        assert!(
            !h.read("credentials")
                .lines()
                .any(|l| l.starts_with("LLM_API_KEY=") && l != "LLM_API_KEY="),
            "{}",
            h.read("credentials")
        );
    }

    #[test]
    fn cancelling_keeps_earlier_steps_and_never_writes_a_partial_one() {
        let h = Harness::new(
            true,
            vec![
                Step::Line("llmapi"),
                Step::Hidden("FAKE-CANCEL-0123".into()),
                Step::Cancel,
            ],
        );
        assert_eq!(h.run(), 130, "{}", h.log());
        assert!(h.log().contains("cancelled"), "{}", h.log());
        // The AI key of step 3 was saved; nothing from the cancelled step was.
        assert!(h.read("credentials").contains("FAKE-CANCEL-0123"));
        assert!(!h.read("credentials").contains("TAVILY_API_KEY=FAKE"));
        // config.toml was never rewritten, so no provider line is active yet.
        assert_eq!(h.read("config.toml"), CONFIG_TEMPLATE);
        assert!(
            !h.read("config.toml")
                .lines()
                .any(|l| l.trim_start().starts_with("provider =")),
            "{}",
            h.read("config.toml")
        );
    }

    #[test]
    fn claude_cli_needs_no_key_and_writes_only_the_provider() {
        let h = Harness::new(
            true,
            vec![
                Step::Line("claude-cli"),
                Step::Line("n"),
                Step::Hidden(String::new()),
                Step::Hidden(String::new()),
                Step::Line(""),
                Step::Line("n"),
            ],
        );
        h.install("claude");
        assert_eq!(h.run(), 0, "{}", h.log());
        let log = h.log();
        assert!(log.contains(CLAUDE_NOTICE), "{log}");
        assert!(log.contains("`claude` is installed"), "{log}");
        // No key prompt at all: the credentials file is untouched.
        assert_eq!(h.read("credentials"), CREDENTIALS_TEMPLATE);
        let config = h.read("config.toml");
        let active: Vec<&str> = config
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .collect();
        assert_eq!(active, vec!["provider = \"claude-cli\""], "{config}");
    }

    #[test]
    fn a_missing_vendor_binary_asks_for_another_provider() {
        let h = Harness::new(
            true,
            vec![
                Step::Line("claude-cli"),
                Step::Line("llmapi"),
                Step::Hidden(FAKE_KEY.to_string()),
                Step::Hidden(String::new()),
                Step::Hidden(String::new()),
                Step::Line(""),
                Step::Line(""),
                Step::Line("n"),
            ],
        );
        assert_eq!(h.run(), 0, "{}", h.log());
        let log = h.log();
        assert!(log.contains("was not found on PATH"), "{log}");
        assert!(log.contains("https://code.claude.com"), "{log}");
        assert!(!log.contains(FAKE_KEY), "the secret leaked: {log}");
        assert!(
            h.read("credentials")
                .contains(&format!("LLM_API_KEY={FAKE_KEY}")),
            "{}",
            h.read("credentials")
        );
    }

    #[test]
    fn the_login_probe_runs_only_after_the_user_agrees() {
        let h = Harness::new(
            true,
            vec![
                Step::Line("claude-cli"),
                Step::Line("y"),
                Step::Hidden(String::new()),
                Step::Hidden(String::new()),
                Step::Line(""),
                Step::Line("n"),
            ],
        );
        h.install("claude");
        assert_eq!(h.run(), 0, "{}", h.log());
        let runs = h.runner.runs.borrow();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].program, "claude");
        assert_eq!(runs[0].args, vec!["auth", "status"]);
        assert!(
            h.log().contains("`claude` reports a logged-in session"),
            "{}",
            h.log()
        );
    }

    #[test]
    fn openai_compatible_validates_the_base_url() {
        let h = Harness::new(
            true,
            vec![
                Step::Line("openai-compatible"),
                Step::Line("ftp://nope"),
                Step::Line("not a url"),
                Step::Line("https://example.test/v1"),
                Step::Hidden(FAKE_KEY.to_string()),
                Step::Hidden(String::new()),
                Step::Hidden(String::new()),
                Step::Line(""),
                Step::Line(""),
                Step::Line("n"),
            ],
        );
        assert_eq!(h.run(), 0, "{}", h.log());
        let log = h.log();
        assert!(log.contains("must start with http:// or https://"), "{log}");
        assert!(
            h.read("config.toml")
                .contains("base_url = \"https://example.test/v1\""),
            "{}",
            h.read("config.toml")
        );
    }

    #[test]
    fn the_tavily_credit_warning_appears_only_with_a_tavily_key() {
        // No Tavily key: no credit warning, but the live output is printed.
        let live = vec![check::LiveResult {
            service: "LLM API",
            outcome: check::Live::Ok,
        }];
        let h = Harness::new(true, llmapi_script("FAKE-NOTAVILY-0123", "y")).with_live(live);
        assert_eq!(h.run(), 0, "{}", h.log());
        let log = h.log();
        assert!(!log.contains(check::TAVILY_NOTICE), "{log}");
        assert!(log.contains("LLM API: OK (key accepted)"), "{log}");
        assert_eq!(*h.live_calls.borrow(), 1);

        // With a Tavily key: the credit warning comes first.
        let live = vec![
            check::LiveResult {
                service: "LLM API",
                outcome: check::Live::Ok,
            },
            check::LiveResult {
                service: "Tavily",
                outcome: check::Live::Status(401),
            },
        ];
        let h = Harness::new(
            true,
            vec![
                Step::Line("llmapi"),
                Step::Hidden("FAKE-AI-KEY-0123".into()),
                Step::Hidden("tvly-FAKE-0123".into()),
                Step::Hidden(String::new()),
                Step::Line(""),
                Step::Line(""),
                Step::Line("y"),
            ],
        )
        .with_live(live);
        assert_eq!(h.run(), 0, "{}", h.log());
        let log = h.log();
        let notice = log.find(check::TAVILY_NOTICE).expect("the credit notice");
        assert!(notice < log.find("Tavily: HTTP 401").unwrap(), "{log}");
        assert!(log.contains("LLM API: OK (key accepted)"), "{log}");
        assert!(!log.contains("tvly-FAKE-0123"), "{log}");
    }

    // ---- shared texts and the config writer ----

    #[test]
    fn the_cli_notices_are_the_ones_check_prints() {
        for (name, notice) in [("claude-cli", CLAUDE_NOTICE), ("codex-cli", CODEX_NOTICE)] {
            let vars = [("SKILLGEN_PROVIDER", name)];
            let lookup = |k: &str| {
                vars.iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            };
            let env = check::Env {
                shell: &lookup,
                dotenv: &lookup,
                all: &lookup,
            };
            let report = check::build_report(&env, check::Files::default());
            assert_eq!(report.provider.known, Provider::parse(name).ok());
            let text = check::render(&report);
            assert!(text.contains(notice), "{name}: {text}");
        }
    }

    #[test]
    fn merge_config_keeps_other_settings_and_stays_valid() {
        let existing = "# keep me\nlicense = \"MIT\"\n";
        let text = merge_config(
            existing,
            &[
                ("provider", "llmapi".to_string()),
                ("out_dir", "/tmp/out".to_string()),
            ],
        );
        assert!(text.contains("# keep me"), "{text}");
        let cfg = crate::FileConfig::parse(&text).unwrap();
        assert_eq!(cfg.license.as_deref(), Some("MIT"));
        assert_eq!(cfg.provider.as_deref(), Some("llmapi"));
        assert_eq!(cfg.out_dir.as_deref(), Some("/tmp/out"));
        // Replacing an active key keeps exactly one line for it.
        let text = merge_config(&text, &[("provider", "codex-cli".to_string())]);
        assert_eq!(text.matches("provider =").count(), 1, "{text}");
        assert_eq!(
            crate::FileConfig::parse(&text).unwrap().provider.as_deref(),
            Some("codex-cli")
        );
        // A comment that mentions the key is not the key.
        let text = merge_config(
            "# provider = \"x\"\n",
            &[("provider", "llmapi".to_string())],
        );
        assert_eq!(
            crate::FileConfig::parse(&text).unwrap().provider.as_deref(),
            Some("llmapi")
        );
        // The template the wizard starts from still parses with the new lines appended.
        let text = merge_config(CONFIG_TEMPLATE, &[("provider", "llmapi".to_string())]);
        assert!(crate::FileConfig::parse(&text).is_ok(), "{text}");
        let _ = Path::new("unused");
    }
}
