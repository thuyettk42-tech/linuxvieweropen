//! LinuxViewer: an UltraViewer-compatible remote desktop client for Linux,
//! ported from MacViewer.

mod credentials;
mod host;
mod i18n;
mod profile;
mod runtime;
mod settings;
mod tools;
mod ui;
mod update;
mod viewer;

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

pub const APP_ID: &str = "io.github.linuxviewer";

static STYLE: &str = include_str!("../resources/style.css");
static ICON: &str = include_str!("../resources/io.github.linuxviewer.svg");

thread_local! {
    static MAIN: RefCell<Option<Rc<ui::window::MainWindow>>> = const { RefCell::new(None) };
    /// Start a new instance once this one has fully quit (language change).
    static RESTART: Cell<bool> = const { Cell::new(false) };
}

/// Copies log records to stderr and to a file users can attach to a report.
struct LogFile(std::fs::File);

impl Write for LogFile {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        let _ = std::io::stderr().write_all(buffer);
        self.0.write_all(buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// Logs to stderr and `$XDG_STATE_HOME/linuxviewer/linuxviewer.log`; the
/// previous run is kept as `linuxviewer.log.old`.
fn init_logging() {
    let mut builder = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,ultraviewer_protocol=info,linuxviewer=info"),
    );
    let directory = settings::state_directory();
    let path = directory.join("linuxviewer.log");
    let file = std::fs::create_dir_all(&directory).ok().and_then(|_| {
        let _ = std::fs::rename(&path, directory.join("linuxviewer.log.old"));
        std::os::unix::fs::OpenOptionsExt::mode(std::fs::OpenOptions::new().write(true).create(true).truncate(true), 0o600)
            .open(&path)
            .ok()
    });
    if let Some(file) = file {
        builder.target(env_logger::Target::Pipe(Box::new(LogFile(file))));
    }
    builder.init();
}

fn install_icon() {
    let base = settings::data_directory().join("icons");
    let directory = base.join("hicolor/scalable/apps");
    let path = directory.join(format!("{APP_ID}.svg"));
    if std::fs::read_to_string(&path).ok().as_deref() != Some(ICON) {
        let _ = std::fs::create_dir_all(&directory);
        let _ = std::fs::write(&path, ICON);
    }
    if let Some(display) = gdk::Display::default() {
        gtk::IconTheme::for_display(&display).add_search_path(&base);
    }
}

fn load_style() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLE);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
}

/// Tells connected computers before exiting, bounded by a timeout.
/// Quits like the Quit action, then starts LinuxViewer again. Peers are told
/// the session ended, and the new process starts only after this one has
/// released its single-instance name.
pub fn request_restart() {
    RESTART.with(|r| r.set(true));
    if let Some(app) = gio::Application::default().and_then(|a| a.downcast::<adw::Application>().ok()) {
        quit_gracefully(&app);
    }
}

/// Asks before ending remote sessions; quits straight away when none is open.
fn confirm_quit(app: &adw::Application) {
    let Some(main) = MAIN.with(|m| m.borrow().clone()) else { return quit_gracefully(app) };
    let (viewer, _) = main.models();
    let open = main.detached_viewers().len() + usize::from(viewer.phase() == crate::viewer::model::Phase::Connected);
    if open == 0 {
        return quit_gracefully(app);
    }
    let dialog = adw::AlertDialog::new(
        Some(&i18n::tr("Quit LinuxViewer?")),
        Some(&i18n::trf("This ends {} open remote session(s).", &[&open.to_string()])),
    );
    dialog.add_response("cancel", &i18n::tr("Cancel"));
    dialog.add_response("quit", &i18n::tr("Quit"));
    dialog.set_response_appearance("quit", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    let app = app.clone();
    dialog.connect_response(None, move |_, response| {
        if response == "quit" {
            quit_gracefully(&app);
        }
    });
    dialog.present(Some(&main.window));
}

fn quit_gracefully(app: &adw::Application) {
    thread_local! {
        static QUITTING: Cell<bool> = const { Cell::new(false) };
    }
    if QUITTING.with(|q| q.replace(true)) {
        return;
    }
    let app = app.clone();
    let main = MAIN.with(|m| m.borrow().clone());
    glib::spawn_future_local(async move {
        if let Some(main) = main {
            let (viewer, hosting) = main.models();
            let others = main.detached_viewers();
            // All at once, so one stalled network cannot use up the time the
            // other customers need to be told the session ended.
            let mut pending: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>> = Vec::new();
            for other in others {
                pending.push(Box::pin(async move { other.shutdown().await }));
            }
            pending.push(Box::pin(async move { viewer.shutdown().await }));
            pending.push(Box::pin(async move { hosting.shutdown().await }));
            let shutdown = join_all(pending);
            let timeout = glib::timeout_future(Duration::from_secs(3));
            futures_select(shutdown, timeout).await;
        }
        app.quit();
    });
}

/// Completes when every future has.
async fn join_all(mut pending: Vec<std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>>) {
    std::future::poll_fn(|cx| {
        pending.retain_mut(|future| future.as_mut().poll(cx).is_pending());
        if pending.is_empty() {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await
}

/// Completes when either future does.
async fn futures_select(a: impl std::future::Future<Output = ()>, b: impl std::future::Future<Output = ()>) {
    let mut a = std::pin::pin!(a);
    let mut b = std::pin::pin!(b);
    std::future::poll_fn(|cx| {
        if a.as_mut().poll(cx).is_ready() || b.as_mut().poll(cx).is_ready() {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await
}

fn main() -> glib::ExitCode {
    init_logging();
    i18n::init(&settings::get().language);
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|app| {
        load_style();
        install_icon();
        gtk::Window::set_default_icon_name(APP_ID);
        let preferences = gio::SimpleAction::new("preferences", None);
        preferences.connect_activate(|_, _| {
            if let Some(main) = MAIN.with(|m| m.borrow().clone()) {
                ui::window::present_preferences(&main);
            }
        });
        app.add_action(&preferences);
        let about = gio::SimpleAction::new("about", None);
        about.connect_activate(|_, _| {
            if let Some(main) = MAIN.with(|m| m.borrow().clone()) {
                ui::window::present_about(&main.window);
            }
        });
        app.add_action(&about);
        // Target of the update notification.
        let open_update = gio::SimpleAction::new("open-update", Some(glib::VariantTy::STRING));
        open_update.connect_activate(|_, url| {
            let url = url.and_then(|u| u.get::<String>()).unwrap_or_else(|| update::RELEASES_PAGE.into());
            let main = MAIN.with(|m| m.borrow().clone());
            ui::window::open_uri(main.as_ref().map(|m| &m.window), &url);
        });
        app.add_action(&open_update);
        let quit = gio::SimpleAction::new("quit", None);
        let a = app.clone();
        quit.connect_activate(move |_, _| confirm_quit(&a));
        app.add_action(&quit);
    });
    app.connect_activate(|app| {
        if let Some(main) = MAIN.with(|m| m.borrow().clone()) {
            main.window.present();
            return;
        }
        let main = ui::window::MainWindow::new(app);
        let a = app.clone();
        main.window.connect_close_request(move |_| {
            confirm_quit(&a);
            glib::Propagation::Stop
        });
        main.window.present();
        update::watch(&main);
        MAIN.with(|m| *m.borrow_mut() = Some(main));
    });
    let code = app.run();
    if RESTART.with(|r| r.get()) {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).spawn();
        }
    }
    code
}
