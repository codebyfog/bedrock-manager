use crate::{activity::Activity, engine, native};
use adw::prelude::*;
use gtk::{gio, glib};
use std::rc::Rc;

pub fn show(activity: &Activity, refresh_status: Rc<dyn Fn()>) {
    let Some(window) = activity.window.upgrade() else { return };
    let dialog = adw::Dialog::builder()
        .title("Installed Versions")
        .content_width(480)
        .content_height(340)
        .build();
    let layout = adw::ToolbarView::new();
    layout.add_top_bar(&adw::HeaderBar::new());
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);
    let message = gtk::Label::new(Some("Checking installed versions…"));
    message.set_wrap(true);
    content.append(&message);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&content)
        .build();
    layout.set_content(Some(&scroll));
    dialog.set_child(Some(&layout));
    dialog.present(Some(&window));

    let activity = activity.clone();
    glib::spawn_future_local(async move {
        let builds = match gio::spawn_blocking(native::installed_versions).await {
            Ok(Ok(builds)) => builds,
            Ok(Err(error)) => {
                message.set_label(&format!("Could not read installations: {error}"));
                return;
            }
            Err(_) => {
                message.set_label("Could not read installations.");
                return;
            }
        };
        if builds.is_empty() {
            message.set_label("No versions installed. Choose a version in Installation to get started.");
            return;
        }
        message.set_visible(false);
        let group = adw::PreferencesGroup::new();
        content.append(&group);
        for build in builds {
            let edition = if build.edition == "preview" { "Preview" } else { "Stable" };
            let size = glib::format_size(build.bytes);
            let subtitle = if build.active {
                format!("{edition} · {size} · Active")
            } else {
                format!("{edition} · {size}")
            };
            let row = adw::ActionRow::builder()
                .title(build.version.as_str())
                .subtitle(subtitle.as_str())
                .build();
            if !build.active {
                let activate = gtk::Button::with_label("Use");
                activate.set_valign(gtk::Align::Center);
                let args = engine::words(&["activate", &build.edition, &build.version]);
                activate.connect_clicked(glib::clone!(
                    #[weak] dialog,
                    #[strong] activity,
                    #[strong] refresh_status,
                    move |_| {
                        dialog.close();
                        let refresh = refresh_status.clone();
                        activity.run("Switch Version", args.clone(), |_| {}, move || refresh());
                    }
                ));
                row.add_suffix(&activate);
            }
            let remove = gtk::Button::with_label("Remove");
            remove.set_valign(gtk::Align::Center);
            let args = engine::words(&["remove", &build.edition, &build.version]);
            remove.connect_clicked(glib::clone!(
                #[weak] dialog,
                #[strong] activity,
                #[strong] refresh_status,
                move |button| {
                    let body = if build.active {
                        "Game files will be deleted. Your worlds and packs will be kept. Choose another installed version or install one before playing again."
                    } else {
                        "Game files will be deleted. Your worlds and packs will be kept."
                    };
                    let confirm = adw::AlertDialog::builder()
                        .heading(format!("Remove {edition} {}?", build.version))
                        .body(body)
                        .build();
                    confirm.add_response("cancel", "Cancel");
                    confirm.add_response("remove", "Remove");
                    confirm.set_default_response(Some("cancel"));
                    confirm.set_close_response("cancel");
                    confirm.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
                    let args = args.clone();
                    confirm.connect_response(Some("remove"), glib::clone!(
                        #[weak] dialog,
                        #[strong] activity,
                        #[strong] refresh_status,
                        move |_, _| {
                            dialog.close();
                            let refresh = refresh_status.clone();
                            activity.run("Remove Version", args.clone(), |_| {}, move || refresh());
                        }
                    ));
                    confirm.present(Some(button));
                }
            ));
            row.add_suffix(&remove);
            group.add(&row);
        }
    });
}
