//! Small widget builders shared by the main window.

use adw::prelude::*;

pub(super) fn card(icon: &str, kicker: &str, title: &str, accent: &str) -> (gtk::Box, gtk::Box, gtk::Box) {
    let frame = gtk::Box::new(gtk::Orientation::Vertical, 0);
    frame.add_css_class("card");
    frame.add_css_class("home-card");
    frame.set_hexpand(true);
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 14);
    header.add_css_class("card-header");
    let badge = gtk::Image::from_icon_name(icon);
    badge.set_pixel_size(26);
    badge.add_css_class("card-badge");
    badge.add_css_class(accent);
    header.append(&badge);
    let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
    titles.set_valign(gtk::Align::Center);
    let kicker = gtk::Label::new(Some(kicker));
    kicker.add_css_class("card-kicker");
    kicker.add_css_class(accent);
    kicker.set_xalign(0.0);
    let title = gtk::Label::new(Some(title));
    title.add_css_class("title-4");
    title.set_xalign(0.0);
    titles.append(&kicker);
    titles.append(&title);
    header.append(&titles);
    frame.append(&header);
    frame.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let body = gtk::Box::new(gtk::Orientation::Vertical, 10);
    body.add_css_class("card-body");
    body.set_vexpand(true);
    body.set_valign(gtk::Align::Start);
    frame.append(&body);
    frame.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let footer = gtk::Box::new(gtk::Orientation::Vertical, 8);
    footer.add_css_class("card-footer");
    frame.append(&footer);
    (frame, body, footer)
}

pub(super) fn field_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("heading");
    label.set_xalign(0.0);
    label
}

pub(super) fn caption(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("caption");
    label.add_css_class("dim-label");
    label.set_xalign(0.0);
    label.set_wrap(true);
    label
}

pub(super) fn error_label() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("error");
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_visible(false);
    label
}

pub(super) fn wide_button(icon: &str, text: &str, style: &str) -> gtk::Button {
    let content = adw::ButtonContent::new();
    content.set_icon_name(icon);
    content.set_label(text);
    content.set_can_shrink(true);
    let button = gtk::Button::new();
    button.set_child(Some(&content));
    button.add_css_class("pill");
    button.add_css_class(style);
    button.set_hexpand(true);
    button
}

pub(super) fn set_error(label: &gtk::Label, text: Option<String>) {
    match text {
        Some(text) => {
            label.set_text(&text);
            label.set_visible(true);
        }
        None => label.set_visible(false),
    }
}
