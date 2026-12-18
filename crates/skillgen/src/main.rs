use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Wrap};
use ratatui::{DefaultTerminal, Frame};
use skillgen_core::{estimate_tokens, Skill};
use skillgen_export::ExportError;
use skillgen_llm::{chat, Config, Usage};
use skillgen_research::{CratesIo, EndOfLife, GitHubReleases, Npm, PyPi, Source, WebSearch};
use skillgen_tui::check;
use skillgen_tui::guided::{self, Effect as GuidedEffect, GuidedFlow, Screen as GuidedScreen};
use skillgen_tui::stale_cmd::{self, Deps, RealNotifier};
use skillgen_tui::update::{
    entry_row, item_row, start_choice, topic_block, topics_for, topics_line, web_search_from_env,
    Effect, Key, Screen as UpdateScreen, StartChoice, Topics, UpdateFlow,
};
use skillgen_tui::userconfig::{self, load_env_chain};
use skillgen_tui::{
    generate_skill, load_env_file, save_created, saved_status, CreatePreview, FileConfig, Form,
    Prefs, PreviewAction,
};
use skillgen_update::patch::DiffLine;
use skillgen_update::{run_update_with_web, UpdateItem};
use std::path::{Path, PathBuf};

enum Screen {
    Start,
    Guided(GuidedFlow),
    Update(UpdateFlow),
    Form,
    Preview {
        preview: Box<CreatePreview>,
        prefs: Prefs,
        usage: Option<Usage>,
        scroll: u16,
    },
}

struct App {
    screen: Screen,
    form: Form,
    file: FileConfig,
    status: String,
    out_dir: String,
    cache_dir: PathBuf,
}

fn generate(prefs: &Prefs, file: &FileConfig) -> Result<(Skill, Option<Usage>), String> {
    let cfg = Config::from_lookup(|k| file.lookup(k, |k| std::env::var(k).ok()))
        .map_err(|e| e.to_string())?;
    let mut usage = None;
    let (skill, shortened) = generate_skill(prefs, |system, user| {
        let reply = chat(&cfg, system, user).map_err(|e| e.to_string())?;
        usage = reply.usage;
        Ok(reply.content)
    })?;
    if shortened.is_some() {
        eprintln!(
            "note: the first reply was over the token budget; asked once for a shorter version"
        );
    }
    Ok((skill, usage))
}

fn analyze(skill: &Skill, file: &FileConfig) -> Result<Vec<UpdateItem>, String> {
    let cfg = Config::from_lookup(|k| file.lookup(k, |k| std::env::var(k).ok()))
        .map_err(|e| e.to_string())?;
    let ask = |system: &str, user: &str| {
        chat(&cfg, system, user)
            .map(|r| r.content)
            .map_err(|e| e.to_string())
    };
    let token = std::env::var("GITHUB_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty());
    let sources: Vec<Box<dyn Source>> = vec![
        Box::new(CratesIo::new()),
        Box::new(Npm::new()),
        Box::new(PyPi::new()),
        Box::new(EndOfLife::new()),
        Box::new(GitHubReleases::new(token)),
    ];
    // TAVILY_API_KEY (shell wins over the dotenv file, which is already loaded) enables the web
    // fallback; without it the run is registry-only, exactly as before.
    let web = web_search_from_env(|k| std::env::var(k).ok());
    run_update_with_web(
        skill,
        ask,
        &sources,
        web.as_ref().map(|t| t as &dyn WebSearch),
    )
}

/// LLM call with the config resolved lazily, so a missing key only fails when the LLM is needed.
fn llm_ask(file: &FileConfig) -> impl Fn(&str, &str) -> Result<String, String> + '_ {
    move |system: &str, user: &str| {
        let cfg = Config::from_lookup(|k| file.lookup(k, |k| std::env::var(k).ok()))
            .map_err(|e| e.to_string())?;
        chat(&cfg, system, user)
            .map(|r| r.content)
            .map_err(|e| e.to_string())
    }
}

/// Missing market topics for the review screen: Tavily (built as in update mode) is the only source.
fn topics(skill: &Skill, file: &FileConfig) -> Topics {
    let web = web_search_from_env(|k| std::env::var(k).ok());
    topics_for(
        skill,
        web.as_ref().map(|t| t as &dyn WebSearch),
        llm_ask(file),
    )
}

fn to_key(code: KeyCode) -> Key {
    match code {
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => Key::BackTab,
        KeyCode::Backspace => Key::Backspace,
        _ => Key::Other,
    }
}

fn hint(f: &mut Frame, area: ratatui::layout::Rect, text: &str) {
    f.render_widget(
        Paragraph::new(text.to_string()).style(Style::new().add_modifier(Modifier::DIM)),
        area,
    );
}

fn draw_list(
    f: &mut Frame,
    area: ratatui::layout::Rect,
    title: String,
    rows: Vec<ListItem>,
    selected: usize,
) {
    let list = List::new(rows)
        .block(Block::default().borders(Borders::ALL).title(title))
        .highlight_style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD))
        .highlight_symbol("> ");
    let mut state = ListState::default().with_selected(Some(selected));
    f.render_stateful_widget(list, area, &mut state);
}

fn draw_update(
    f: &mut Frame,
    flow: &UpdateFlow,
    main: ratatui::layout::Rect,
    help: ratatui::layout::Rect,
) {
    match &flow.screen {
        UpdateScreen::Pick { entries, selected } => {
            let rows = entries
                .iter()
                .map(|e| {
                    let style = if e.loaded.is_err() {
                        Style::new().fg(Color::Red)
                    } else {
                        Style::new()
                    };
                    ListItem::new(entry_row(e)).style(style)
                })
                .collect();
            draw_list(
                f,
                main,
                format!("Update a skill in {}", flow.out_dir.display()),
                rows,
                *selected,
            );
            hint(f, help, "↑↓ choose · Enter analyze · Esc back");
        }
        UpdateScreen::Review(s) => {
            let rows = s
                .items
                .iter()
                .map(|i| {
                    let style = if i.change.is_some() {
                        Style::new()
                    } else {
                        Style::new().add_modifier(Modifier::DIM)
                    };
                    ListItem::new(item_row(i)).style(style)
                })
                .collect();
            let [topics_area, list_area] =
                Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(main);
            f.render_widget(
                Paragraph::new(topics_line(&s.topics)).style(Style::new().fg(Color::Magenta)),
                topics_area,
            );
            draw_list(
                f,
                list_area,
                format!("Review: {} ({} claims)", s.skill.name, s.items.len()),
                rows,
                s.selected,
            );
            hint(
                f,
                help,
                "↑↓ move · Space accept/reject · d/Enter diff · t topics · Esc back",
            );
        }
        UpdateScreen::Topics { session, scroll } => {
            let text = match &session.topics {
                Topics::Found(v) => v.iter().map(topic_block).collect::<Vec<_>>().join("\n\n"),
                other => topics_line(other),
            };
            let p = Paragraph::new(text)
                .wrap(Wrap { trim: false })
                .scroll((*scroll, 0))
                .block(Block::default().borders(Borders::ALL).title(format!(
                    "Topics: {} (report only, never written)",
                    session.skill.name
                )));
            f.render_widget(p, main);
            hint(f, help, "↑↓ scroll · Esc back");
        }
        UpdateScreen::Diff {
            session,
            diff,
            scroll,
            ..
        } => {
            let lines: Vec<Line> = diff
                .iter()
                .map(|d| match d {
                    DiffLine::Same(l) => Line::from(format!("  {l}")),
                    DiffLine::Removed(l) => {
                        Line::from(Span::styled(format!("- {l}"), Style::new().fg(Color::Red)))
                    }
                    DiffLine::Added(l) => Line::from(Span::styled(
                        format!("+ {l}"),
                        Style::new().fg(Color::Green),
                    )),
                })
                .collect();
            let p = Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .scroll((*scroll, 0))
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(format!("Diff: {}", session.path.display())),
                );
            f.render_widget(p, main);
            hint(
                f,
                help,
                "↑↓ scroll · y write file · Esc back (nothing written)",
            );
        }
    }
}

fn draw_form_fields(f: &mut Frame, form: &Form, area: ratatui::layout::Rect) {
    let rows = Layout::vertical(vec![Constraint::Length(3); form.fields.len()]).split(area);
    for (i, field) in form.fields.iter().enumerate() {
        let focused = i == form.focus;
        let style = if focused {
            Style::new().fg(Color::Cyan)
        } else {
            Style::new()
        };
        let cursor = if focused { "█" } else { "" };
        let p = Paragraph::new(format!("{}{}", field.value, cursor)).block(
            Block::default()
                .borders(Borders::ALL)
                .title(field.label)
                .border_style(style),
        );
        f.render_widget(p, rows[i]);
    }
}

fn draw(f: &mut Frame, app: &App) {
    let [main, status, help] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(f.area());
    let mut status_text = app.status.as_str();
    match &app.screen {
        Screen::Start => {
            let mut lines = vec![
                Line::from("skillgen"),
                Line::from(""),
                Line::from("  c  create a new skill"),
                Line::from("  g  guided create (the AI interviews you)"),
                Line::from("  u  update an existing skill"),
                Line::from("  q  quit"),
            ];
            if let Some(banner) = stale_cmd::banner_for(Path::new(&app.out_dir), &app.cache_dir) {
                lines.push(Line::from(""));
                let style = if banner == stale_cmd::BANNER_TIP {
                    Style::new().add_modifier(Modifier::DIM)
                } else {
                    Style::new().fg(Color::Yellow)
                };
                lines.push(Line::from(Span::styled(banner, style)));
            }
            f.render_widget(
                Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title("Start")),
                main,
            );
            hint(f, help, "c create · g guided · u update · Esc/q quit");
        }
        Screen::Guided(flow) => {
            status_text = flow.status.as_str();
            match &flow.screen {
                GuidedScreen::Idea { input } => {
                    let p = Paragraph::new(format!("{input}█"))
                        .wrap(Wrap { trim: false })
                        .block(
                            Block::default()
                                .borders(Borders::ALL)
                                .title("Guided create: your rough idea"),
                        );
                    f.render_widget(p, main);
                    hint(f, help, "Type a rough idea · Enter continue · Esc back");
                }
                GuidedScreen::Asking => {
                    let p = Paragraph::new(guided::ASKING).block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title("Guided create"),
                    );
                    f.render_widget(p, main);
                    hint(f, help, "Asking the AI…");
                }
                GuidedScreen::Interview { index, input } => {
                    let mut lines: Vec<Line> = Vec::new();
                    let total = flow.interview.questions.len();
                    if let Some(q) = flow.interview.questions.get(*index) {
                        lines.push(Line::from(Span::styled(
                            format!("{}/{}  {}", index + 1, total, q.question),
                            Style::new().add_modifier(Modifier::BOLD),
                        )));
                        if !q.why.is_empty() {
                            lines.push(Line::from(Span::styled(
                                format!("why: {}", q.why),
                                Style::new().add_modifier(Modifier::DIM),
                            )));
                        }
                        for (n, suggestion) in q.suggestions.iter().enumerate() {
                            lines.push(Line::from(format!("  {}. {}", n + 1, suggestion)));
                        }
                        lines.push(Line::from(""));
                        lines.push(Line::from(format!("> {input}█")));
                    }
                    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title("Guided create: interview"),
                    );
                    f.render_widget(p, main);
                    hint(
                        f,
                        help,
                        "Type an answer or number · Enter next · Tab skip · Esc back",
                    );
                }
                GuidedScreen::Building => {
                    let p = Paragraph::new(guided::BUILDING).block(
                        Block::default()
                            .borders(Borders::ALL)
                            .title("Guided create"),
                    );
                    f.render_widget(p, main);
                    hint(f, help, "Building the proposal…");
                }
                GuidedScreen::Proposal { form } => {
                    let mut header: Vec<Line> = Vec::new();
                    if !flow.summary.is_empty() {
                        header.push(Line::from(Span::styled(
                            format!("AI summary: {}", flow.summary),
                            Style::new().fg(Color::Cyan),
                        )));
                    }
                    if !flow.triggers.is_empty() {
                        header.push(Line::from(format!(
                            "Triggers: {}",
                            flow.triggers.join(", ")
                        )));
                    }
                    let body_area = if header.is_empty() {
                        main
                    } else {
                        let [head_area, body] = Layout::vertical([
                            Constraint::Length(header.len() as u16),
                            Constraint::Min(3),
                        ])
                        .areas(main);
                        f.render_widget(
                            Paragraph::new(header).wrap(Wrap { trim: false }),
                            head_area,
                        );
                        body
                    };
                    draw_form_fields(f, form, body_area);
                    hint(f, help, "Tab/↑↓ move · Enter generate · Esc back");
                }
            }
        }
        Screen::Update(flow) => {
            draw_update(f, flow, main, help);
            status_text = flow.status.as_str();
        }
        Screen::Form => {
            draw_form_fields(f, &app.form, main);
            f.render_widget(
                Paragraph::new("Tab/↑↓ move · Enter generate · Esc quit")
                    .style(Style::new().add_modifier(Modifier::DIM)),
                help,
            );
        }
        Screen::Preview {
            preview,
            usage,
            scroll,
            ..
        } => {
            let tokens = usage.as_ref().map_or(String::new(), |u| {
                format!(" · {} tokens used", u.total_tokens)
            });
            let mut lint_lines: Vec<Line> = vec![Line::from(Span::styled(
                preview.summary(),
                Style::new().fg(if preview.errors() > 0 {
                    Color::Red
                } else if preview.warnings() > 0 {
                    Color::Yellow
                } else {
                    Color::Green
                }),
            ))];
            lint_lines.extend(
                preview
                    .finding_lines(3)
                    .into_iter()
                    .map(|l| Line::from(format!("  {l}"))),
            );
            if preview.findings.len() > 3 {
                lint_lines.push(Line::from(format!(
                    "  … {} more (run `skillgen lint` on the saved file)",
                    preview.findings.len() - 3
                )));
            }
            if preview.errors() > 0 {
                lint_lines.push(Line::from(Span::styled(
                    "  Lint errors: saving needs a second confirmation (s/o, then y)",
                    Style::new().fg(Color::Red),
                )));
            }
            let [lint_area, text_area] = Layout::vertical([
                Constraint::Length(lint_lines.len() as u16),
                Constraint::Min(3),
            ])
            .areas(main);
            f.render_widget(Paragraph::new(lint_lines), lint_area);
            let title = format!(
                "Preview: {} · ~{} tokens (estimate){}",
                preview.skill.name,
                estimate_tokens(&preview.text),
                tokens
            );
            let p = Paragraph::new(preview.text.as_str())
                .wrap(Wrap { trim: false })
                .scroll((*scroll, 0))
                .block(Block::default().borders(Borders::ALL).title(title));
            f.render_widget(p, text_area);
            f.render_widget(
                Paragraph::new("↑↓ scroll · s save · o overwrite · Esc back · q quit")
                    .style(Style::new().add_modifier(Modifier::DIM)),
                help,
            );
        }
    }
    f.render_widget(
        Paragraph::new(status_text).style(Style::new().fg(Color::Yellow)),
        status,
    );
}

fn run(terminal: &mut DefaultTerminal, file: FileConfig) -> std::io::Result<()> {
    let out_dir = file.out_dir(|k| std::env::var(k).ok());
    let cache_dir = skillgen_tui::web::cache_dir(|k| std::env::var(k).ok())
        .unwrap_or_else(|| PathBuf::from(".cache"));
    let mut app = App {
        screen: Screen::Start,
        form: Form::with_out_dir(&out_dir),
        file,
        status: String::new(),
        out_dir: out_dir.clone(),
        cache_dir,
    };
    loop {
        terminal.draw(|f| draw(f, &app))?;
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return Ok(());
        }
        match &mut app.screen {
            Screen::Start => match start_choice(to_key(key.code)) {
                Some(StartChoice::Quit) => return Ok(()),
                Some(StartChoice::Create) => app.screen = Screen::Form,
                Some(StartChoice::Guided) => {
                    app.status.clear();
                    app.screen = Screen::Guided(GuidedFlow::open(Path::new(&out_dir)));
                }
                Some(StartChoice::Update) => {
                    app.screen = Screen::Update(UpdateFlow::open(Path::new(&out_dir)))
                }
                None => {}
            },
            Screen::Guided(flow) => {
                let effect = flow.key(to_key(key.code));
                match effect {
                    GuidedEffect::None => {}
                    GuidedEffect::Exit => {
                        app.status.clear();
                        app.screen = Screen::Start;
                    }
                    GuidedEffect::Interview => {
                        terminal.draw(|f| draw(f, &app))?;
                        let file = app.file.clone();
                        let next = {
                            let Screen::Guided(flow) = &mut app.screen else {
                                unreachable!()
                            };
                            flow.interview(llm_ask(&file))
                        };
                        if next == GuidedEffect::Propose {
                            terminal.draw(|f| draw(f, &app))?;
                            let file = app.file.clone();
                            let Screen::Guided(flow) = &mut app.screen else {
                                unreachable!()
                            };
                            flow.propose(llm_ask(&file));
                        }
                    }
                    GuidedEffect::Propose => {
                        terminal.draw(|f| draw(f, &app))?;
                        let file = app.file.clone();
                        let Screen::Guided(flow) = &mut app.screen else {
                            unreachable!()
                        };
                        flow.propose(llm_ask(&file));
                    }
                    GuidedEffect::Generate(prefs) => {
                        app.status = "Generating…".into();
                        terminal.draw(|f| draw(f, &app))?;
                        match generate(&prefs, &app.file) {
                            Ok((skill, usage)) => {
                                app.status.clear();
                                let preview = Box::new(CreatePreview::new(skill, &app.file.meta()));
                                app.screen = Screen::Preview {
                                    preview,
                                    prefs,
                                    usage,
                                    scroll: 0,
                                };
                            }
                            Err(e) => app.status = e,
                        }
                    }
                }
            }
            Screen::Update(flow) => match flow.key(to_key(key.code)) {
                Effect::None => {}
                Effect::Exit => {
                    app.status.clear();
                    app.screen = Screen::Start;
                }
                Effect::Analyze => {
                    terminal.draw(|f| draw(f, &app))?;
                    let Screen::Update(flow) = &mut app.screen else {
                        unreachable!()
                    };
                    let file = &app.file;
                    flow.analyze(|skill| analyze(skill, file), |skill| topics(skill, file));
                }
            },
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
                                let preview = Box::new(CreatePreview::new(skill, &app.file.meta()));
                                app.screen = Screen::Preview {
                                    preview,
                                    prefs,
                                    usage,
                                    scroll: 0,
                                };
                            }
                            Err(e) => app.status = e,
                        }
                    }
                },
                _ => {}
            },
            Screen::Preview {
                preview,
                prefs,
                scroll,
                ..
            } => match key.code {
                KeyCode::Char('q') if preview.pending.is_none() => return Ok(()),
                KeyCode::Esc => {
                    app.status.clear();
                    app.screen = Screen::Form;
                }
                KeyCode::Down => *scroll = scroll.saturating_add(1),
                KeyCode::Up => *scroll = scroll.saturating_sub(1),
                KeyCode::Char(c) => match preview.key(c) {
                    PreviewAction::None => {}
                    PreviewAction::Confirm(msg) => app.status = msg,
                    PreviewAction::Cancelled => {
                        app.status = "Save cancelled; nothing written".into()
                    }
                    PreviewAction::Save { overwrite } => {
                        app.status =
                            match save_created(preview, Path::new(&prefs.out_dir), overwrite) {
                                Ok(p) => saved_status(&p),
                                Err(ExportError::AlreadyExists(p)) => {
                                    format!("{} exists; press o to overwrite", p.display())
                                }
                                Err(e) => e.to_string(),
                            };
                    }
                },
                _ => {}
            },
        }
    }
}

/// The user-level config directory for this machine, when one can be resolved.
fn config_dir() -> Option<PathBuf> {
    userconfig::config_dir_once()
}

/// Loads the current-directory dotenv file and then the user credentials file; an unreadable or
/// malformed file is a runtime failure with `code`.
fn load_env_chain_or_exit(code: i32) {
    let dir = config_dir();
    if let Err(e) = load_env_chain(Path::new(concat!(".", "env")), dir.as_deref()) {
        eprintln!("error: {e}");
        std::process::exit(code);
    }
}

/// Settings from `./skillgen.toml` when it exists, else from `<config dir>/config.toml`.
fn load_settings_or_exit(code: i32) -> FileConfig {
    let dir = config_dir();
    let choice = userconfig::choose_toml(Path::new("skillgen.toml"), dir.as_deref());
    let path = choice
        .path
        .unwrap_or_else(|| PathBuf::from("skillgen.toml"));
    match FileConfig::load(&path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(code);
        }
    }
}

/// `skillgen check [--live]`: snapshot the environment before each loader so every secret's origin
/// (shell, current-directory dotenv file or user credentials file) can be reported. Prints to
/// stdout and exits; no TUI.
fn run_check(live: bool, json: bool, dotenv_path: &Path) -> ! {
    let snapshot = || {
        std::env::vars_os()
            .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
            .collect::<std::collections::HashMap<String, String>>()
    };
    let (shell, dir) = (snapshot(), config_dir());
    let dotenv = if !dotenv_path.exists() {
        check::Dotenv::NotFound
    } else if load_env_file(dotenv_path).is_ok() {
        check::Dotenv::Loaded
    } else {
        // The loader's error text may quote a line of the file, so it is not printed here.
        check::Dotenv::Failed
    };
    let after_dotenv = snapshot();
    let credentials_path = dir.as_ref().map(|d| userconfig::credentials_path(d));
    let credentials = match &credentials_path {
        Some(p) if p.exists() => {
            if userconfig::load_credentials(p).is_ok() {
                check::CredentialsState::Loaded
            } else {
                check::CredentialsState::Failed
            }
        }
        _ => check::CredentialsState::NotFound,
    };
    let all = snapshot();
    let files = check::Files {
        dotenv,
        credentials,
        credentials_mode: credentials_path.as_deref().and_then(userconfig::file_mode),
        config_dir_mode: dir.as_deref().and_then(userconfig::file_mode),
        config_dir: dir,
        cwd_toml: None,
        path_env: std::env::var("PATH").ok(),
    };
    let (shell_l, dotenv_l, all_l) = (
        |k: &str| shell.get(k).cloned(),
        |k: &str| after_dotenv.get(k).cloned(),
        |k: &str| all.get(k).cloned(),
    );
    let env = check::Env {
        shell: &shell_l,
        dotenv: &dotenv_l,
        all: &all_l,
    };
    let endpoints = check::Endpoints::default();
    let live = live.then_some(&endpoints);
    let code = if json {
        check::run_json(
            &env,
            files,
            live,
            &mut std::io::stdout().lock(),
            &mut std::io::stderr().lock(),
        )
    } else {
        check::run(&env, files, live, &mut std::io::stdout().lock())
    };
    std::process::exit(code)
}

/// Dotenv file, user credentials file and settings for `create`/`update`/`suggest`; a broken file
/// is a runtime failure (1).
fn load_cli_config() -> FileConfig {
    load_env_chain_or_exit(1);
    load_settings_or_exit(1)
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `--version` and `--help` answer before anything is read from disk, so a malformed dotenv or
    // credentials file can never stop them. `--json` with either is a usage error (exit 2).
    match check::parse_invocation(&args) {
        Ok((check::Cmd::Version, _)) => {
            println!("{}", check::version_line());
            return Ok(());
        }
        Ok((check::Cmd::Help, _)) => {
            println!("{}", check::help_text());
            return Ok(());
        }
        Err(usage) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
        Ok(_) => {}
    }
    // Fix the config directory from the real environment before any dotenv file can change it.
    let _ = config_dir();
    // `--json` picks the JSON variant of the same command; exit codes are identical.
    use skillgen_tui::cli;
    let (mut out_lock, mut err_lock) = (std::io::stdout().lock(), std::io::stderr().lock());
    let (out, err) = (&mut out_lock, &mut err_lock);
    match check::parse_invocation(&args) {
        Err(usage) => {
            eprintln!("{usage}");
            std::process::exit(2);
        }
        Ok((check::Cmd::Create(a), json)) => {
            let file = load_cli_config();
            let ask = |system: &str, user: &str| {
                let cfg = Config::from_lookup(|k| file.lookup(k, |k| std::env::var(k).ok()))
                    .map_err(|e| e.to_string())?;
                chat(&cfg, system, user)
                    .map(|r| r.content)
                    .map_err(|e| e.to_string())
            };
            let env = |k: &str| std::env::var(k).ok();
            let code = if json {
                cli::create_json(&a, &file, &env, ask, out, err)
            } else {
                cli::create(&a, &file, &env, ask, out, err)
            };
            std::process::exit(code)
        }
        Ok((check::Cmd::Stale(a), json)) => {
            if a.schedule_help {
                let code = stale_cmd::schedule_help(&stale_cmd::exe_path(), out);
                std::process::exit(code)
            }
            let file = load_cli_config();
            let out_dir = PathBuf::from(file.out_dir(|k| std::env::var(k).ok()));
            let cache_dir = skillgen_tui::web::cache_dir(|k| std::env::var(k).ok())
                .unwrap_or_else(|| PathBuf::from(".cache"));
            let ask = |system: &str, user: &str| -> Result<String, String> {
                let cfg = Config::from_lookup(|k| file.lookup(k, |k| std::env::var(k).ok()))
                    .map_err(|e| e.to_string())?;
                chat(&cfg, system, user)
                    .map(|r| r.content)
                    .map_err(|e| e.to_string())
            };
            let provider_error = Config::from_lookup(|k| file.lookup(k, |k| std::env::var(k).ok()))
                .err()
                .map(|e| e.to_string());
            let token = std::env::var("GITHUB_TOKEN")
                .ok()
                .filter(|t| !t.trim().is_empty());
            let sources: Vec<Box<dyn Source>> = vec![
                Box::new(CratesIo::new()),
                Box::new(Npm::new()),
                Box::new(PyPi::new()),
                Box::new(EndOfLife::new()),
                Box::new(GitHubReleases::new(token)),
            ];
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let deps = Deps {
                sources: &sources,
                ask: &ask,
                now,
                notifier: &RealNotifier,
                provider_error: provider_error.as_deref(),
            };
            let code = if json {
                stale_cmd::run_json(&out_dir, &cache_dir, &a, &deps, out, err)
            } else {
                stale_cmd::run(&out_dir, &cache_dir, &a, &deps, out, err)
            };
            std::process::exit(code)
        }
        Ok((check::Cmd::Update { path, yes }, json)) => {
            let file = load_cli_config();
            let run = |skill: &Skill| analyze(skill, &file);
            let path = Path::new(&path);
            let code = if json {
                cli::update_json(path, yes, run, out, err)
            } else {
                cli::update(path, yes, run, out, err)
            };
            std::process::exit(code)
        }
        Ok((check::Cmd::Suggest { path }, json)) => {
            let file = load_cli_config();
            let web = web_search_from_env(|k| std::env::var(k).ok());
            let web = web.as_ref().map(|t| t as &dyn WebSearch);
            let path = Path::new(&path);
            let code = if json {
                cli::suggest_json(path, web, llm_ask(&file), out, err)
            } else {
                cli::suggest(path, web, llm_ask(&file), out, err)
            };
            std::process::exit(code)
        }
        Ok((check::Cmd::Check { live }, json)) => {
            run_check(live, json, Path::new(concat!(".", "env")))
        }
        // Answered above, before any file was read.
        Ok((check::Cmd::Version | check::Cmd::Help, _)) => unreachable!("handled before loading"),
        Ok((check::Cmd::Serve { port, no_open }, _json)) => {
            // The config chain is loaded inside `serve`, before the socket is opened.
            let code = skillgen_tui::web::serve(port, no_open);
            std::process::exit(code)
        }
        Ok((check::Cmd::Setup, _json)) => {
            let code = skillgen_tui::setup::run_cli();
            std::process::exit(code)
        }
        Ok((check::Cmd::Init { force }, json)) => {
            let code = userconfig::run_init(force, json, |k| std::env::var(k).ok(), out, err);
            std::process::exit(code)
        }
        // Lint reads only the given file: no dotenv file, no config, no network.
        Ok((check::Cmd::Lint { path }, json)) => {
            let path = Path::new(&path);
            let code = if json {
                skillgen_tui::lint_cmd::run_json(path, out, err)
            } else {
                skillgen_tui::lint_cmd::run(path, out, err)
            };
            std::process::exit(code)
        }
        Ok((check::Cmd::Tui, _)) => {}
    }
    drop((out_lock, err_lock));
    if let Err(e) = load_env_chain(Path::new(concat!(".", "env")), config_dir().as_deref()) {
        eprintln!("{e}");
        std::process::exit(2);
    }
    let file = load_settings_or_exit(2);
    let mut terminal = ratatui::init();
    let result = run(&mut terminal, file);
    ratatui::restore();
    result
}
