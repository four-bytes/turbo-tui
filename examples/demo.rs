//! turbo-tui interactive demo.
//!
//! Demonstrates the full turbo-tui v0.2.3 widget set:
//! - Application event loop
//! - Desktop with blue background
//! - Overlapping windows with drag and resize
//! - `MenuBar` with dropdown menus (theme list built dynamically)
//! - `StatusBar` with F-key shortcuts
//! - Buttons and labels in windows
//! - Builder Lite pattern for window construction
//! - Window presets (editor, tool)
//! - Focus-dependent scrollbar styling (active/inactive)
//!
//! Controls:
//! - Alt+X: Quit
//! - F10: Activate menu bar
//! - Mouse: Click, drag, resize windows
//! - F2: Cycle themes
//! - Tab: Cycle focus within a window

use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, KeyCode, KeyModifiers},
    execute,
    terminal::{
        disable_raw_mode, enable_raw_mode, size, EnterAlternateScreen, LeaveAlternateScreen,
    },
};
use std::collections::VecDeque;
use std::io;
use std::time::{Duration, Instant};
use turbo_tui::canvas::CellCanvas;
use turbo_tui::core::{Link, LinkTarget, Modifier, Rect};
use turbo_tui::data::{DataUpdate, GaugeSpec, Point, Series, Severity, SparkStyle, Threshold};
use turbo_tui::terminal::Terminal;
use turbo_tui::view::Event;
use turbo_tui::{
    application::Application,
    button::Button,
    command::{CM_CASCADE, CM_CLOSE, CM_CLOSE_ALL, CM_NEXT_THEME, CM_OK, CM_QUIT, CM_TILE},
    editor::Editor,
    gauge::Gauge,
    horizontal_bar::{BarEntry, HorizontalBar},
    line_chart::LineChart,
    link_label::LinkLabel,
    listbox::ListBox,
    menu_bar::{menu_bar_from_menus, Menu, MenuItem},
    opener::open_url,
    sparkline::Sparkline,
    static_text::StaticText,
    status_bar::{KB_ALT_X, KB_F10, KB_F2},
    syntax::RustHighlighter,
    theme,
    view::{GrowMode, OF_DROP_TARGET},
    window::Window,
};

/// Base command ID for dynamic theme selection.
/// Theme at index `i` in the sorted registry gets command `CM_THEME_BASE + i`.
const CM_THEME_BASE: u16 = 1060;

/// Opens (or focuses) the "Web access" window from the status bar / Help menu.
const CM_WEB_INFO: u16 = 1090;
/// Copies the token-bearing access URL to the clipboard.
#[cfg(feature = "web")]
const CM_WEB_COPY_URL: u16 = 1091;
/// Copies the bare bearer token to the clipboard.
#[cfg(feature = "web")]
const CM_WEB_COPY_TOKEN: u16 = 1092;

/// Command-line options for the optional web host.
///
/// The fields only exist with the `web` feature; without it [`Self::parse`] is
/// a no-op so the demo's behaviour is unchanged.
struct WebOptions {
    #[cfg(feature = "web")]
    token: Option<String>,
    #[cfg(feature = "web")]
    control: bool,
    #[cfg(feature = "web")]
    port: u16,
}

#[cfg(feature = "web")]
impl WebOptions {
    /// Parses `--web-token`, `--web-control` and `--web-port` from the
    /// process arguments. Every other argument is ignored. A malformed port or
    /// a missing value prints a clear error and exits non-zero.
    fn parse() -> Self {
        let mut options = Self {
            token: None,
            control: false,
            port: turbo_tui::web::host::DEFAULT_WEB_PORT,
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--web-token" => match args.next() {
                    Some(value) => options.token = Some(value),
                    None => exit_with_flags_error("--web-token requires a value"),
                },
                "--web-control" => options.control = true,
                "--web-port" => match args.next() {
                    Some(value) => match value.parse::<u16>() {
                        Ok(port) => options.port = port,
                        Err(_) => exit_with_flags_error(&format!(
                            "invalid --web-port {value:?}: expected an integer 0-65535"
                        )),
                    },
                    None => exit_with_flags_error("--web-port requires a value"),
                },
                _ => {}
            }
        }
        options
    }
}

#[cfg(not(feature = "web"))]
impl WebOptions {
    /// No web feature: the demo parses no arguments and starts no host.
    fn parse() -> Self {
        Self {}
    }
}

/// Connection details returned once a web-enabled session ends.
///
/// Defined without the `web` feature too so [`run_app`] keeps a stable return
/// type; it is simply never constructed then.
struct WebExit {
    /// Plain loopback URL, e.g. `http://127.0.0.1:7878/`.
    url: String,
    /// URL with the bearer token in the fragment.
    access_url: String,
    /// The bearer token.
    token: String,
}

/// Web connection details passed to [`handle_menu_command`].
///
/// Without the `web` feature the library has no `WebInfo`, so the argument
/// degrades to an uninhabited `Option<&()>`; one signature then serves both
/// builds and callers pass `None`.
#[cfg(feature = "web")]
type WebInfoArg<'a> = &'a turbo_tui::web::host::WebInfo;
#[cfg(not(feature = "web"))]
type WebInfoArg<'a> = &'a ();

#[cfg(feature = "web")]
fn exit_with_flags_error(message: &str) -> ! {
    eprintln!("error: {message}");
    std::process::exit(2);
}

fn main() -> io::Result<()> {
    // Parse web flags before entering raw mode so a malformed value fails
    // cleanly without leaving the terminal in the alternate screen.
    let web_options = WebOptions::parse();

    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let (width, height) = size()?;
    let mut terminal = Terminal::new(io::stdout(), width, height);

    // Run app
    let result = run_app(&mut terminal, &web_options);

    // Restore terminal
    terminal.show_cursor()?;
    terminal.reset_cursor_style()?;
    disable_raw_mode()?;
    execute!(stdout, LeaveAlternateScreen, DisableMouseCapture)?;

    // Only after the alternate screen is gone, so the token is not painted
    // over the UI it belongs to.
    if let Some(exit) = result? {
        let reopen = if exit.access_url.is_empty() {
            exit.url.as_str()
        } else {
            exit.access_url.as_str()
        };
        eprintln!("[web] session ended — reopen: {reopen}");
        eprintln!("[web] token: {}", exit.token);
    }
    Ok(())
}

/// Starts the web host and prints the one-time startup block to `stderr`.
#[cfg(feature = "web")]
fn start_web_host(
    options: &WebOptions,
    width: u16,
    height: u16,
) -> io::Result<(
    turbo_tui::web::host::WebHost,
    turbo_tui::web::host::WebBridge,
    turbo_tui::web::host::WebInfo,
)> {
    use turbo_tui::web::host::{current_skin, WebConfig, WebHost};
    let config = WebConfig::localhost(options.port)
        .with_control(options.control)
        .with_token(options.token.as_deref().unwrap_or_default())
        .with_skin(current_skin())
        .with_desktop(width, height);
    let (host, bridge) = WebHost::start(config)
        .map_err(|error| io::Error::other(format!("failed to start web host: {error}")))?;
    let info = host.info();

    eprintln!("[web] Dual UI ready: {}", host.url());
    eprintln!("[web] token: {}", host.token());
    if options.control {
        eprintln!("[web] role: control");
    } else {
        eprintln!("[web] role: read-only (pass --web-control to allow browser input)");
    }
    eprintln!("[web] access URL: {}", info.access_url);
    match &info.url_file {
        Some(path) => eprintln!("[web] URL file: {} (mode 0600)", path.display()),
        None => eprintln!("[web] URL file: (not written)"),
    }
    Ok((host, bridge, info))
}

/// Publishes the frame the terminal just drew to every browser client.
#[cfg(feature = "web")]
fn publish_web(
    app: &mut turbo_tui::application::Application,
    bridge: &turbo_tui::web::host::WebBridge,
) {
    bridge.publish(app.record_frame(turbo_tui::web::protocol::BaseMetric::default()));
}

/// Truncates `text` to at most `max` characters on a char boundary, appending
/// an ellipsis when it had to cut. Keeps dialog rows inside the interior width
/// without splitting a multi-byte character.
#[cfg(feature = "web")]
fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut truncated: String = text.chars().take(max - 1).collect();
    truncated.push('…');
    truncated
}

/// Opens a fresh "Web access" window or focuses the one that is already open.
///
/// Shows the plain URL, the bearer token, the token-bearing access URL and the
/// URL file path, plus buttons that copy the URL or token via OSC 52.
#[cfg(feature = "web")]
fn show_web_info(app: &mut Application, info: &turbo_tui::web::host::WebInfo) {
    let existing = app.desktop().windows().children().iter().position(|view| {
        view.as_any()
            .downcast_ref::<Window>()
            .is_some_and(|window| window.title() == "Web access")
    });
    if let Some(index) = existing {
        app.desktop_mut().click_to_front(index);
        return;
    }

    let screen = app.screen_size();
    let width = 76.min(screen.width.saturating_sub(2));
    let height = 15.min(screen.height.saturating_sub(2));
    let x = screen.x + (screen.width.saturating_sub(width)) / 2;
    let y = screen.y + (screen.height.saturating_sub(height)) / 2;

    let mut window = Window::dialog(Rect::new(x, y, width, height), "Web access");

    let url_file = info.url_file.as_ref().map_or_else(
        || "(not written)".to_owned(),
        |path| path.display().to_string(),
    );
    let lines = [
        "Open in this browser or from Windows (WSL2):".to_owned(),
        format!("URL:  {}", info.url),
        format!("Token: {}", info.token),
        format!("Access: {}", info.access_url),
        format!("File:  {url_file}"),
        "Select text with the mouse; buttons copy via OSC 52.".to_owned(),
    ];
    let text_width = width.saturating_sub(4);
    let mut row = 1u16;
    for line in &lines {
        let text = truncate_chars(line, usize::from(text_width));
        window.add(Box::new(StaticText::new(
            Rect::new(1, row, text_width, 1),
            &text,
        )));
        row = row.saturating_add(1);
    }

    let button_y = height.saturating_sub(4);
    let button_x = width.saturating_sub(4).saturating_sub(40) / 2;
    window.add(Box::new(Button::new(
        Rect::new(button_x, button_y, 12, 1),
        "Copy ~U~RL",
        CM_WEB_COPY_URL,
        true,
    )));
    window.add(Box::new(Button::new(
        Rect::new(button_x + 14, button_y, 14, 1),
        "Copy ~T~oken",
        CM_WEB_COPY_TOKEN,
        false,
    )));
    window.add(Box::new(Button::new(
        Rect::new(button_x + 30, button_y, 10, 1),
        "~C~lose",
        CM_CLOSE,
        false,
    )));

    app.add_window(window);
}

/// Applies the command a menu or status-bar click left unhandled.
fn handle_menu_command(
    app: &mut Application,
    theme_names: &[String],
    web_info: Option<WebInfoArg<'_>>,
) {
    let Some(cmd) = app.take_unhandled_command() else {
        return;
    };
    if cmd == CM_NEXT_THEME {
        // StatusBar "F2 Theme" click → cycle theme
        let _ = theme::cycle_next_registered();
    } else if (CM_THEME_BASE..CM_WEB_INFO).contains(&cmd) {
        // Dynamic theme selection from the Window menu
        let idx = (cmd - CM_THEME_BASE) as usize;
        if let Some(name) = theme_names.get(idx) {
            let _ = theme::set_by_name(name);
        }
    }

    #[cfg(feature = "web")]
    {
        if cmd == CM_WEB_INFO {
            if let Some(info) = web_info {
                show_web_info(app, info);
            }
        } else if cmd == CM_WEB_COPY_URL {
            if let Some(info) = web_info {
                turbo_tui::clipboard::copy(&info.access_url);
                app.set_status_hint(Some("web URL copied (OSC 52 where supported)".into()));
            }
        } else if cmd == CM_WEB_COPY_TOKEN {
            if let Some(info) = web_info {
                turbo_tui::clipboard::copy(&info.token);
                app.set_status_hint(Some("web token copied (OSC 52 where supported)".into()));
            }
        }
    }

    #[cfg(not(feature = "web"))]
    let _ = web_info;
}

/// Reflects the hovered link in the status bar and opens activated links
/// through the platform handler. Both plain click and Ctrl+click activate by
/// default.
fn handle_open_links(app: &mut Application) {
    app.set_status_hint(app.hovered_link().map(ToString::to_string));
    if let Some(target) = app.take_open_link() {
        match target {
            LinkTarget::Url(url) => match open_url(&url) {
                Ok(()) => app.set_status_hint(Some(format!("opened {url}"))),
                Err(error) => {
                    app.set_status_hint(Some(format!("open failed: {error}")));
                }
            },
            other => app.set_status_hint(Some(format!("internal link: {other}"))),
        }
    }
}

/// Applies browser input, redraws once and publishes the frame.
///
/// Returns `false` when the browser quit the application (`Alt+X` / `CM_QUIT`),
/// which makes the event loop exit exactly like the terminal path.
#[cfg(feature = "web")]
fn handle_web_input(
    app: &mut Application,
    terminal: &mut Terminal<io::Stdout>,
    bridge: &turbo_tui::web::host::WebBridge,
    theme_names: &[String],
    web_info: Option<&turbo_tui::web::host::WebInfo>,
) -> io::Result<bool> {
    let events = bridge.drain_input();
    if events.is_empty() {
        return Ok(true);
    }
    for mut event in events {
        app.invalidate_event_region(&event);
        app.dispatch(&mut event);
    }
    // Browser clicks on the Web entry or its copy buttons leave an unhandled
    // command just like the terminal path, so run the same handler.
    handle_menu_command(app, theme_names, web_info);
    terminal.set_cursor_style(app.cursor_style());
    terminal.draw(|buf| app.draw(&mut CellCanvas::new(buf)))?;
    publish_web(app, bridge);
    handle_open_links(app);
    Ok(app.is_running())
}

fn run_app(
    terminal: &mut Terminal<io::Stdout>,
    web_options: &WebOptions,
) -> io::Result<Option<WebExit>> {
    #[cfg(not(feature = "web"))]
    let _ = web_options;
    let (width, height) = terminal.size();

    // Start the optional web host before the first frame so every drawn frame
    // is published from a live bridge. Without the feature nothing happens.
    #[cfg(feature = "web")]
    let (web_host, web_bridge, web_info) = start_web_host(web_options, width, height)?;
    #[cfg(feature = "web")]
    let web_available = true;
    #[cfg(not(feature = "web"))]
    let web_available = false;

    // ── Theme initialization ───────────────────────────────────────────
    let theme_names = init_theme();

    let mut app = Application::new(Rect::new(0, 0, width, height));
    // OSC 8 is off by default while mouse capture is active (Windows Terminal
    // leaves its hover decoration behind on redraws). Links stay activatable
    // in-app; set TURBO_TUI_HYPERLINKS=on to emit real OSC 8 links.
    terminal.set_hyperlinks(app.hyperlink_support().enabled);

    // Setup menu bar (needs theme_names for dynamic theme submenu)
    setup_menu_bar(&mut app, &theme_names, web_available);

    // Setup status bar
    setup_status_bar(&mut app, web_available);

    // Add demo windows
    add_demo_windows(&mut app);

    // ── Event loop ─────────────────────────────────────────────────────
    // Draw once before entering the loop so the initial frame is visible.
    terminal.set_cursor_style(app.cursor_style());
    terminal.draw(|buf| app.draw(&mut CellCanvas::new(buf)))?;
    #[cfg(feature = "web")]
    publish_web(&mut app, &web_bridge);

    // Target frame budget (~60 fps). When a burst of events is pending, the
    // whole queue is drained and dispatched as one batch, then a single frame
    // is drawn; sleeping the remaining budget keeps the frame rate at ~60 fps
    // so a fast drag neither trails the cursor nor hammers the terminal.
    let frame_budget = Duration::from_millis(16);
    let mut last_sample = Instant::now();
    let mut sampler = SystemSampler::new();

    loop {
        // Drain browser input first so a command from the web UI is handled
        // before this iteration samples or blocks for terminal events.
        #[cfg(feature = "web")]
        if !handle_web_input(
            &mut app,
            terminal,
            &web_bridge,
            &theme_names,
            Some(&web_info),
        )? {
            break;
        }

        // Sample /proc at the rate the monitor widgets ask for (bounded to
        // 100 ms..1 s). A wider window reports a smaller x step per column, so
        // the same 60 s timeline gains samples instead of stretched ones. The
        // data widgets mark only their own rectangles dirty, so this repaint
        // does not redraw unrelated windows.
        let sample_interval = monitor_sample_interval(&app);
        if last_sample.elapsed() >= sample_interval {
            last_sample = Instant::now();
            sampler.set_interval(sample_interval);
            sampler.sample(&mut app);
            terminal.set_cursor_style(app.cursor_style());
            terminal.draw(|buf| app.draw(&mut CellCanvas::new(buf)))?;
            #[cfg(feature = "web")]
            publish_web(&mut app, &web_bridge);
        }

        // Block for the first event (also the idle poll interval).
        if event::poll(frame_budget)? {
            let frame_start = Instant::now();

            // Collect every already-queued event without blocking, so a burst
            // of mouse motion becomes one batch and one draw.
            let mut events = vec![event::read()?];
            while event::poll(Duration::ZERO)? {
                events.push(event::read()?);
            }

            // Handle Alt+X quit, F2 theme cycle and terminal resizes before
            // dispatching.
            let mut quit = false;
            for ct_event in &events {
                match ct_event {
                    event::Event::Key(key) if key.kind == event::KeyEventKind::Press => {
                        if key.code == KeyCode::Char('x')
                            && key.modifiers.contains(KeyModifiers::ALT)
                        {
                            quit = true;
                        }

                        // F2 → cycle theme
                        if key.code == KeyCode::F(2) {
                            let _ = theme::cycle_next_registered();
                        }
                    }
                    event::Event::Resize(w, h) => {
                        terminal.resize(*w, *h)?;
                        #[cfg(feature = "web")]
                        web_bridge.set_desktop(*w, *h);
                    }
                    _ => {}
                }
            }

            if quit {
                break;
            }

            // Coalesces consecutive Moved/Drag events, dispatches the batch.
            app.handle_crossterm_events(&events);

            // Reflect the hovered link in the status bar and open activated
            // links through the platform handler.
            handle_open_links(&mut app);

            // Handle commands from menu
            #[cfg(feature = "web")]
            handle_menu_command(&mut app, &theme_names, Some(&web_info));
            #[cfg(not(feature = "web"))]
            handle_menu_command(&mut app, &theme_names, None);

            // Draw exactly once for the whole batch.
            terminal.set_cursor_style(app.cursor_style());
            terminal.draw(|buf| app.draw(&mut CellCanvas::new(buf)))?;
            #[cfg(feature = "web")]
            publish_web(&mut app, &web_bridge);

            // Enforce the frame cap: sleep whatever is left of the budget.
            if let Some(remaining) = frame_budget.checked_sub(frame_start.elapsed()) {
                std::thread::sleep(remaining);
            }
        }

        if !app.is_running() {
            break;
        }
    }

    #[cfg(feature = "web")]
    let result = Some(finish_web(web_host, web_info));
    #[cfg(not(feature = "web"))]
    let result: Option<WebExit> = None;

    Ok(result)
}

/// Initializes built-in and JSON themes, selects the initial theme and returns
/// the registered theme names for the menus.
fn init_theme() -> Vec<String> {
    theme::init_builtin();
    #[cfg(feature = "json-themes")]
    {
        let themes_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("themes");
        let themes_dir = themes_dir.as_path();
        if themes_dir.exists() {
            let report =
                theme::load_themes_from_dir(themes_dir).expect("Failed to read themes/ directory");
            if let Some(summary) = report.error_summary() {
                panic!("Theme loading errors:\n{summary}");
            }
        }
    }
    if !theme::set_by_name("Dark") {
        let _ = theme::set_by_name("Turbo Vision");
    }
    theme::registered_names()
}

/// Stops the web host and returns the details [`main`] prints after the
/// terminal is restored.
#[cfg(feature = "web")]
fn finish_web(
    mut web_host: turbo_tui::web::host::WebHost,
    web_info: turbo_tui::web::host::WebInfo,
) -> WebExit {
    web_host.shutdown();
    WebExit {
        url: web_info.url,
        access_url: web_info.access_url,
        token: web_info.token,
    }
}

fn setup_menu_bar(app: &mut Application, theme_names: &[String], web_available: bool) {
    let bounds = Rect::new(0, 0, 80, 1); // Will be resized by Application

    // Build theme menu items dynamically from registered theme names
    let mut window_items = vec![
        MenuItem::new("~T~ile", CM_TILE),
        MenuItem::new("~C~ascade", CM_CASCADE),
        MenuItem::separator(),
        MenuItem::new("~C~lose", CM_CLOSE),
        MenuItem::new("Close ~A~ll", CM_CLOSE_ALL),
    ];

    if !theme_names.is_empty() {
        window_items.push(MenuItem::separator());
        for (i, name) in theme_names.iter().enumerate() {
            #[allow(clippy::cast_possible_truncation)]
            let cmd = CM_THEME_BASE + i as u16;
            window_items.push(MenuItem::new(&format!("Theme: {name}"), cmd));
        }
    }

    let mut help_items = Vec::new();
    if web_available {
        help_items.push(MenuItem::new("~W~eb access…", CM_WEB_INFO));
        help_items.push(MenuItem::separator());
    }
    help_items.push(MenuItem::new("~A~bout", 1030));

    let menus = vec![
        Menu::new(
            "~F~ile",
            vec![
                MenuItem::new("~N~ew", 1001),
                MenuItem::new("~O~pen", 1002),
                MenuItem::separator(),
                MenuItem::new("E~x~it", CM_QUIT),
            ],
        ),
        Menu::new(
            "~E~dit",
            vec![
                MenuItem::new("~C~ut", 1010),
                MenuItem::new("C~o~py", 1011),
                MenuItem::new("~P~aste", 1012),
            ],
        ),
        Menu::new("~W~indow", window_items),
        Menu::new("~H~elp", help_items),
    ];

    let menu_bar = menu_bar_from_menus(bounds, menus);
    app.set_menu_bar(menu_bar);
}

fn setup_status_bar(app: &mut Application, web_available: bool) {
    let bounds = Rect::new(0, 23, 80, 1); // Will be resized by Application

    let mut entries = vec![
        BarEntry::Action {
            label: "~Alt+X~ Quit".into(),
            command: CM_QUIT,
            key_code: KB_ALT_X,
        },
        BarEntry::Action {
            label: "~F2~ Theme".into(),
            command: CM_NEXT_THEME,
            key_code: KB_F2,
        },
        BarEntry::Action {
            label: "~F10~ Menu".into(),
            command: 1040,
            key_code: KB_F10,
        },
    ];
    if web_available {
        entries.push(BarEntry::Action {
            label: "~W~eb".into(),
            command: CM_WEB_INFO,
            key_code: 0,
        });
    }
    entries.push(BarEntry::Dropdown {
        label: "~I~nfo".into(),
        items: vec![
            MenuItem::new("~A~bout", 1030),
            MenuItem::separator(),
            MenuItem::new("~V~ersion", 1031),
        ],
        key_code: 0,
    });

    let status_bar = HorizontalBar::status_bar(bounds, entries);
    app.set_status_bar(status_bar);
}

fn add_demo_windows(app: &mut Application) {
    // Window 1: Welcome — uses Window::editor() preset (vertical scrollbar, min 20×8)
    let mut win1 = Window::editor(Rect::new(5, 3, 35, 12), "Welcome");
    let text = StaticText::new(Rect::new(1, 1, 31, 1), "turbo-tui v0.2.3 Demo");
    win1.add(Box::new(text));

    let text2 = StaticText::new(Rect::new(1, 3, 31, 1), "Drag title bar to move");
    win1.add(Box::new(text2));

    let text3 = StaticText::new(Rect::new(1, 4, 31, 1), "Drag corner to resize");
    win1.add(Box::new(text3));

    let text4 = StaticText::new(Rect::new(1, 6, 31, 1), "Focus changes scrollbar style");
    win1.add(Box::new(text4));

    let text5 = StaticText::new(Rect::new(1, 7, 31, 1), "Mouse wheel scrolls content");
    win1.add(Box::new(text5));

    let ok_btn = Button::new(Rect::new(12, 9, 10, 1), "~O~K", CM_OK, true);
    win1.add(Box::new(ok_btn));

    app.add_window(win1);

    // Window 2: Buttons — uses Builder Lite chain
    let mut win2 = Window::new(Rect::new(25, 6, 30, 10), "Buttons").with_min_size(15, 6);
    let btn1 = Button::new(Rect::new(2, 1, 12, 1), "Button ~1~", 1050, false);
    win2.add(Box::new(btn1));

    let btn2 = Button::new(Rect::new(2, 3, 12, 1), "Button ~2~", 1051, false);
    win2.add(Box::new(btn2));

    let btn3 = Button::new(Rect::new(2, 5, 12, 1), "~C~lose", CM_CLOSE, false);
    win2.add(Box::new(btn3));

    app.add_window(win2);

    // Window 3: Scroll Demo — both scrollbars, content larger than window
    // Demonstrates viewport scrolling: mouse wheel, scrollbar click/drag
    let mut win3 = Window::new(Rect::new(45, 2, 30, 12), "Scroll Demo")
        .with_scrollbars(true, true)
        .with_min_size(20, 8)
        .with_content_size(60, 30);

    // Add many lines of content that extend beyond the visible area
    win3.add(Box::new(StaticText::new(
        Rect::new(1, 1, 55, 1),
        "Scroll with mouse wheel or click scrollbar",
    )));
    win3.add(Box::new(StaticText::new(
        Rect::new(1, 2, 55, 1),
        "Drag scrollbar thumb to scroll quickly",
    )));
    win3.add(Box::new(StaticText::new(
        Rect::new(1, 3, 55, 1),
        "Click arrows for single-line scroll",
    )));
    win3.add(Box::new(StaticText::new(
        Rect::new(1, 4, 55, 1),
        "Click track for page scroll",
    )));
    for i in 5..28 {
        win3.add(Box::new(StaticText::new(
            Rect::new(1, i, 55, 1),
            &format!("Line {i:>2} — Scrollable content extends beyond window"),
        )));
    }

    app.add_window(win3);

    // Window 4: Tool — uses Window::tool() preset
    let mut win4 = Window::tool(Rect::new(10, 8, 20, 8), "Tool Panel");
    let tool_info = StaticText::new(Rect::new(1, 1, 16, 1), "Tool preset window");
    win4.add(Box::new(tool_info));

    app.add_window(win4);
    // Window 5: ListBox demo — selectable list with scrollbar
    let list_items = vec![
        "Apple".into(),
        "Banana".into(),
        "Cherry".into(),
        "Date".into(),
        "Elderberry".into(),
        "Fig".into(),
        "Grape".into(),
        "Honeydew".into(),
        "Kiwi".into(),
        "Lemon".into(),
        "Mango".into(),
        "Nectarine".into(),
        "Orange".into(),
        "Papaya".into(),
        "Quince".into(),
    ];
    let mut win5 = Window::new(Rect::new(35, 10, 22, 12), "ListBox Demo").with_min_size(18, 6);
    let list_label = StaticText::new(Rect::new(1, 0, 18, 1), "Fruits:");
    win5.add(Box::new(list_label));
    let list_box = ListBox::new(Rect::new(1, 1, 18, 9))
        // Fill the interior height so the visible viewport tracks a resized
        // window; keep the width fixed so the scrollbar stays in its column.
        .with_grow_mode(GrowMode::GROW_HI_Y)
        .with_items(list_items)
        .with_selected(0);
    win5.add(Box::new(list_box));
    app.add_window(win5);

    // Window 6: Drop target ListBox — accepts dropped items via drag-and-drop
    let drop_items = vec![
        "Drop Items Here".to_string(),
        "Left-drag from any window".to_string(),
    ];
    let mut win6 = Window::new(Rect::new(5, 17, 24, 10), "Drop Target").with_min_size(18, 6);
    let drop_label = StaticText::new(Rect::new(1, 0, 20, 1), "Drag items onto list:");
    win6.add(Box::new(drop_label));
    let mut drop_list = ListBox::new(Rect::new(1, 1, 20, 6)).with_items(drop_items);
    drop_list.set_options(drop_list.get_options() | OF_DROP_TARGET);
    win6.add(Box::new(drop_list));

    // Window 7 is added before window 6 to preserve the original z-order.
    add_editor_window(app);
    app.add_window(win6);

    // Window 8: Links — interactive LinkLabels
    add_links_window(app);

    // Window 9: control case — plain underlined text, no link and no OSC 8.
    add_control_window(app);

    // Window 10: live system monitor. `TURBO_TUI_DEMO_MONITOR=0` keeps the
    // e2e layout stable; the default is on.
    if std::env::var("TURBO_TUI_DEMO_MONITOR").as_deref() != Ok("0") {
        add_monitor_window(app);
    }
}

/// Seconds of history kept per metric (the timeline the monitor plots).
const HISTORY_SECONDS: f64 = 60.0;

/// Sampling interval requested by the monitor charts, bounded to 100 ms..1 s.
///
/// The line chart reports its current resolution: `x_step` is the x range the
/// widget shows divided by its plot columns. Sampling at that rate makes a
/// wider window show a finer timeline over the same 60 s instead of spreading
/// the same samples across more columns. The MEM sparkline follows the same
/// rate; it has no axis gutter, so its columns can only be coarser than
/// requested, never starving.
fn monitor_sample_interval(app: &Application) -> Duration {
    let step = app
        .desktop()
        .windows()
        .children()
        .iter()
        .filter_map(|view| view.as_any().downcast_ref::<Window>())
        .find(|window| window.title() == "System monitor")
        .and_then(|window| {
            window
                .interior()
                .children()
                .iter()
                .find_map(|view| view.as_any().downcast_ref::<LineChart>())
        })
        .and_then(LineChart::resolution)
        .map_or(1.0, |resolution| resolution.x_step);
    Duration::from_secs_f64(step.clamp(0.1, 1.0))
}

/// Live CPU/memory sampler backed by `/proc` (no extra dependency).
struct SystemSampler {
    last_cpu: Option<(u64, u64)>,
    /// Sampling interval the histories are mapped to.
    interval: Duration,
    /// Rolling CPU utilisation history in percent, newest at the back.
    cpu: VecDeque<f64>,
    /// Rolling memory usage history in percent, newest at the back.
    mem: VecDeque<f64>,
}

impl SystemSampler {
    fn new() -> Self {
        let interval = Duration::from_secs(1);
        let capacity = history_capacity(interval);
        Self {
            last_cpu: read_cpu_times(),
            interval,
            cpu: VecDeque::with_capacity(capacity),
            mem: VecDeque::with_capacity(capacity),
        }
    }

    /// Follows the resolution the widgets ask for, trimming old samples so the
    /// history still covers [`HISTORY_SECONDS`].
    fn set_interval(&mut self, interval: Duration) {
        if interval == self.interval {
            return;
        }
        self.interval = interval;
        let capacity = history_capacity(interval);
        for history in [&mut self.cpu, &mut self.mem] {
            while history.len() > capacity {
                history.pop_front();
            }
        }
    }

    /// Reads `/proc/stat` + `/proc/meminfo` and dispatches data events.
    fn sample(&mut self, app: &mut Application) {
        let step = self.interval.as_secs_f64();
        let capacity = history_capacity(self.interval);
        if let Some(current) = read_cpu_times() {
            if let Some((busy, total)) = self.last_cpu {
                let d_busy = current.0.saturating_sub(busy);
                let d_total = current.1.saturating_sub(total);
                if d_total > 0 {
                    #[allow(clippy::cast_precision_loss)]
                    let cpu = (d_busy as f64 / d_total as f64) * 100.0;
                    push_history(&mut self.cpu, cpu, capacity);
                    dispatch(app, DataUpdate::value("monitor-cpu", cpu));
                    dispatch(
                        app,
                        DataUpdate::series(
                            "monitor-cpu-chart",
                            "CPU",
                            history_points(&self.cpu, step),
                        ),
                    );
                }
            }
            self.last_cpu = Some(current);
        }
        if let Some((mem, used_gb, total_gb)) = read_memory_usage() {
            push_history(&mut self.mem, mem, capacity);
            dispatch(
                app,
                DataUpdate::value_detail(
                    "monitor-mem",
                    mem,
                    format!("{used_gb:.1}/{total_gb:.0} GB"),
                ),
            );
            dispatch(
                app,
                DataUpdate::series("monitor-mem-spark", "MEM", history_points(&self.mem, step)),
            );
        }
    }
}

/// Samples the rolling history keeps for `interval`, covering 60 s.
fn history_capacity(interval: Duration) -> usize {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let capacity = (HISTORY_SECONDS / interval.as_secs_f64()).floor() as usize + 1;
    capacity.max(2)
}

/// Pushes `value` onto a rolling history, dropping the oldest sample at capacity.
fn push_history(history: &mut VecDeque<f64>, value: f64, capacity: usize) {
    while history.len() >= capacity {
        history.pop_front();
    }
    history.push_back(value);
}

/// Maps a rolling history to chart points (`x` is the sample time in seconds).
#[allow(clippy::cast_precision_loss)]
fn history_points(history: &VecDeque<f64>, step: f64) -> Vec<Point> {
    history
        .iter()
        .enumerate()
        .map(|(index, &value)| Point::new(index as f64 * step, value))
        .collect()
}

fn dispatch(app: &mut Application, update: DataUpdate) {
    app.dispatch(&mut Event::data(update));
}

fn read_cpu_times() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let line = stat.lines().next()?;
    let mut fields = line.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let values: Vec<u64> = fields.filter_map(|value| value.parse().ok()).collect();
    if values.len() < 5 {
        return None;
    }
    let total: u64 = values.iter().sum();
    let idle = values[3].saturating_add(values[4]);
    Some((total.saturating_sub(idle), total))
}

/// Reads `/proc/meminfo` and returns `(percent_used, used_gb, total_gb)`.
fn read_memory_usage() -> Option<(f64, f64, f64)> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let mut total = None;
    let mut available = None;
    for line in info.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok());
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            available = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok());
        }
    }
    let total = total?;
    let available = available?;
    if total == 0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let percent_used = total.saturating_sub(available) as f64 / total as f64 * 100.0;
    // `/proc/meminfo` reports kB; 1024 * 1024 kB are one GiB.
    #[allow(clippy::cast_precision_loss)]
    let used_gb = total.saturating_sub(available) as f64 / 1024.0 / 1024.0;
    #[allow(clippy::cast_precision_loss)]
    let total_gb = total as f64 / 1024.0 / 1024.0;
    Some((percent_used, used_gb, total_gb))
}

/// Adds the "System monitor" window with two gauges, a CPU history chart and a
/// memory sparkline. All data arrives through `DataUpdate` events.
///
/// Growth is anchored so neighbours cannot overlap: the gauges keep their rows
/// at the top and grow in width (`GROW_HI_X`), the chart grows in width and
/// height (`GROW_HI_X|GROW_HI_Y`), and the four-row sparkline grows in width and
/// is pinned to the bottom with a fixed height (`GROW_HI_X|GROW_LO_Y|GROW_HI_Y`;
/// `GROW_LO_Y` alone would shrink the height). The sparkline is tall enough for
/// a multi-row bar band, so its trend uses the height as vertical resolution
/// (stacked eighth-block bars). The
/// minimum size keeps the full content height, so the layout cannot be squeezed
/// into an overlap.
fn add_monitor_window(app: &mut Application) {
    let mut window = Window::new(Rect::new(16, 2, 52, 16), "System monitor").with_min_size(30, 16);

    let thresholds = vec![
        Threshold::new(70.0, Severity::Warning),
        Threshold::new(90.0, Severity::Critical),
    ];
    window.add(Box::new(
        Gauge::new(Rect::new(1, 0, 49, 2))
            .with_data_key("monitor-cpu")
            .with_spec(GaugeSpec::bar(0.0, "CPU").with_thresholds(thresholds.clone())),
    ));
    window.add(Box::new(
        Gauge::new(Rect::new(1, 2, 49, 2))
            .with_data_key("monitor-mem")
            .with_spec(GaugeSpec::bar(0.0, "MEM").with_thresholds(thresholds.clone())),
    ));
    window.add(Box::new(
        LineChart::new(Rect::new(1, 4, 49, 6))
            .with_data_key("monitor-cpu-chart")
            .with_title("CPU history (60 s)")
            .with_unit("%")
            .with_x_unit(" s")
            .with_x_range(0.0, 60.0)
            .with_y_range(0.0, 100.0)
            .with_legend(true)
            .with_thresholds(thresholds)
            .with_series(vec![Series::new("CPU")]),
    ));
    window.add(Box::new(
        Sparkline::new(Rect::new(1, 10, 49, 4))
            .with_style(SparkStyle::Bars)
            .with_grow_mode(GrowMode::GROW_HI_X | GrowMode::GROW_LO_Y | GrowMode::GROW_HI_Y)
            .with_data_key("monitor-mem-spark")
            .with_title("MEM history (60 s)")
            .with_unit("%")
            .with_x_range(0.0, 60.0)
            .with_y_range(0.0, 100.0)
            .with_series(vec![Series::new("MEM")]),
    ));

    app.add_window(window);
}

/// Adds a plain-underlined control window.
///
/// If dragging this window leaves underline artefacts too, they are Windows
/// Terminal's underline rendering (Atlas ghost underlines), not the link path.
fn add_control_window(app: &mut Application) {
    let underlined =
        theme::with_current(|theme| theme.static_text).add_modifier(Modifier::UNDERLINED);
    let mut window = Window::new(Rect::new(50, 15, 28, 6), "Control").with_min_size(24, 5);
    window.add(Box::new(
        StaticText::new(Rect::new(1, 1, 26, 1), "Plain underlined text").with_style(underlined),
    ));
    window.add(Box::new(
        StaticText::new(Rect::new(1, 2, 26, 1), "No link / no OSC 8").with_style(underlined),
    ));
    window.add(Box::new(StaticText::new(
        Rect::new(1, 4, 26, 1),
        "Drag me and compare",
    )));
    app.add_window(window);
}

/// Adds the interactive link demo window.
fn add_links_window(app: &mut Application) {
    let support = app.hyperlink_support();
    let support_line = format!(
        "OSC 8: {} — {}",
        if support.enabled { "on" } else { "off" },
        support.reason
    );

    let mut win8 = Window::new(Rect::new(18, 3, 44, 10), "Links").with_min_size(30, 7);

    let url_text = "https://github.com/four-bytes/turbo-tui";
    win8.add(Box::new(LinkLabel::new(
        Rect::new(1, 1, 40, 1),
        url_text,
        Link::new(LinkTarget::Url(url_text.to_owned())),
    )));

    let issue_target = LinkTarget::IssueRef {
        repo: Some("four-bytes/turbo-tui".to_owned()),
        number: 54,
    };
    let issue_text = format!("Issue {issue_target}");
    win8.add(Box::new(LinkLabel::new(
        Rect::new(1, 2, 40, 1),
        issue_text,
        Link::new(issue_target),
    )));

    let file_target = LinkTarget::FilePos {
        path: "src/lib.rs".to_owned(),
        line: 1,
        col: None,
    };
    let file_text = format!("File {file_target}");
    win8.add(Box::new(LinkLabel::new(
        Rect::new(1, 3, 40, 1),
        file_text,
        Link::new(file_target),
    )));

    win8.add(Box::new(StaticText::new(
        Rect::new(1, 5, 40, 1),
        &support_line,
    )));

    app.add_window(win8);
}

/// Adds the editor demo window (window 7).
fn add_editor_window(app: &mut Application) {
    // Window 7: Editor — text editor with Rust syntax highlighting
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let demo_path = manifest_dir.join("examples").join("demo.rs");
    let mut editor = Editor::new(Rect::new(0, 0, 56, 16))
        .with_file(demo_path.to_str().unwrap_or(""))
        .unwrap_or_else(|_| Editor::new(Rect::new(0, 0, 56, 16)));
    editor.set_highlighter(Box::new(RustHighlighter));

    let mut win7 = Window::new(Rect::new(1, 5, 58, 18), "Editor — demo.rs")
        .with_scrollbars(true, true)
        .with_min_size(30, 8);
    win7.add(Box::new(editor));
    app.add_window(win7);
}
