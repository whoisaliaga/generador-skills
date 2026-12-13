use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use skillgen_core::Skill;
use skillgen_export::{export, ExportError};
use skillgen_llm::{chat, Config, Usage};
use skillgen_tui::{build_prompt, load_env_file, parse_reply, FileConfig, Form, Prefs, DEFAULT_OUT_DIR};
use std::path::Path;

enum Screen {
    Form,
    Preview { skill: Skill, prefs: Prefs, usage: Option<Usage>, scroll: u16 },
}

struct App {
    screen: Screen,
    form: Form,
    file: FileConfig,
    status: String,
}

fn generate(prefs: &Prefs, file: &FileConfig) -> Result<(Skill, Option<Usage>), String> {
    let cfg = Config::from_lookup(|k| file.lookup(k, |k| std::env::var(k).ok())).map_err(|e| e.to_string())?;
    let (system, user) = build_prompt(prefs);
    let reply = chat(&cfg, &system, &user).map_err(|e| e.to_string())?;
    let skill = parse_reply(&prefs.name, &reply.content)?;
    Ok((skill, reply.usage))
}

fn draw(f: &mut Frame, app: &App) {
    let [main, status, help] =
        Layout::vertical([Constraint::Min(3), Constraint::Length(1), Constraint::Length(1)]).areas(f.area());
    match &app.screen {
        Screen::Form => {
            let rows = Layout::vertical(vec![Constraint::Length(3); app.form.fields.len()]).split(main);
            for (i, field) in app.form.fields.iter().enumerate() {
                let focused = i == app.form.focus;
                let style = if focused { Style::new().fg(Color::Cyan) } else { Style::new() };
                let cursor = if focused { "█" } else { "" };
                let p = Paragraph::new(format!("{}{}", field.value, cursor))
                    .block(Block::default().borders(Borders::ALL).title(field.label).border_style(style));
                f.render_widget(p, rows[i]);
            }
            f.render_widget(Paragraph::new("Tab/↑↓ move · Enter generate · Esc quit").style(Style::new().add_modifier(Modifier::DIM)), help);
        }
        Screen::Preview { skill, usage, scroll, .. } => {
            let tokens = usage.as_ref().map_or(String::new(), |u| format!(" · {} tokens", u.total_tokens));
            let p = Paragraph::new(skill.render())
                .wrap(Wrap { trim: false })
                .scroll((*scroll, 0))
                .block(Block::default().borders(Borders::ALL).title(format!("Preview: {}{}", skill.name, tokens)));
            f.render_widget(p, main);
            f.render_widget(Paragraph::new("↑↓ scroll · s save · o overwrite · Esc back · q quit").style(Style::new().add_modifier(Modifier::DIM)), help);
        }
    }
    f.render_widget(Paragraph::new(app.status.as_str()).style(Style::new().fg(Color::Yellow)), status);
}

fn run(terminal: &mut DefaultTerminal, file: FileConfig) -> std::io::Result<()> {
    let out_dir = std::env::var("SKILLGEN_OUT_DIR").ok().or(file.out_dir.clone()).unwrap_or_else(|| DEFAULT_OUT_DIR.to_string());
    let mut app = App { screen: Screen::Form, form: Form::with_out_dir(&out_dir), file, status: String::new() };
    loop {
        terminal.draw(|f| draw(f, &app))?;
        let Event::Key(key) = event::read()? else { continue };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Ok(());
        }
        match &mut app.screen {
            Screen::Form => match key.code {
                KeyCode::Esc => return Ok(()),
                KeyCode::Tab | KeyCode::Down => app.form.next(),
                KeyCode::BackTab | KeyCode::Up => app.form.prev(),
                KeyCode::Backspace => app.form.backspace(),
                KeyCode::Char(c) => app.form.type_char(c),
                KeyCode::Enter => match app.form.prefs() {
                    Err(e) => app.status = e,
                    Ok(prefs) => {
                        app.status = "Generating…".into();
                        terminal.draw(|f| draw(f, &app))?;
                        match generate(&prefs, &app.file) {
                            Ok((skill, usage)) => {
                                app.status.clear();
                                app.screen = Screen::Preview { skill, prefs, usage, scroll: 0 };
                            }
                            Err(e) => app.status = e,
                        }
                    }
                },
                _ => {}
            },
            Screen::Preview { skill, prefs, scroll, .. } => match key.code {
                KeyCode::Char('q') => return Ok(()),
                KeyCode::Esc => {
                    app.status.clear();
                    app.screen = Screen::Form;
                }
                KeyCode::Down => *scroll = scroll.saturating_add(1),
                KeyCode::Up => *scroll = scroll.saturating_sub(1),
                KeyCode::Char(c @ ('s' | 'o')) => {
                    app.status = match export(skill, Path::new(&prefs.out_dir), c == 'o') {
                        Ok(p) => format!("Saved {}", p.display()),
                        Err(ExportError::AlreadyExists(p)) => format!("{} exists; press o to overwrite", p.display()),
                        Err(e) => e.to_string(),
                    };
                }
                _ => {}
            },
        }
    }
}

fn main() -> std::io::Result<()> {
    if let Err(e) = load_env_file(std::path::Path::new(concat!(".", "env"))) {
        eprintln!("{e}");
        std::process::exit(2);
    }
    let file = match FileConfig::load(std::path::Path::new("skillgen.toml")) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, file);
    ratatui::restore();
    result
}
