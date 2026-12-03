//! Main window: home dashboard (connect/share cards, recent computers) and
//! the session page while a connection is being made. Once connected, each
//! session moves to a window of its own, as UltraViewer does, so several
//! computers can be watched side by side.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

#[cfg(feature = "captcha")]
use super::captcha;
use super::chat::{clipboard_button, ChatPanel};
use super::session::SessionPage;
use super::widgets::{caption, card, error_label, field_label, set_error, wide_button};
use crate::host::model::{input_support, HostPhase, HostingModel};
use crate::i18n::{tr, trf};
use crate::settings;
use crate::viewer::model::{format_id, normalize_id, Change, CommandPortProvider, Phase, ViewerModel};

pub struct MainWindow {
    pub window: adw::ApplicationWindow,
    /// The session being set up here; connected sessions move to `detached`.
    viewer: RefCell<Rc<ViewerModel>>,
    /// Connected sessions that keep running while a new connection is made.
    detached: RefCell<Vec<Detached>>,
    detached_counter: Cell<u32>,
    hosting: Rc<HostingModel>,
    stack: gtk::Stack,
    toasts: adw::ToastOverlay,
    update_banner: adw::Banner,
    /// Shown once UltraViewer's server calls this client's version old.
    outdated_banner: adw::Banner,
    update_url: RefCell<String>,
    session: RefCell<Option<Rc<SessionPage>>>,
    /// Narrow window: session toolbars hide their labels. One window-wide
    /// breakpoint drives this, so closed session pages are not kept alive.
    compact_toolbar: Cell<bool>,
    // Connect card
    id_entry: gtk::Entry,
    id_display: gtk::Label,
    password_entry: gtk::PasswordEntry,
    password_display: gtk::Label,
    remember: gtk::CheckButton,
    connect_button: gtk::Button,
    open_button: gtk::Button,
    disconnect_button: gtk::Button,
    connect_error: gtk::Label,
    credential_label: gtk::Label,
    connect_status: gtk::Label,
    new_connection_button: gtk::Button,
    sessions_group: gtk::Box,
    sessions_list: gtk::ListBox,
    // Share card
    share_idle: gtk::Box,
    share_active: gtk::Box,
    share_id: gtk::Label,
    share_password: gtk::Label,
    reveal_password: gtk::ToggleButton,
    share_status: gtk::Label,
    share_error: gtk::Label,
    share_button: gtk::Button,
    share_spinner: gtk::Spinner,
    // Header
    host_indicator: gtk::MenuButton,
    host_paused: gtk::Label,
    host_clipboard: gtk::MenuButton,
    host_chat: gtk::ToggleButton,
    // Recent
    recent_group: gtk::Box,
    recent_list: gtk::ListBox,
    updating: Cell<bool>,
    request_dialog: RefCell<Option<adw::AlertDialog>>,
    host_allow: RefCell<Option<gio::SimpleAction>>,
    /// The incoming request already answered, so its dialog is not reopened.
    answered_request: Cell<Option<u64>>,
    side_switch_dialog: RefCell<Option<adw::AlertDialog>>,
    #[cfg(feature = "captcha")]
    captcha_window: RefCell<Option<adw::Window>>,
    host_chat_split: adw::OverlaySplitView,
    host_chat_panel: Rc<ChatPanel>,
}

/// A connected session shown in its own window.
struct Detached {
    model: Rc<ViewerModel>,
    page: Rc<SessionPage>,
    window: adw::ApplicationWindow,
}

impl MainWindow {
    pub fn new(app: &adw::Application) -> Rc<Self> {
        let viewer = ViewerModel::new();
        let hosting = HostingModel::new();
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(tr("LinuxViewer"))
            .default_width(1120)
            .default_height(780)
            .width_request(360)
            .height_request(480)
            .icon_name(crate::APP_ID)
            .build();

        // ---------------------------------------------------------- header
        let header = adw::HeaderBar::new();
        let title = adw::WindowTitle::new(&tr("LinuxViewer"), &tr("Works with UltraViewer"));
        header.set_title_widget(Some(&title));
        let logo = gtk::Image::from_icon_name(crate::APP_ID);
        logo.set_pixel_size(28);
        header.pack_start(&logo);
        let menu = gio::Menu::new();
        menu.append(Some(&tr("Settings")), Some("app.preferences"));
        menu.append(Some(&tr("About LinuxViewer")), Some("app.about"));
        menu.append(Some(&tr("Quit")), Some("app.quit"));
        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("open-menu-symbolic");
        menu_button.set_menu_model(Some(&menu));
        menu_button.set_tooltip_text(Some(&tr("Settings")));
        header.pack_end(&menu_button);
        let host_indicator = gtk::MenuButton::new();
        host_indicator.add_css_class("flat");
        host_indicator.add_css_class("host-indicator");
        let host_paused = gtk::Label::new(None);
        host_paused.add_css_class("dim-label");
        header.pack_end(&host_paused);
        header.pack_end(&host_indicator);
        let host_chat = gtk::ToggleButton::new();
        host_chat.set_icon_name("chat-message-new-symbolic");
        host_chat.add_css_class("flat");
        host_chat.set_tooltip_text(Some(&tr("Chat")));
        header.pack_end(&host_chat);
        let host_clipboard = clipboard_button(&hosting.tools);
        header.pack_end(&host_clipboard);

        // ---------------------------------------------------------- connect card
        let (connect_card, body, footer) = card("computer-symbolic", &tr("CONNECT"), &tr("Connect to another computer"), "accent-blue");
        body.append(&field_label(&tr("Partner ID")));
        let id_entry = gtk::Entry::new();
        id_entry.set_placeholder_text(Some(&tr("Partner's UltraViewer ID")));
        id_entry.add_css_class("id-entry");
        id_entry.set_input_purpose(gtk::InputPurpose::Digits);
        id_entry.set_max_length(80);
        let id_display = gtk::Label::new(None);
        id_display.add_css_class("id-display");
        id_display.set_xalign(0.0);
        id_display.set_selectable(true);
        body.append(&id_entry);
        body.append(&id_display);
        body.append(&field_label(&tr("Partner password")));
        let password_entry = gtk::PasswordEntry::new();
        password_entry.set_show_peek_icon(true);
        password_entry.set_property("placeholder-text", tr("Partner's password"));
        let password_display = gtk::Label::new(Some(&tr("Password cleared")));
        password_display.add_css_class("dim-label");
        password_display.set_xalign(0.0);
        body.append(&password_entry);
        body.append(&password_display);
        let remember = gtk::CheckButton::with_label(&tr("Remember password on this computer"));
        remember.set_active(settings::get().remember_password);
        body.append(&remember);
        body.append(&caption(&tr("Passwords of successful connections are saved in the system keyring.")));
        let play_audio = gtk::CheckButton::with_label(&tr("Play the other computer's sound when connected"));
        play_audio.set_active(settings::get().computer_audio_on_connect);
        play_audio.connect_toggled(|check| {
            let active = check.is_active();
            settings::update(|s| s.computer_audio_on_connect = active);
        });
        body.append(&play_audio);
        let credential_label = caption("");
        credential_label.set_visible(false);
        body.append(&credential_label);
        let connect_error = error_label();
        body.append(&connect_error);
        let connect_button = wide_button("network-transmit-receive-symbolic", &tr("Connect to another computer"), "suggested-action");
        let active_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let open_button = wide_button("video-display-symbolic", &tr("Open screen"), "suggested-action");
        let disconnect_button = wide_button("process-stop-symbolic", &tr("Disconnect"), "destructive-action");
        active_row.append(&open_button);
        active_row.append(&disconnect_button);
        let new_connection_button = wide_button("list-add-symbolic", &tr("New connection"), "flat");
        new_connection_button.set_visible(false);
        footer.append(&connect_button);
        footer.append(&active_row);
        footer.append(&new_connection_button);
        let connect_status = caption(&tr("Turn on Control in the session toolbar to use the keyboard and mouse."));
        footer.append(&connect_status);

        // ---------------------------------------------------------- share card
        let (share_card, body, footer) = card("preferences-desktop-remote-desktop-symbolic", &tr("SHARE"), &tr("Share this computer"), "accent-teal");
        let share_idle = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let setup = gtk::ListBox::new();
        setup.add_css_class("boxed-list");
        setup.set_selection_mode(gtk::SelectionMode::None);
        let capture_row = adw::ActionRow::builder()
            .title(tr("Screen capture"))
            .subtitle(tr("The desktop asks which screen to share when a connection is approved."))
            .build();
        capture_row.add_prefix(&gtk::Image::from_icon_name("video-display-symbolic"));
        setup.append(&capture_row);
        let input_row = adw::ActionRow::builder().title(tr("Keyboard and mouse control")).build();
        input_row.add_prefix(&gtk::Image::from_icon_name("input-keyboard-symbolic"));
        match input_support() {
            Some(backend) => {
                input_row.set_subtitle(&format!("{} · {backend}", tr("Ready")));
                let ok = gtk::Image::from_icon_name("emblem-ok-symbolic");
                ok.add_css_class("success");
                input_row.add_suffix(&ok);
            }
            None => input_row.set_subtitle(&format!(
                "{} {}",
                tr("Asks when sharing starts."),
                tr("Remote control needs write access to /dev/uinput (add your user to the input group) or a desktop with remote-desktop portal support.")
            )),
        }
        setup.append(&input_row);
        share_idle.append(&setup);
        body.append(&share_idle);

        let share_active = gtk::Box::new(gtk::Orientation::Vertical, 6);
        share_active.append(&field_label(&tr("Your ID")));
        let id_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let share_id = gtk::Label::new(None);
        share_id.add_css_class("id-display");
        share_id.set_selectable(true);
        share_id.set_hexpand(true);
        share_id.set_xalign(0.0);
        let copy_id = gtk::Button::from_icon_name("edit-copy-symbolic");
        copy_id.add_css_class("flat");
        copy_id.set_tooltip_text(Some(&tr("Copy ID")));
        id_row.append(&share_id);
        id_row.append(&copy_id);
        share_active.append(&id_row);
        share_active.append(&field_label(&tr("Your password")));
        let password_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let share_password = gtk::Label::new(None);
        share_password.add_css_class("id-display");
        share_password.set_selectable(true);
        share_password.set_hexpand(true);
        share_password.set_xalign(0.0);
        let reveal_password = gtk::ToggleButton::new();
        reveal_password.set_icon_name("view-reveal-symbolic");
        reveal_password.add_css_class("flat");
        reveal_password.set_tooltip_text(Some(&tr("Show")));
        let copy_password = gtk::Button::from_icon_name("edit-copy-symbolic");
        copy_password.add_css_class("flat");
        copy_password.set_tooltip_text(Some(&tr("Copy password")));
        let new_password = gtk::Button::from_icon_name("view-refresh-symbolic");
        new_password.add_css_class("flat");
        new_password.set_tooltip_text(Some(&tr("New password")));
        password_row.append(&share_password);
        password_row.append(&reveal_password);
        password_row.append(&copy_password);
        password_row.append(&new_password);
        share_active.append(&password_row);
        body.append(&share_active);
        let share_status_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let share_spinner = gtk::Spinner::new();
        share_spinner.set_spinning(true);
        let share_status = gtk::Label::new(None);
        share_status.add_css_class("dim-label");
        share_status.set_wrap(true);
        share_status.set_xalign(0.0);
        share_status_row.append(&share_spinner);
        share_status_row.append(&share_status);
        body.append(&share_status_row);
        let share_error = error_label();
        body.append(&share_error);
        let share_button = wide_button("network-wireless-symbolic", &tr("Start sharing this computer"), "share-action");
        footer.append(&share_button);
        footer.append(&caption(&tr("Enter this ID and password on the other computer. Your screen is shared only after you approve.")));

        // ---------------------------------------------------------- layout
        let cards = gtk::Box::new(gtk::Orientation::Horizontal, 20);
        cards.set_homogeneous(true);
        cards.append(&connect_card);
        cards.append(&share_card);

        let recent_group = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let recent_header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let recent_titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let recent_title = gtk::Label::new(Some(&tr("Recent computers")));
        recent_title.add_css_class("title-4");
        recent_title.set_xalign(0.0);
        recent_titles.append(&recent_title);
        recent_titles.append(&caption(&tr("Choose a computer to reuse its connection details.")));
        recent_titles.set_hexpand(true);
        let clear_history = gtk::Button::with_label(&tr("Clear history"));
        clear_history.add_css_class("flat");
        clear_history.set_valign(gtk::Align::Center);
        recent_header.append(&recent_titles);
        recent_header.append(&clear_history);
        recent_group.append(&recent_header);
        let recent_list = gtk::ListBox::new();
        recent_list.add_css_class("boxed-list");
        recent_list.set_selection_mode(gtk::SelectionMode::None);
        recent_group.append(&recent_list);

        let sessions_group = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let sessions_title = gtk::Label::new(Some(&tr("Other open sessions")));
        sessions_title.add_css_class("title-4");
        sessions_title.set_xalign(0.0);
        sessions_group.append(&sessions_title);
        sessions_group.append(&caption(&tr("These sessions keep running in the background.")));
        let sessions_list = gtk::ListBox::new();
        sessions_list.add_css_class("boxed-list");
        sessions_list.set_selection_mode(gtk::SelectionMode::None);
        sessions_group.append(&sessions_list);
        sessions_group.set_visible(false);

        let page = gtk::Box::new(gtk::Orientation::Vertical, 18);
        page.set_valign(gtk::Align::Start);
        page.set_margin_top(24);
        page.set_margin_bottom(24);
        page.set_margin_start(16);
        page.set_margin_end(16);
        let heading = gtk::Label::new(Some(&tr("Connect and share")));
        heading.add_css_class("title-1");
        heading.set_xalign(0.0);
        page.append(&heading);
        let subheading = gtk::Label::new(Some(&tr("Control another computer, or share this computer.")));
        subheading.add_css_class("dim-label");
        subheading.set_xalign(0.0);
        subheading.set_wrap(true);
        page.append(&subheading);
        page.append(&cards);
        page.append(&sessions_group);
        page.append(&recent_group);
        let clamp = adw::Clamp::builder().maximum_size(980).tightening_threshold(600).child(&page).build();
        let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&clamp).vexpand(true).build();

        let host_chat_panel = ChatPanel::new(&hosting.tools, {
            let host_chat = host_chat.clone();
            move || host_chat.set_active(false)
        });
        let host_chat_split = adw::OverlaySplitView::new();
        host_chat_split.set_sidebar_position(gtk::PackType::End);
        host_chat_split.set_content(Some(&scroller));
        host_chat_split.set_sidebar(Some(&host_chat_panel.root));
        host_chat_split.set_show_sidebar(false);

        let update_banner = adw::Banner::new("");
        update_banner.set_button_label(Some(&tr("Download")));
        let outdated_banner = adw::Banner::new(&tr(
            "UltraViewer's server reports that this LinuxViewer is out of date. Connections may stop working; install the newest LinuxViewer as soon as it is released.",
        ));
        outdated_banner.set_button_label(Some(&tr("Releases")));
        let home = adw::ToolbarView::new();
        home.add_top_bar(&header);
        home.add_top_bar(&update_banner);
        home.add_top_bar(&outdated_banner);
        home.set_content(Some(&host_chat_split));

        let stack = gtk::Stack::new();
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        stack.set_transition_type(gtk::StackTransitionType::Crossfade);
        stack.add_named(&home, Some("home"));
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&stack));
        window.set_content(Some(&toasts));

        // Narrow windows stack the cards.
        let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 900.0, adw::LengthUnit::Sp));
        breakpoint.add_setter(&cards, "orientation", Some(&gtk::Orientation::Vertical.to_value()));
        breakpoint.add_setter(&cards, "homogeneous", Some(&false.to_value()));
        window.add_breakpoint(breakpoint);

        let this = Rc::new(Self {
            window,
            viewer: RefCell::new(viewer),
            detached: RefCell::new(Vec::new()),
            detached_counter: Cell::new(0),
            hosting,
            stack,
            toasts,
            update_banner,
            outdated_banner,
            update_url: RefCell::new(crate::update::RELEASES_PAGE.into()),
            session: RefCell::new(None),
            compact_toolbar: Cell::new(false),
            id_entry,
            id_display,
            password_entry,
            password_display,
            remember,
            connect_button,
            open_button,
            disconnect_button,
            connect_error,
            credential_label,
            connect_status,
            new_connection_button,
            sessions_group,
            sessions_list,
            share_idle,
            share_active,
            share_id,
            share_password,
            reveal_password,
            share_status,
            share_error,
            share_button,
            share_spinner,
            host_indicator,
            host_paused,
            host_clipboard,
            host_chat,
            recent_group,
            recent_list,
            updating: Cell::new(false),
            request_dialog: RefCell::new(None),
            host_allow: RefCell::new(None),
            answered_request: Cell::new(None),
            side_switch_dialog: RefCell::new(None),
            #[cfg(feature = "captcha")]
            captcha_window: RefCell::new(None),
            host_chat_split,
            host_chat_panel,
        });
        let weak = Rc::downgrade(&this);
        this.outdated_banner.connect_button_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                open_uri(Some(&this.window), crate::update::RELEASES_PAGE);
            }
        });
        // The flag is set by any registration, viewer or host; checking it is
        // one atomic load, so a slow poll beats wiring an event through both.
        let weak = Rc::downgrade(&this);
        glib::timeout_add_seconds_local(3, move || {
            let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
            if ultraviewer_protocol::server_reports_outdated_client() {
                this.outdated_banner.set_revealed(true);
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
        let weak = Rc::downgrade(&this);
        this.update_banner.connect_button_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                let url = this.update_url.borrow().clone();
                open_uri(Some(&this.window), &url);
            }
        });
        let compact = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 1100.0, adw::LengthUnit::Sp));
        let weak = Rc::downgrade(&this);
        compact.connect_apply(move |_| {
            if let Some(this) = weak.upgrade() {
                this.set_compact_toolbar(true);
            }
        });
        let weak = Rc::downgrade(&this);
        compact.connect_unapply(move |_| {
            if let Some(this) = weak.upgrade() {
                this.set_compact_toolbar(false);
            }
        });
        this.window.add_breakpoint(compact);
        let weak = Rc::downgrade(&this);
        this.stack.connect_visible_child_name_notify(move |_| {
            if let Some(this) = weak.upgrade() {
                this.main_window_focus_changed();
            }
        });
        this.build_session_page();
        this.wire(&copy_id, &copy_password, &new_password, &clear_history);
        this.refresh_viewer();
        this.refresh_hosting();
        this.refresh_recent();
        this.id_entry.grab_focus();
        this
    }

    /// The session being set up or shown on the home page.
    pub fn viewer(&self) -> Rc<ViewerModel> {
        self.viewer.borrow().clone()
    }

    /// Session windows have their own breakpoint; this covers the page that
    /// is still in the main window.
    fn set_compact_toolbar(&self, compact: bool) {
        self.compact_toolbar.set(compact);
        if let Some(page) = self.session.borrow().as_ref() {
            for label in &page.compact_labels {
                label.set_visible(!compact);
            }
        }
    }

    /// Text copied on this computer goes only to the session last used, so a
    /// copy made while helping one customer never reaches another. Focus
    /// moving to another app (to copy something) keeps that session.
    fn set_clipboard_owner(&self, owner: &Rc<ViewerModel>) {
        let current = self.viewer();
        current.tools.set_foreground(Rc::ptr_eq(&current, owner));
        for detached in self.detached.borrow().iter() {
            detached.model.tools.set_foreground(Rc::ptr_eq(&detached.model, owner));
        }
    }

    fn main_window_focus_changed(&self) {
        if self.window.is_active() && self.stack.visible_child_name().as_deref() == Some("session") {
            self.set_clipboard_owner(&self.viewer());
        }
    }

    /// Sessions still running behind the current one.
    pub fn detached_viewers(&self) -> Vec<Rc<ViewerModel>> {
        self.detached.borrow().iter().map(|d| d.model.clone()).collect()
    }

    fn command_port_provider(self: &Rc<Self>) -> CommandPortProvider {
        let hosting = Rc::downgrade(&self.hosting);
        Rc::new(move || hosting.upgrade().and_then(|h| h.command_port()))
    }

    /// Refreshes the home page when `model` changes: the current session
    /// drives the connect card, the others only appear in the session list.
    fn bind_viewer(self: &Rc<Self>, model: &Rc<ViewerModel>) {
        let weak = Rc::downgrade(self);
        let model_weak = Rc::downgrade(model);
        model.connect_changed(move |change| {
            if change != Change::State {
                return;
            }
            let (Some(this), Some(model)) = (weak.upgrade(), model_weak.upgrade()) else { return };
            if Rc::ptr_eq(&model, &this.viewer()) {
                this.refresh_viewer();
            } else {
                this.detached_changed(&model);
            }
        });
    }

    /// Moves the connected session into a window of its own (it keeps
    /// running) and gets the main window ready for the next connection.
    fn detach_current(self: &Rc<Self>) {
        let old = self.viewer();
        if old.phase() != Phase::Connected {
            return;
        }
        let Some(page) = self.session.borrow_mut().take() else { return };
        old.release_remote_input();
        old.clear_command_port_provider();
        self.detached_counter.set(self.detached_counter.get() + 1);
        if self.window.is_fullscreen() {
            self.window.unfullscreen();
        }
        self.stack.remove(&page.root);
        let window = self.session_window(&old, &page);
        self.detached.borrow_mut().push(Detached { model: old.clone(), page, window: window.clone() });

        let fresh = ViewerModel::new();
        fresh.set_command_port_provider(self.command_port_provider());
        *self.viewer.borrow_mut() = fresh.clone();
        self.bind_viewer(&fresh);
        self.build_session_page();
        self.stack.set_visible_child_name("home");
        self.set_clipboard_owner(&old);
        self.refresh_viewer();
        self.refresh_sessions();
        window.present();
    }

    /// A window holding one connected session. Closing it ends that session.
    fn session_window(self: &Rc<Self>, model: &Rc<ViewerModel>, page: &Rc<SessionPage>) -> adw::ApplicationWindow {
        let title = model.info().map(|i| i.title()).unwrap_or_else(|| format_id(&model.partner_id()));
        let window = adw::ApplicationWindow::builder()
            .title(format!("{title} - LinuxViewer"))
            .default_width(1280)
            .default_height(800)
            .build();
        if let Some(app) = self.window.application() {
            window.set_application(Some(&app));
        }
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&page.root));
        // A title bar with the window buttons (minimize, maximize, close);
        // the session toolbar below it stays the page's own.
        let heading = adw::WindowTitle::new(&title, "LinuxViewer");
        window.bind_property("title", &heading, "title")
            .transform_to(|_, title: Option<String>| title.map(|t| t.trim_end_matches(" - LinuxViewer").to_string()))
            .build();
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&heading));
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&toasts));
        window.set_content(Some(&view));
        // Full screen shows only the remote computer.
        let bars = view.clone();
        window.connect_fullscreened_notify(move |window| bars.set_reveal_top_bars(!window.is_fullscreen()));
        // Open as large as possible, as UltraViewer does.
        window.maximize();

        // Narrow windows hide the toolbar labels, per window.
        let compact = adw::Breakpoint::new(adw::BreakpointCondition::new_length(adw::BreakpointConditionLengthType::MaxWidth, 1100.0, adw::LengthUnit::Sp));
        for label in &page.compact_labels {
            label.set_visible(true);
            compact.add_setter(label, "visible", Some(&false.to_value()));
        }
        window.add_breakpoint(compact);

        let fullscreen = gio::SimpleAction::new("fullscreen", None);
        let w = window.clone();
        fullscreen.connect_activate(move |_, _| {
            if w.is_fullscreen() {
                w.unfullscreen();
            } else {
                w.fullscreen();
            }
        });
        window.add_action(&fullscreen);

        let weak = Rc::downgrade(self);
        let owner = Rc::downgrade(model);
        window.connect_is_active_notify(move |window| {
            let (Some(this), Some(model)) = (weak.upgrade(), owner.upgrade()) else { return };
            if window.is_active() {
                this.set_clipboard_owner(&model);
            } else {
                model.release_remote_input();
            }
        });
        let closing = Rc::downgrade(model);
        window.connect_close_request(move |window| {
            // Hidden now; destroyed once the session has said goodbye.
            window.set_visible(false);
            if let Some(model) = closing.upgrade() {
                model.disconnect();
            }
            glib::Propagation::Stop
        });
        window
    }

    /// A session that is no longer the current one changed state.
    fn detached_changed(self: &Rc<Self>, model: &Rc<ViewerModel>) {
        if !matches!(model.phase(), Phase::Disconnected | Phase::Idle) {
            if let (Some(entry), Some(info)) = (self.detached.borrow().iter().find(|d| Rc::ptr_eq(&d.model, model)), model.info()) {
                entry.window.set_title(Some(&format!("{} - LinuxViewer", info.title())));
            }
            self.refresh_sessions();
            return;
        }
        // Remove the page after the model has finished notifying it.
        let this = self.clone();
        let model = model.clone();
        glib::idle_add_local_once(move || {
            let removed = {
                let mut detached = this.detached.borrow_mut();
                detached.iter().position(|d| Rc::ptr_eq(&d.model, &model)).map(|index| detached.remove(index))
            };
            let Some(entry) = removed else { return };
            entry.window.destroy();
            let mut text = format!("{}: {}", format_id(&model.partner_id()), model.status());
            if let Some(error) = model.error() {
                text.push(' ');
                text.push_str(&error);
            }
            this.toast(&text);
            this.refresh_sessions();
        });
    }

    fn refresh_sessions(self: &Rc<Self>) {
        while let Some(child) = self.sessions_list.first_child() {
            self.sessions_list.remove(&child);
        }
        let entries: Vec<(Rc<ViewerModel>, adw::ApplicationWindow)> = self.detached.borrow().iter().map(|d| (d.model.clone(), d.window.clone())).collect();
        self.sessions_group.set_visible(!entries.is_empty());
        for (model, window) in entries {
            let row = adw::ActionRow::new();
            row.set_title(&model.info().map(|i| i.title()).unwrap_or_else(|| format_id(&model.partner_id())));
            row.set_subtitle(&model.status());
            let icon = gtk::Image::from_icon_name("computer-symbolic");
            icon.set_pixel_size(24);
            icon.add_css_class("card-badge");
            icon.add_css_class("accent-blue");
            row.add_prefix(&icon);
            let open = gtk::Button::with_label(&tr("Open"));
            open.add_css_class("flat");
            open.set_valign(gtk::Align::Center);
            let close = gtk::Button::with_label(&tr("Disconnect"));
            close.add_css_class("flat");
            close.set_valign(gtk::Align::Center);
            row.add_suffix(&open);
            row.add_suffix(&close);
            open.connect_clicked(move |_| window.present());
            close.connect_clicked(move |_| model.disconnect());
            self.sessions_list.append(&row);
        }
    }

    pub fn toast(&self, text: &str) {
        let toast = adw::Toast::new(text);
        toast.set_timeout(4);
        self.toasts.add_toast(toast);
    }

    fn build_session_page(self: &Rc<Self>) {
        let model = self.viewer();
        let weak = Rc::downgrade(self);
        let home_model = model.clone();
        let on_home: Rc<dyn Fn()> = Rc::new(move || {
            home_model.release_remote_input();
            if let Some(this) = weak.upgrade() {
                this.stack.set_visible_child_name("home");
                this.window.present();
            }
        });
        // Toasts go to the window the page is in: the main window while
        // connecting, the session's own window afterwards.
        let page_root: Rc<RefCell<glib::WeakRef<gtk::Widget>>> = Rc::new(RefCell::new(glib::WeakRef::new()));
        let weak = Rc::downgrade(self);
        let root = page_root.clone();
        let toast: Rc<dyn Fn(String)> = Rc::new(move |text| {
            let overlay = root.borrow().upgrade().and_then(|w| w.ancestor(adw::ToastOverlay::static_type())).and_downcast::<adw::ToastOverlay>();
            match (overlay, weak.upgrade()) {
                (Some(overlay), _) => {
                    let toast = adw::Toast::new(&text);
                    toast.set_timeout(4);
                    overlay.add_toast(toast);
                }
                (None, Some(this)) => this.toast(&text),
                (None, None) => {}
            }
        });
        let weak = Rc::downgrade(self);
        let switch_model = model.clone();
        let on_switch_sides: Rc<dyn Fn()> = Rc::new(move || {
            if let Some(this) = weak.upgrade() {
                this.request_side_switch(&switch_model);
            }
        });
        let page = SessionPage::new(model, on_home, toast, on_switch_sides);
        page_root.borrow().set(Some(page.root.upcast_ref::<gtk::Widget>()));
        self.stack.add_named(&page.root, Some("session"));
        for label in &page.compact_labels {
            label.set_visible(!self.compact_toolbar.get());
        }
        *self.session.borrow_mut() = Some(page);
    }

    /// Starts sharing if needed, then sends this computer's ID and password
    /// to the connected peer so it can connect back (UltraViewer command 54).
    fn request_side_switch(self: &Rc<Self>, model: &Rc<ViewerModel>) {
        if model.phase() != Phase::Connected {
            return;
        }
        let model = model.clone();
        let peer = model.info().map(|i| i.partner_id);
        if !self.hosting.is_running() {
            self.hosting.start();
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            for _ in 0..120 {
                if model.phase() != Phase::Connected || model.info().map(|i| i.partner_id) != peer {
                    return;
                }
                if let Some(id) = this.hosting.identifier() {
                    let password = this.hosting.password();
                    if !password.is_empty() {
                        if let Ok(message) = ultraviewer_protocol::RemoteControlCommands::side_switch(&id, &password) {
                            model.send_commands(vec![message], false);
                        }
                        return;
                    }
                }
                if this.hosting.phase() == HostPhase::Failed {
                    return;
                }
                glib::timeout_future(std::time::Duration::from_millis(250)).await;
            }
        });
    }

    pub fn apply_settings(self: &Rc<Self>) {
        if let Some(page) = self.session.borrow().as_ref() {
            page.apply_settings();
        }
        for detached in self.detached.borrow().iter() {
            detached.page.apply_settings();
        }
        self.refresh_recent();
    }

    fn local_screen_size(&self) -> (i32, i32) {
        let display = gtk::prelude::WidgetExt::display(&self.window);
        let monitor = self
            .window
            .surface()
            .and_then(|surface| display.monitor_at_surface(&surface))
            .or_else(|| display.monitors().item(0).and_then(|m| m.downcast::<gdk::Monitor>().ok()));
        match monitor {
            Some(monitor) => {
                let geometry = monitor.geometry();
                let scale = monitor.scale();
                ((f64::from(geometry.width()) * scale) as i32, (f64::from(geometry.height()) * scale) as i32)
            }
            None => (1920, 1080),
        }
    }

    fn connect(self: &Rc<Self>) {
        self.viewer().set_partner_id(&self.id_entry.text());
        self.viewer().set_password(&self.password_entry.text());
        let size = self.local_screen_size();
        self.viewer().connect(size);
        // The model has taken the password; clear the field without echoing.
        self.updating.set(true);
        self.password_entry.set_text("");
        self.updating.set(false);
    }

    fn wire(self: &Rc<Self>, copy_id: &gtk::Button, copy_password: &gtk::Button, new_password: &gtk::Button, clear_history: &gtk::Button) {
        let weak = Rc::downgrade(self);
        self.id_entry.connect_changed(move |entry| {
            if let Some(this) = weak.upgrade() {
                if !this.updating.get() {
                    this.viewer().set_partner_id(&entry.text());
                    this.viewer().clear_error();
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.id_entry.connect_activate(move |_| {
            if let Some(this) = weak.upgrade() {
                this.password_entry.grab_focus();
            }
        });
        let weak = Rc::downgrade(self);
        self.password_entry.connect_changed(move |entry| {
            if let Some(this) = weak.upgrade() {
                if !this.updating.get() {
                    this.viewer().set_password(&entry.text());
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.password_entry.connect_activate(move |_| {
            if let Some(this) = weak.upgrade() {
                this.connect();
            }
        });
        let weak = Rc::downgrade(self);
        self.connect_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.connect();
            }
        });
        let weak = Rc::downgrade(self);
        self.open_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.stack.set_visible_child_name("session");
            }
        });
        let weak = Rc::downgrade(self);
        self.disconnect_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.viewer().disconnect();
            }
        });
        let weak = Rc::downgrade(self);
        self.new_connection_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.detach_current();
            }
        });
        self.remember.connect_toggled(|check| {
            let active = check.is_active();
            settings::update(|s| s.remember_password = active);
        });

        self.bind_viewer(&self.viewer());

        // Sharing.
        let weak = Rc::downgrade(self);
        self.share_button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                if this.hosting.is_running() {
                    this.hosting.stop();
                } else {
                    this.hosting.start();
                }
            }
        });
        let weak = Rc::downgrade(self);
        copy_id.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                if let Some(id) = this.hosting.identifier() {
                    this.window.clipboard().set_text(&id);
                    this.toast(&tr("Copy ID"));
                }
            }
        });
        let weak = Rc::downgrade(self);
        copy_password.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.window.clipboard().set_text(&this.hosting.password());
                this.toast(&tr("Copy password"));
            }
        });
        let hosting = self.hosting.clone();
        new_password.connect_clicked(move |_| hosting.reset_password());
        let weak = Rc::downgrade(self);
        self.reveal_password.connect_toggled(move |_| {
            if let Some(this) = weak.upgrade() {
                this.refresh_hosting();
            }
        });
        let weak = Rc::downgrade(self);
        self.hosting.connect_changed(move || {
            if let Some(this) = weak.upgrade() {
                this.refresh_hosting();
            }
        });
        let weak = Rc::downgrade(self);
        self.host_chat.connect_toggled(move |toggle| {
            if let Some(this) = weak.upgrade() {
                this.host_chat_split.set_show_sidebar(toggle.is_active());
                if toggle.is_active() {
                    this.viewer().release_remote_input();
                    this.hosting.tools.mark_read();
                    this.host_chat_panel.focus_entry();
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.hosting.tools.connect_changed(move || {
            if let Some(this) = weak.upgrade() {
                if this.host_chat.is_active() {
                    this.hosting.tools.mark_read();
                }
                if this.hosting.tools.unread() > 0 {
                    this.host_chat.add_css_class("accent");
                } else {
                    this.host_chat.remove_css_class("accent");
                }
            }
        });
        // A side switch connects this computer to the same peer.
        let weak = Rc::downgrade(self);
        *self.hosting.on_side_switch.borrow_mut() = Some(Rc::new(move |id, password| {
            let Some(this) = weak.upgrade() else { return };
            this.viewer().disconnect();
            this.viewer().set_partner_id(&id);
            this.viewer().set_password(&password);
            let size = this.local_screen_size();
            this.viewer().connect(size);
        }));
        let weak = Rc::downgrade(self);
        clear_history.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.viewer().clear_recent();
            }
        });
        self.viewer().set_command_port_provider(self.command_port_provider());

        // Host indicator menu actions.
        let actions = gio::SimpleActionGroup::new();
        let allow = gio::SimpleAction::new_stateful("allow-control", None, &false.to_variant());
        let hosting = self.hosting.clone();
        allow.connect_activate(move |action, _| {
            let next = !action.state().and_then(|s| s.get::<bool>()).unwrap_or(false);
            hosting.set_control_allowed(next);
        });
        actions.add_action(&allow);
        *self.host_allow.borrow_mut() = Some(allow.clone());
        let end = gio::SimpleAction::new("end", None);
        let hosting = self.hosting.clone();
        end.connect_activate(move |_, _| hosting.end_viewer());
        actions.add_action(&end);
        let pause = gio::SimpleAction::new("pause", None);
        let hosting = self.hosting.clone();
        pause.connect_activate(move |_, _| hosting.stop());
        actions.add_action(&pause);
        self.window.insert_action_group("host", Some(&actions));

        // Release remote input when the window loses focus.
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |window| {
            if let Some(this) = weak.upgrade() {
                if !window.is_active() {
                    this.viewer().release_remote_input();
                }
                this.main_window_focus_changed();
            }
        });
        // Window actions.
        let fullscreen = gio::SimpleAction::new("fullscreen", None);
        let window = self.window.clone();
        fullscreen.connect_activate(move |_, _| {
            if window.is_fullscreen() {
                window.unfullscreen();
            } else {
                window.fullscreen();
            }
        });
        self.window.add_action(&fullscreen);
    }

    fn refresh_viewer(self: &Rc<Self>) {
        self.refresh_captcha();
        self.updating.set(true);
        let phase = self.viewer().phase();
        let active = self.viewer().is_session_active();
        let id = self.viewer().partner_id();
        if !active && normalize_id(&self.id_entry.text()) != id {
            self.id_entry.set_text(&id);
        }
        if !active && self.password_entry.text() != self.viewer().password() {
            self.password_entry.set_text(&self.viewer().password());
        }
        self.id_entry.set_visible(!active);
        self.id_display.set_visible(active);
        self.id_display.set_text(&format_id(&self.viewer().info().map(|i| i.partner_id).unwrap_or(id)));
        self.password_entry.set_visible(!active);
        self.password_display.set_visible(active);
        self.connect_button.set_visible(!active);
        self.open_button.set_visible(active);
        self.disconnect_button.set_visible(active);
        self.new_connection_button.set_visible(phase == Phase::Connected);
        self.open_button.set_sensitive(phase == Phase::Connected || phase == Phase::Connecting);
        set_error(&self.connect_error, self.viewer().error());
        match self.viewer().credential_message() {
            Some(message) => {
                self.credential_label.set_text(&message);
                self.credential_label.set_visible(true);
            }
            None => self.credential_label.set_visible(false),
        }
        self.connect_status.set_text(&if active { self.viewer().status() } else { tr("Turn on Control in the session toolbar to use the keyboard and mouse.") });
        // Show the session when a connection starts; return home when it ends.
        match phase {
            Phase::Connecting => {
                if self.stack.visible_child_name().as_deref() != Some("session") {
                    self.stack.set_visible_child_name("session");
                }
            }
            Phase::Disconnected | Phase::Idle => {
                if self.stack.visible_child_name().as_deref() == Some("session") {
                    self.stack.set_visible_child_name("home");
                    if self.window.is_fullscreen() {
                        self.window.unfullscreen();
                    }
                }
            }
            Phase::Connected => {
                // Connected: give the session its own window, as UltraViewer
                // does, and free the main window for the next connection.
                let this = self.clone();
                glib::idle_add_local_once(move || this.detach_current());
            }
        }
        self.updating.set(false);
        self.refresh_recent();
    }

    fn refresh_recent(self: &Rc<Self>) {
        while let Some(child) = self.recent_list.first_child() {
            self.recent_list.remove(&child);
        }
        let recent = self.viewer().recent_partners();
        self.recent_group.set_visible(!recent.is_empty() && settings::get().remember_partners);
        for id in recent {
            let row = adw::ActionRow::new();
            row.set_title(&format_id(&id));
            row.add_css_class("recent-row");
            row.set_subtitle(&tr("Remote computer"));
            let icon = gtk::Image::from_icon_name("computer-symbolic");
            icon.set_pixel_size(24);
            icon.add_css_class("card-badge");
            icon.add_css_class("accent-blue");
            row.add_prefix(&icon);
            let select = gtk::Button::with_label(&tr("Select"));
            select.add_css_class("flat");
            select.set_valign(gtk::Align::Center);
            let remove = gtk::Button::from_icon_name("user-trash-symbolic");
            remove.add_css_class("flat");
            remove.set_valign(gtk::Align::Center);
            remove.set_tooltip_text(Some(&tr("Remove from history")));
            row.add_suffix(&select);
            row.add_suffix(&remove);
            row.set_activatable_widget(Some(&select));
            let weak = Rc::downgrade(self);
            let chosen = id.clone();
            select.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.viewer().select_recent(&chosen);
                    this.password_entry.grab_focus();
                }
            });
            let weak = Rc::downgrade(self);
            remove.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.viewer().remove_recent(&id);
                }
            });
            self.recent_list.append(&row);
        }
    }

    #[cfg(not(feature = "captcha"))]
    fn refresh_captcha(self: &Rc<Self>) {}

    /// Sharing and connecting each register on their own connection; their
    /// challenges are shown one at a time and each token goes back to the
    /// registration that asked for it.
    #[cfg(feature = "captcha")]
    fn refresh_captcha(self: &Rc<Self>) {
        if self.captcha_window.borrow().is_some() {
            return;
        }
        let (sharing, challenge) = match (self.hosting.captcha(), self.viewer().captcha()) {
            (Some(challenge), _) => (true, challenge),
            (None, Some(challenge)) => (false, challenge),
            (None, None) => return,
        };
        let weak = Rc::downgrade(self);
        let window = captcha::present(&self.window, &challenge, move |token| {
            let Some(this) = weak.upgrade() else { return };
            if sharing {
                this.hosting.solve_captcha(token);
            } else {
                this.viewer().solve_captcha(token);
            }
        });
        let weak = Rc::downgrade(self);
        window.connect_close_request(move |_| {
            if let Some(this) = weak.upgrade() {
                this.captcha_window.borrow_mut().take();
                // After a solved captcha the challenge is already gone.
                if sharing {
                    this.hosting.dismiss_captcha();
                } else {
                    this.viewer().dismiss_captcha();
                }
                // Show a challenge that is still waiting, if any.
                let next = this.clone();
                glib::idle_add_local_once(move || next.refresh_captcha());
            }
            glib::Propagation::Proceed
        });
        *self.captcha_window.borrow_mut() = Some(window);
    }

    fn refresh_hosting(self: &Rc<Self>) {
        self.refresh_captcha();
        let hosting = &self.hosting;
        let phase = hosting.phase();
        let running = hosting.is_running();
        let id = hosting.identifier();
        self.share_idle.set_visible(!running || id.is_none());
        self.share_active.set_visible(running && id.is_some());
        self.share_id.set_text(&id.as_deref().map(format_id).unwrap_or_default());
        let revealed = self.reveal_password.is_active();
        self.share_password.set_text(&if revealed { hosting.password() } else { "••••••••".into() });
        self.reveal_password.set_tooltip_text(Some(&if revealed { tr("Hide") } else { tr("Show") }));
        self.share_status.set_text(&hosting.status());
        self.share_spinner.set_visible(phase == HostPhase::Registering || hosting.is_approving() || (phase == HostPhase::Ready && hosting.is_reconnecting()));
        set_error(&self.share_error, hosting.error());
        let content = adw::ButtonContent::new();
        content.set_can_shrink(true);
        if running {
            content.set_icon_name("media-playback-stop-symbolic");
            content.set_label(&tr("Stop sharing"));
            self.share_button.remove_css_class("share-action");
        } else {
            content.set_icon_name("network-wireless-symbolic");
            content.set_label(&if phase == HostPhase::Failed { tr("Try sharing again") } else { tr("Start sharing this computer") });
            self.share_button.add_css_class("share-action");
        }
        self.share_button.set_child(Some(&content));

        // Header indicator.
        let sharing = phase == HostPhase::Sharing;
        self.host_indicator.set_visible(sharing);
        self.host_clipboard.set_visible(sharing);
        self.host_chat.set_visible(sharing);
        if !sharing && self.host_chat.is_active() {
            self.host_chat.set_active(false);
        }
        self.host_paused.set_visible(!sharing);
        self.host_paused.set_text(&if running { tr("Incoming access on") } else { tr("Incoming access paused") });
        if sharing {
            let viewer = hosting.viewer();
            let name = viewer.as_ref().and_then(|v| v.display_name.clone()).or_else(|| viewer.as_ref().map(|v| format_id(&v.viewer_id))).unwrap_or_else(|| tr("Another computer"));
            self.host_chat_panel.set_peer_name(&name);
            let menu = gio::Menu::new();
            let info = gio::Menu::new();
            info.append(Some(&trf("Viewing: {}", &[&name])), Some("host.noop"));
            menu.append_section(None, &info);
            let controls = gio::Menu::new();
            controls.append(Some(&tr("Allow control of this computer")), Some("host.allow-control"));
            menu.append_section(None, &controls);
            let end = gio::Menu::new();
            end.append(Some(&tr("End incoming session")), Some("host.end"));
            end.append(Some(&tr("Pause incoming access")), Some("host.pause"));
            menu.append_section(None, &end);
            self.host_indicator.set_menu_model(Some(&menu));
            let label = adw::ButtonContent::new();
            label.set_icon_name("network-wireless-signal-excellent-symbolic");
            label.set_label(&if hosting.is_ending_viewer() { tr("Ending the incoming session…") } else { tr("Screen shared") });
            self.host_indicator.set_child(Some(&label));
            if let Some(action) = self.host_allow.borrow().as_ref() {
                action.set_state(&hosting.allows_control().to_variant());
            }
        }

        // Incoming request dialog.
        let pending = hosting.pending_request();
        let showing = self.request_dialog.borrow().is_some();
        match (pending, showing) {
            (Some(request), false) if self.answered_request.get() != Some(request.id) => self.show_request(&request),
            (None, true) => {
                if let Some(dialog) = self.request_dialog.borrow_mut().take() {
                    dialog.force_close();
                }
            }
            _ => {}
        }
        if let Some(dialog) = self.request_dialog.borrow().as_ref() {
            let approving = hosting.is_approving();
            dialog.set_response_enabled("view", !approving);
            dialog.set_response_enabled("control", !approving);
        }
        let switch = hosting.pending_side_switch();
        let showing = self.side_switch_dialog.borrow().is_some();
        match (switch, showing) {
            (Some(_), false) => self.show_side_switch(),
            (None, true) => {
                if let Some(dialog) = self.side_switch_dialog.borrow_mut().take() {
                    dialog.force_close();
                }
            }
            _ => {}
        }
    }

    fn show_request(self: &Rc<Self>, request: &ultraviewer_protocol::host::IncomingRequest) {
        let name = request.display_name.clone().map(|n| format!("{n} ({})", format_id(&request.viewer_id))).unwrap_or_else(|| format_id(&request.viewer_id));
        let dialog = adw::AlertDialog::new(Some(&tr("Incoming connection")), Some(&trf("{} wants to access this computer.", &[&name])));
        dialog.set_body(&format!(
            "{}\n\n{}",
            trf("{} wants to access this computer.", &[&name]),
            tr("Allow viewing shares your screen. Allow control also gives access to your mouse and keyboard.")
        ));
        dialog.add_response("decline", &tr("Decline"));
        dialog.add_response("view", &tr("Allow viewing"));
        dialog.add_response("control", &tr("Allow control"));
        dialog.set_response_appearance("decline", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("control", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("view"));
        dialog.set_close_response("decline");
        #[cfg(feature = "gtk_4_16")]
        dialog.set_prefer_wide_layout(true);
        let request_id = request.id;
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            let Some(this) = weak.upgrade() else { return };
            this.request_dialog.borrow_mut().take();
            this.answered_request.set(Some(request_id));
            match response {
                "view" => this.hosting.approve(false),
                "control" => this.hosting.approve(true),
                _ => this.hosting.decline(),
            }
        });
        // Approving keeps the dialog open until the session starts.
        dialog.connect_closed({
            let weak = Rc::downgrade(self);
            move |_| {
                if let Some(this) = weak.upgrade() {
                    this.request_dialog.borrow_mut().take();
                }
            }
        });
        *self.request_dialog.borrow_mut() = Some(dialog.clone());
        self.window.present();
        dialog.present(Some(&self.window));
    }

    fn show_side_switch(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::new(
            Some(&tr("The other computer wants to switch control sides.")),
            Some(&tr("End this incoming session and connect to the same computer? Control will stay off until you enable it.")),
        );
        dialog.add_response("decline", &tr("Decline"));
        dialog.add_response("connect", &tr("Connect to it"));
        dialog.set_response_appearance("connect", adw::ResponseAppearance::Suggested);
        dialog.set_close_response("decline");
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            let Some(this) = weak.upgrade() else { return };
            this.side_switch_dialog.borrow_mut().take();
            if response == "connect" {
                this.hosting.approve_side_switch();
            } else {
                this.hosting.decline_side_switch();
            }
        });
        *self.side_switch_dialog.borrow_mut() = Some(dialog.clone());
        dialog.present(Some(&self.window));
    }

    pub fn models(&self) -> (Rc<ViewerModel>, Rc<HostingModel>) {
        (self.viewer(), self.hosting.clone())
    }

    /// Reveals the banner above the home page that links to `release`.
    pub fn show_update(&self, release: &crate::update::Release) {
        *self.update_url.borrow_mut() = release.url.clone();
        self.update_banner.set_title(&trf("LinuxViewer {} is available.", &[&release.version]));
        self.update_banner.set_revealed(true);
    }

    /// A desktop notification that opens the release page when clicked.
    pub fn notify_update(&self, release: &crate::update::Release) {
        let Some(app) = self.window.application() else { return };
        let notification = gio::Notification::new(&trf("LinuxViewer {} is available", &[&release.version]));
        notification.set_body(Some(&tr("Open the release page to download the new version.")));
        notification.set_icon(&gio::ThemedIcon::new(crate::APP_ID));
        notification.set_default_action_and_target_value("app.open-update", Some(&release.url.to_variant()));
        app.send_notification(Some("update"), &notification);
    }
}

pub use super::dialogs::{open_uri, present_about, present_preferences};
