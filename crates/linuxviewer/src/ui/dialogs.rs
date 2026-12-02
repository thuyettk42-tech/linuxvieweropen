//! About, preferences and URI-opening dialogs of the main window.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use super::window::MainWindow;
use crate::i18n::{tr, trf};
use crate::settings;

/// Opens `uri` with the desktop's default handler.
pub fn open_uri(parent: Option<&adw::ApplicationWindow>, uri: &str) {
    gtk::UriLauncher::new(uri).launch(parent, gio::Cancellable::NONE, |result| {
        if let Err(error) = result {
            log::warn!("could not open the release page: {error}");
        }
    });
}

pub fn present_about(parent: &impl IsA<gtk::Widget>) {
    let about = adw::AboutDialog::builder()
        .application_name(tr("LinuxViewer"))
        .application_icon(crate::APP_ID)
        .version(env!("CARGO_PKG_VERSION"))
        .comments(format!(
            "{}\n\n{}",
            tr("An independent Linux client for UltraViewer interoperability, ported from MacViewer by thehieucf."),
            tr("LinuxViewer is an independent implementation and not an official UltraViewer product. Only connect to computers you are authorized to access.")
        ))
        .license_type(gtk::License::MitX11)
        .website("https://github.com/thuyettk42-tech/linuxvieweropen")
        .issue_url("https://github.com/thuyettk42-tech/linuxvieweropen/issues")
        .developer_name("thehieucf")
        .developers(["thehieucf https://github.com/thehieucf"])
        .build();
    about.add_credit_section(Some(&tr("Ported from")), &["MacViewer https://github.com/DeanOpen/MacViewer"]);
    about.add_link("UltraViewer", "https://ultraviewer.net");
    about.present(Some(parent));
}

pub fn present_preferences(parent: &Rc<MainWindow>) {
    let settings_now = settings::get();
    let dialog = adw::PreferencesDialog::new();
    dialog.set_search_enabled(false);
    // libadwaita's own "Preferences" follows the system locale, not the app's.
    dialog.set_title(&tr("Settings"));
    let page = adw::PreferencesPage::new();
    page.set_title(&tr("General"));
    page.set_icon_name(Some("preferences-system-symbolic"));

    let language_group = adw::PreferencesGroup::new();
    language_group.set_title(&tr("Language"));
    let languages = gtk::StringList::new(&[&tr("System language"), "English", "Tiếng Việt"]);
    let language = adw::ComboRow::builder().title(tr("App language")).model(&languages).build();
    language.set_selected(match settings_now.language.as_str() {
        "en" => 1,
        "vi" => 2,
        _ => 0,
    });
    language_group.add(&language);
    let restart = adw::ActionRow::builder().title(tr("Restart LinuxViewer to apply the new language.")).visible(false).build();
    let restart_button = gtk::Button::with_label(&tr("Restart now"));
    restart_button.set_valign(gtk::Align::Center);
    restart_button.add_css_class("suggested-action");
    restart.add_suffix(&restart_button);
    language_group.add(&restart);
    let r = restart.clone();
    language.connect_selected_notify(move |row| {
        let value = match row.selected() {
            1 => "en",
            2 => "vi",
            _ => "system",
        };
        settings::update(|s| s.language = value.into());
        r.set_visible(true);
    });
    restart_button.connect_clicked(|button| {
        if let Some(app) = gio::Application::default() {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).spawn();
            }
            app.quit();
        }
        button.set_sensitive(false);
    });
    page.add(&language_group);

    let history = adw::PreferencesGroup::new();
    history.set_title(&tr("History"));
    history.set_description(Some(&tr("Passwords are kept separately in the system keyring.")));
    let remember = adw::SwitchRow::builder().title(tr("Remember successfully connected partner IDs")).active(settings_now.remember_partners).build();
    remember.connect_active_notify(|row| {
        let active = row.is_active();
        settings::update(|s| s.remember_partners = active);
    });
    history.add(&remember);
    let clear = adw::ActionRow::builder().title(tr("Clear recent partners")).activatable(true).build();
    let viewer = parent.viewer();
    clear.connect_activated(move |_| viewer.clear_recent());
    history.add(&clear);
    let forget = adw::ActionRow::builder().title(tr("Forget saved passwords")).activatable(true).build();
    forget.add_css_class("error");
    let weak = Rc::downgrade(parent);
    forget.connect_activated(move |_| {
        let weak = weak.clone();
        glib::spawn_future_local(async move {
            let result = crate::runtime::run(crate::credentials::remove_all()).await;
            if let Some(this) = weak.upgrade() {
                match result {
                    Ok(()) => this.toast(&tr("Saved partner passwords were removed from the keyring.")),
                    Err(error) => this.toast(&trf("Saved passwords could not be removed: {}", &[&error.to_string()])),
                }
            }
        });
    });
    history.add(&forget);
    page.add(&history);

    let screen = adw::PreferencesGroup::new();
    screen.set_title(&tr("Remote screen"));
    let smooth = adw::SwitchRow::builder().title(tr("Smooth image scaling")).active(settings_now.smooth_scaling).build();
    let weak = Rc::downgrade(parent);
    smooth.connect_active_notify(move |row| {
        let active = row.is_active();
        settings::update(|s| s.smooth_scaling = active);
        if let Some(this) = weak.upgrade() {
            this.apply_settings();
        }
    });
    screen.add(&smooth);
    let speed = adw::SpinRow::with_range(0.25, 2.0, 0.25);
    speed.set_title(&tr("Scroll speed"));
    speed.set_digits(2);
    speed.set_value(settings_now.scroll_sensitivity);
    let weak = Rc::downgrade(parent);
    speed.connect_value_notify(move |row| {
        let value = row.value();
        settings::update(|s| s.scroll_sensitivity = value);
        if let Some(this) = weak.upgrade() {
            this.apply_settings();
        }
    });
    screen.add(&speed);
    let shortcuts = adw::SwitchRow::builder()
        .title(tr("Send system shortcuts to the other computer"))
        .subtitle(tr("While controlling, Super and Alt+Tab go to the remote computer when the desktop allows it."))
        .active(settings_now.forward_system_shortcuts)
        .build();
    let weak = Rc::downgrade(parent);
    shortcuts.connect_active_notify(move |row| {
        let active = row.is_active();
        settings::update(|s| s.forward_system_shortcuts = active);
        if let Some(this) = weak.upgrade() {
            this.apply_settings();
        }
    });
    screen.add(&shortcuts);
    page.add(&screen);

    let connection = adw::PreferencesGroup::new();
    connection.set_title(&tr("Connection"));
    let clipboard = adw::SwitchRow::builder()
        .title(tr("Share clipboard with the other computer"))
        .subtitle(tr("Text copied on either computer can be pasted on the other. Applies to new sessions."))
        .active(settings_now.share_clipboard)
        .build();
    clipboard.connect_active_notify(|row| {
        let active = row.is_active();
        settings::update(|s| s.share_clipboard = active);
    });
    connection.add(&clipboard);
    let lan = adw::SwitchRow::builder()
        .title(tr("Direct connection on the local network"))
        .subtitle(tr("Uses a faster encrypted LAN path when both computers are on the same network, and falls back to the relay."))
        .active(settings_now.enable_lan_direct)
        .build();
    lan.connect_active_notify(|row| {
        let active = row.is_active();
        settings::update(|s| s.enable_lan_direct = active);
    });
    connection.add(&lan);
    let folder = adw::ActionRow::builder().title(tr("Capture folder")).subtitle(super::capture::capture_folder().display().to_string()).build();
    let choose = gtk::Button::with_label(&tr("Choose…"));
    choose.set_valign(gtk::Align::Center);
    folder.add_suffix(&choose);
    let f = folder.clone();
    let weak = Rc::downgrade(parent);
    choose.connect_clicked(move |_| {
        let Some(this) = weak.upgrade() else { return };
        let dialog = gtk::FileDialog::builder().title(tr("Capture folder")).build();
        let row = f.clone();
        dialog.select_folder(Some(&this.window), gio::Cancellable::NONE, move |result| {
            if let Ok(file) = result {
                if let Some(path) = file.path() {
                    let text = path.display().to_string();
                    settings::update(|s| s.capture_folder = Some(text.clone()));
                    row.set_subtitle(&text);
                }
            }
        });
    });
    connection.add(&folder);
    page.add(&connection);

    let updates = adw::PreferencesGroup::new();
    updates.set_title(&tr("Updates"));
    let check = adw::SwitchRow::builder()
        .title(tr("Notify about new versions"))
        .subtitle(tr("Asks GitHub at startup and every 12 hours whether a newer LinuxViewer release exists."))
        .active(settings_now.check_for_updates)
        .build();
    let weak = Rc::downgrade(parent);
    check.connect_active_notify(move |row| {
        let active = row.is_active();
        settings::update(|s| s.check_for_updates = active);
        if let (true, Some(main)) = (active, weak.upgrade()) {
            glib::spawn_future_local(async move { crate::update::check(&main).await });
        }
    });
    updates.add(&check);
    page.add(&updates);

    dialog.add(&page);
    dialog.present(Some(&parent.window));
}
