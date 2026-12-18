//! `skillgen setup` (S17): an interactive terminal wizard that explains in plain language why each
//! tool and key is used, asks for the values with hidden input (nothing is echoed, not even a
//! single asterisk), validates them with the same rules the web API uses, saves them through the
//! atomic private writers of [`crate::userconfig`] and offers to verify them with the live checks
//! of [`crate::check`].
//!
//! Every side effect is injected: the [`Terminal`], the environment and the live checks. The whole
//! flow therefore runs in tests without a terminal and without a network call. A secret value
//! lives only in one local `String` for
//! the few lines that validate and save it: it is never printed, never echoed, and never part of a
//! summary, an error message or a panic text.
use crate::check;
use ratatui::crossterm;
use skillgen_llm::Provider;
use std::io::Write as _;

/// Printed (on stderr) when stdin or stdout is not a terminal; nothing is read or written.
pub const NON_INTERACTIVE: &str = "skillgen setup needs an interactive terminal; use `skillgen init` and edit the credentials file, or export the variables";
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

/// Presentation info: whether to use colors and the width of the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decor {
    pub color: bool,
    pub width: usize,
}

impl Decor {
    /// Plain fallback: no ANSI codes, 80 columns.
    pub fn plain() -> Self {
        Self {
            color: false,
            width: 80,
        }
    }

    /// Detect the real terminal: colors only on a TTY without `NO_COLOR` (or TERM=dumb), width
    /// from crossterm clamped to 40..100 with an 80-column fallback.
    pub fn detect() -> Self {
        use std::io::IsTerminal;
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let dumb = std::env::var("TERM").map(|t| t == "dumb").unwrap_or(false);
        let color = std::io::stdout().is_terminal() && !no_color && !dumb;
        let width = crossterm::terminal::size()
            .map(|(w, _)| (w as usize).clamp(40, 100))
            .unwrap_or(80);
        Self { color, width }
    }

    fn paint(&self, text: &str, style: &str) -> String {
        if self.color {
            format!("\x1b[{style}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    pub fn heading(&self, text: &str) -> String {
        self.paint(text, "1;36")
    }

    pub fn prompt(&self, text: &str) -> String {
        self.paint(text, "1;32")
    }

    pub fn green(&self, text: &str) -> String {
        self.paint(text, "32")
    }

    pub fn yellow(&self, text: &str) -> String {
        self.paint(text, "33")
    }

    pub fn red(&self, text: &str) -> String {
        self.paint(text, "31")
    }

    pub fn dim(&self, text: &str) -> String {
        self.paint(text, "2")
    }

    pub fn rule(&self) -> String {
        self.dim(&"─".repeat(self.width))
    }

    fn badge(&self, step: &str) -> String {
        if self.color {
            self.paint(&format!(" {step} "), "1;30;46")
        } else {
            format!("[{step}]")
        }
    }

    /// Header line for one step: rule, `skillgen setup` with the step badge, step title, rule.
    pub fn step_header(&self, step: &str, title: &str) -> String {
        let rule = self.rule();
        format!(
            "{rule}\n {}  {}\n {}\n{rule}",
            self.heading("skillgen setup"),
            self.badge(step),
            self.heading(title)
        )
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
    /// Colors and width. Tests keep the plain default.
    fn decor(&self) -> Decor {
        Decor::plain()
    }
}

/// Everything the wizard needs from the machine, injectable so tests never touch the network or
/// the real process environment.
pub struct Machine<'a> {
    /// Sets a variable in the process environment after a credential was saved, so the live checks
    /// in the same run see it.
    pub set_env: &'a dyn Fn(&str, &str),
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

    fn decor(&self) -> Decor {
        Decor::detect()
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

/// Reads the system clipboard. Injectable so tests never touch a real clipboard.
pub trait Clipboard {
    fn read(&self) -> Option<String>;
}

/// The real clipboard, read by spawning a clipboard tool directly (never through a shell).
pub struct SystemClipboard;

impl Clipboard for SystemClipboard {
    fn read(&self) -> Option<String> {
        for (program, args) in clipboard_commands() {
            if let Some(text) = run_clipboard_command(program, &args) {
                return Some(text);
            }
        }
        None
    }
}

fn clipboard_commands() -> Vec<(&'static str, Vec<&'static str>)> {
    #[cfg(target_os = "macos")]
    {
        vec![("pbpaste", vec![])]
    }
    #[cfg(target_os = "windows")]
    {
        vec![(
            "powershell",
            vec!["-NoProfile", "-Command", "Get-Clipboard"],
        )]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        vec![
            ("wl-paste", vec!["--no-newline"]),
            ("xclip", vec!["-selection", "clipboard", "-o"]),
            ("xsel", vec!["--clipboard", "--output"]),
        ]
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        Vec::new()
    }
}

/// Spawns one clipboard tool without a shell, waits briefly and returns its stdout on exit 0.
fn run_clipboard_command(program: &str, args: &[&str]) -> Option<String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = 64 * 1024usize.saturating_sub(buf.len());
                    if room > 0 {
                        buf.extend_from_slice(&chunk[..n.min(room)]);
                    }
                }
            }
        }
        buf
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(800);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(10)),
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let bytes = reader.join().unwrap_or_default();
    if status?.success() {
        String::from_utf8(bytes).ok()
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyAction {
    Continue,
    Submit,
    Cancel,
}

struct KeyOutcome {
    action: KeyAction,
    output: String,
}

/// Applies one key press to `buf`, returning what to write to the screen (nothing when `echo` is
/// false, except for the clipboard hint and the newline on submit/cancel).
fn handle_key(
    buf: &mut String,
    code: crossterm::event::KeyCode,
    modifiers: crossterm::event::KeyModifiers,
    echo: bool,
    clipboard: &dyn Clipboard,
) -> KeyOutcome {
    use crossterm::event::{KeyCode, KeyModifiers};
    match code {
        KeyCode::Enter => KeyOutcome {
            action: KeyAction::Submit,
            output: "\r\n".to_string(),
        },
        KeyCode::Esc => KeyOutcome {
            action: KeyAction::Cancel,
            output: "\r\n".to_string(),
        },
        KeyCode::Char(c) if modifiers.contains(KeyModifiers::CONTROL) => match c.to_ascii_lowercase()
        {
            'c' => KeyOutcome {
                action: KeyAction::Cancel,
                output: "\r\n".to_string(),
            },
            'v' => match clipboard.read() {
                Some(raw) => {
                    let cleaned: String = raw.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
                    let cleaned = cleaned.trim();
                    if !cleaned.is_empty() {
                        buf.push_str(cleaned);
                    }
                    KeyOutcome {
                        action: KeyAction::Continue,
                        output: if echo && !cleaned.is_empty() {
                            cleaned.to_string()
                        } else {
                            String::new()
                        },
                    }
                }
                None => KeyOutcome {
                    action: KeyAction::Continue,
                    output: "\r\ncannot read the clipboard here; use Ctrl+Shift+V or right-click to paste\r\n"
                        .to_string(),
                },
            },
            'u' => {
                let count = buf.chars().count();
                buf.clear();
                KeyOutcome {
                    action: KeyAction::Continue,
                    output: if echo {
                        "\u{8} \u{8}".repeat(count)
                    } else {
                        String::new()
                    },
                }
            }
            // Other Ctrl+<letter> combinations are ignored, never inserted as text.
            _ => KeyOutcome {
                action: KeyAction::Continue,
                output: String::new(),
            },
        },
        KeyCode::Backspace => {
            let popped = buf.pop().is_some();
            KeyOutcome {
                action: KeyAction::Continue,
                output: if popped && echo {
                    "\u{8} \u{8}".to_string()
                } else {
                    String::new()
                },
            }
        }
        KeyCode::Char(c) => {
            buf.push(c);
            KeyOutcome {
                action: KeyAction::Continue,
                output: if echo { c.to_string() } else { String::new() },
            }
        }
        _ => KeyOutcome {
            action: KeyAction::Continue,
            output: String::new(),
        },
    }
}

/// One line from the keyboard. With `echo` the typed characters are shown (an ordinary question);
/// without it nothing is written at all, so a pasted secret has no fingerprint on screen: no
/// characters, no asterisks, no length.
fn read_with(prompt: &str, echo: bool) -> std::io::Result<Input> {
    read_with_clipboard(prompt, echo, &SystemClipboard)
}

fn read_with_clipboard(
    prompt: &str,
    echo: bool,
    clipboard: &dyn Clipboard,
) -> std::io::Result<Input> {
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
                let outcome = handle_key(&mut buf, key.code, key.modifiers, echo, clipboard);
                if !outcome.output.is_empty() {
                    write_stdout(&outcome.output)?;
                }
                match outcome.action {
                    KeyAction::Continue => {}
                    KeyAction::Submit => return Ok(Input::Text(buf)),
                    KeyAction::Cancel => return Ok(Input::Cancel),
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
        self.model_and_folder()?;
        self.save_config(provider)?;
        self.verify()?;
        self.summary(provider);
        Ok(())
    }

    fn decor(&self) -> Decor {
        self.term.decor()
    }

    fn header(&mut self, step: &str, title: &str) {
        let d = self.decor();
        self.term
            .print(&format!("\n{}\n\n", d.step_header(step, title)));
    }

    fn error(&mut self, message: &str) {
        let d = self.decor();
        self.term
            .print_err(&format!("{} {}\n", d.red("error:"), d.red(message)));
    }

    fn warning(&mut self, message: &str) {
        let d = self.decor();
        self.term.print(&format!("{}\n", d.yellow(message)));
    }

    // ---- step 1: welcome ----

    fn welcome(&mut self) -> Result<(), i32> {
        let creds = crate::userconfig::credentials_path(&self.dir);
        let config = crate::userconfig::config_path(&self.dir);
        self.header("step 1 of 6", "Welcome");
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
                let d = self.decor();
                for path in &outcome.created {
                    let line = format!("✓ Created {}", path.display());
                    self.term.print(&format!("{}\n", d.green(&line)));
                }
                for path in &outcome.kept {
                    let line = format!("✓ Kept {} (left unchanged)", path.display());
                    self.term.print(&format!("{}\n", d.green(&line)));
                }
                for warning in &outcome.warnings {
                    let line = format!("warning: {warning}");
                    self.term.print_err(&format!("{}\n", d.yellow(&line)));
                }
                Ok(())
            }
            Err(e) => {
                self.error(&e.to_string());
                Err(1)
            }
        }
    }

    // ---- step 2: the AI ----

    fn choose_provider(&mut self) -> Result<Provider, i32> {
        let current = self.current_provider();
        self.print_provider_menu(current);
        let provider = self.read_provider_choice(current)?;
        if provider == Provider::OpenAiCompatible {
            self.base_url = Some(self.ask_base_url()?);
        }
        Ok(provider)
    }

    fn print_provider_menu(&mut self, current: Provider) {
        self.header("step 2 of 6", "Which AI should answer?");
        self.term.print(
            "Each option is a way to reach an AI. Pick the one that matches what you already use.\n\n",
        );
        let d = self.decor();
        for (i, info) in crate::web::secrets::PROVIDERS.iter().enumerate() {
            self.term.print(&format!(
                "  {}. {} ({})\n     {}\n",
                i + 1,
                d.heading(info.label),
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
                self.error("no valid provider chosen");
                return Err(1);
            }
            let d = self.decor();
            self.term.print(&format!(
                "{}\n",
                d.yellow(&format!(
                    "That is not one of the options; type a number 1-{} or a name such as {}. Names: {}.",
                    crate::web::secrets::PROVIDERS.len(),
                    current.name(),
                    skillgen_llm::PROVIDER_NAMES.join(", ")
                ))
            ));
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
                self.error(
                    "no valid base URL; openai-compatible needs one that starts with http:// or https://",
                );
                return Err(1);
            }
            self.warning(
                "The base URL must start with http:// or https:// and have a host; try again.",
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
        let provider_label = crate::web::secrets::PROVIDERS
            .iter()
            .find(|p| p.name == provider.name())
            .map(|p| p.label)
            .unwrap_or(provider.name());
        self.header(
            "step 3 of 6",
            &format!("The API key for the AI you picked ({provider_label})"),
        );
        self.term.print(&format!("{}\n", info.purpose));
        let d = self.decor();
        let where_line = format!(
            "Where to get it: {}",
            crate::web::secrets::get_it_for(name, Some(provider))
        );
        self.term.print(&format!("{}\n", d.dim(&where_line)));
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
        self.header("step 4 of 6", "Optional tools");
        self.term
            .print("Both are optional: at the key prompt press Enter alone to skip one.\n");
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
            let d = self.decor();
            self.term.print(&format!(
                "\n{} - what it is for\n{}\n{}\n{extra}",
                d.heading(info.label),
                info.purpose,
                d.dim(&format!("Where to get it: {}", info.get_it))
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
        self.term.print(
            "Paste with Ctrl+Shift+V or right-click in most terminals; Ctrl+V also works here. Nothing you type is shown.\n",
        );
        if optional {
            self.term.print("Press Enter alone to skip.\n");
        }
        let mut tries = 0;
        loop {
            let raw = self.ask_hidden("Key (hidden): ")?;
            if raw.trim().is_empty() {
                if optional {
                    self.term.print("Skipped.\n");
                    return Ok(false);
                }
                self.warning("No key entered. Paste the key and press Enter (Esc cancels).");
            } else {
                // The same validation the web API uses; on failure only the rule is explained.
                match crate::web::secrets::validate_value(&raw) {
                    Ok(value) => {
                        let path = crate::userconfig::credentials_path(&self.dir);
                        if let Err(e) = crate::userconfig::set_credential(&path, name, Some(&value))
                        {
                            self.error(&e.to_string());
                            return Err(1);
                        }
                        (self.machine.set_env)(name, &value);
                        let d = self.decor();
                        let line =
                            format!("✓ Saved {name} to {} (mode 600, private).", path.display());
                        self.term.print(&format!("{}\n", d.green(&line)));
                        self.saved_keys.push(name);
                        return Ok(true);
                    }
                    Err(e) => self.warning(&format!(
                        "That value cannot be used: {}. Nothing was saved.",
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
                self.error(&format!(
                    "Gave up after {MAX_TRIES} attempts; {name} was not saved."
                ));
                return Err(1);
            }
            let d = self.decor();
            self.term.print(&format!(
                "{}\n",
                d.dim(&format!(
                    "Try again (attempt {} of {MAX_TRIES}).",
                    tries + 1
                ))
            ));
        }
    }

    // ---- step 5: model and skills folder ----

    fn model_and_folder(&mut self) -> Result<(), i32> {
        self.header("step 5 of 6", "Model and skills folder");
        let file = self.file_settings();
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
            self.error(&e);
            return Err(1);
        }
        if let Err(e) = crate::userconfig::write_config_atomic(&path, &text) {
            self.error(&e);
            return Err(1);
        }
        let d = self.decor();
        let line = format!(
            "✓ Saved {} (mode 600; every other setting was kept).",
            path.display()
        );
        self.term.print(&format!("{}\n", d.green(&line)));
        Ok(())
    }

    // ---- step 6: verify ----

    fn verify(&mut self) -> Result<(), i32> {
        self.header("step 6 of 6", "Verify");
        if self.key_is_set("TAVILY_API_KEY") {
            // The one check that spends something is announced before it runs.
            let d = self.decor();
            self.term
                .print(&format!("{}\n", d.yellow(check::TAVILY_NOTICE)));
        }
        let answer = self.ask_line("Test the connections now? [Y/n] ")?;
        if is_no(&answer) {
            self.term
                .print("Skipped the live test (run `skillgen check --live` later).\n");
            return Ok(());
        }
        let results = (self.machine.live)();
        for result in &results {
            let d = self.decor();
            let line = format!(
                "  {}: {}",
                result.service,
                check::live_detail(result.outcome)
            );
            if result.outcome == check::Live::Ok {
                self.term
                    .print(&format!("{}\n", d.green(&format!("✓{line}"))));
            } else {
                self.term
                    .print(&format!("{}\n", d.yellow(&format!("!{line}"))));
            }
        }
        Ok(())
    }

    fn summary(&mut self, provider: Provider) {
        let config = crate::userconfig::config_path(&self.dir);
        let creds = crate::userconfig::credentials_path(&self.dir);
        let d = self.decor();
        self.term
            .print(&format!("\n{}\n", d.heading("Done. Saved:")));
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
        self.term
            .print("\nPrefer a window? `skillgen serve` opens the same setup in your browser.\n");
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
        let prompt = self.decor().prompt(prompt);
        match self.term.read_line(&prompt) {
            Ok(Input::Text(text)) => Ok(text),
            Ok(Input::Cancel) => Err(self.cancelled()),
            Err(e) => Err(self.read_error(&e)),
        }
    }

    fn ask_hidden(&mut self, prompt: &str) -> Result<String, i32> {
        let prompt = self.decor().prompt(prompt);
        match self.term.read_hidden(&prompt) {
            Ok(Input::Text(text)) => Ok(text),
            Ok(Input::Cancel) => Err(self.cancelled()),
            Err(e) => Err(self.read_error(&e)),
        }
    }

    fn cancelled(&mut self) -> i32 {
        let d = self.decor();
        self.term.print(&format!(
            "\n\n{}\n",
            d.yellow("cancelled; nothing from this step was saved.")
        ));
        130
    }

    fn read_error(&mut self, e: &std::io::Error) -> i32 {
        let d = self.decor();
        let line = format!("error: cannot read from the terminal: {e}");
        self.term.print_err(&format!("\n{}\n", d.red(&line)));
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
        };
        let report = check::build_report(&live_env, files);
        check::run_live(&report, &get, &check::Endpoints::default())
    };
    let machine = Machine {
        set_env: &set_env,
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
    use crate::userconfig::CONFIG_TEMPLATE;
    use crate::web::secrets;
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

    struct Harness {
        _temp: tempfile::TempDir,
        dir: PathBuf,
        vars: RefCell<HashMap<String, String>>,
        /// Values that came from the credentials file (a lower lookup stage than the shell).
        creds: RefCell<HashMap<String, String>>,
        term: RefCell<FakeTerminal>,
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
                live_calls: RefCell::new(0),
                live_results: Vec::new(),
            }
        }

        fn with_live(mut self, results: Vec<check::LiveResult>) -> Self {
            self.live_results = results;
            self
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
            let machine = Machine {
                set_env: &setter,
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
        assert!(
            log.contains("Prefer a window? `skillgen serve` opens the same setup in your browser."),
            "{log}"
        );

        // 6. the polished, concrete texts and the hidden-input guidance
        assert!(
            log.contains("The API key for the AI you picked (LLM API gateway)"),
            "{log}"
        );
        assert!(
            log.contains("skillgen sends the text of a skill to that AI when it writes or revises one; the key stays only in your private credentials file"),
            "{log}"
        );
        assert!(
            log.contains("Sign in at llmapi.ai, open the API keys page and copy your key (it looks like sk-...)."),
            "{log}"
        );
        assert!(
            log.contains("Paste with Ctrl+Shift+V or right-click in most terminals; Ctrl+V also works here. Nothing you type is shown."),
            "{log}"
        );
        assert!(log.contains("Key (hidden): "), "{log}");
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
    fn provider_menu_lists_only_the_three_api_options() {
        let h = Harness::new(true, llmapi_script("FAKE-KEY-0123456789", "n"));
        assert_eq!(h.run(), 0, "{}", h.log());
        let log = h.log();
        for name in ["llmapi", "openai-compatible", "opencode-go"] {
            assert!(log.contains(name), "missing {name}: {log}");
        }
        for removed in ["claude-cli", "codex-cli", "Claude Code", "Codex CLI"] {
            assert!(!log.contains(removed), "still mentions {removed}: {log}");
        }
    }

    #[test]
    fn removed_provider_name_is_rejected_when_chosen() {
        let h = Harness::new(
            true,
            vec![
                Step::Line("claude-cli"),
                Step::Line("claude-cli"),
                Step::Line("claude-cli"),
            ],
        );
        assert_eq!(h.run(), 1, "{}", h.log());
        let log = h.log();
        assert!(log.contains("That is not one of the options"), "{log}");
        for name in ["llmapi", "openai-compatible", "opencode-go"] {
            assert!(log.contains(name), "{log}");
        }
    }

    #[test]
    fn empty_required_key_retry_uses_the_new_message() {
        let h = Harness::new(
            true,
            vec![
                Step::Line("llmapi"),
                Step::Hidden(String::new()),
                Step::Hidden(String::new()),
                Step::Hidden(String::new()),
            ],
        );
        assert_eq!(h.run(), 1, "{}", h.log());
        assert!(
            h.log()
                .contains("No key entered. Paste the key and press Enter (Esc cancels)."),
            "{}",
            h.log()
        );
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
        assert!(
            log.contains("Use the API key your own OpenAI-compatible server expects."),
            "{log}"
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
        let text = merge_config(&text, &[("provider", "opencode-go".to_string())]);
        assert_eq!(text.matches("provider =").count(), 1, "{text}");
        assert_eq!(
            crate::FileConfig::parse(&text).unwrap().provider.as_deref(),
            Some("opencode-go")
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
