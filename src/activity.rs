use crate::engine;
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::{Cell, RefCell}, ffi::OsString, rc::Rc};

#[derive(Clone)]
pub struct Activity {
    pub busy: Rc<Cell<bool>>,
    login_cancel: Rc<RefCell<Option<gio::Cancellable>>>,
    pub window: glib::WeakRef<adw::ApplicationWindow>,
    pub panel: gtk::Box,
    controls: glib::WeakRef<gtk::Box>,
    overlay: glib::WeakRef<adw::ToastOverlay>,
    heading: gtk::Label,
    summary: gtk::Label,
    icon: gtk::Image,
    login: gtk::Box,
    code: gtk::Label,
    details: gtk::Expander,
    buffer: gtk::TextBuffer,
}

fn device_code(line: &str) -> Option<&str> {
    let (_, message) = line.split_once("Microsoft sign-in → ")?;
    let (_, code) = message.split_once(" code ")?;
    let code = code.trim();
    (code.len() >= 4
        && code.len() <= 20
        && code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    .then_some(code)
}

impl Activity {
    pub fn new(
        window: &adw::ApplicationWindow,
        controls: &gtk::Box,
        overlay: &adw::ToastOverlay,
    ) -> Self {
        let heading = gtk::Label::builder()
            .label("No recent activity")
            .focusable(true)
            .wrap(true)
            .build();
        heading.set_xalign(0.0);
        heading.add_css_class("heading");
        let summary = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .build();
        summary.add_css_class("dim-label");
        let icon = gtk::Image::from_icon_name("view-list-bullet-symbolic");
        icon.set_pixel_size(18);
        let login = gtk::Box::new(gtk::Orientation::Vertical, 10);
        login.set_halign(gtk::Align::Start);
        let code = gtk::Label::builder().selectable(true).xalign(0.0).build();
        code.add_css_class("title-2");
        code.add_css_class("monospace");
        login.append(&code);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let copy = gtk::Button::with_label("Copy Code");
        copy.connect_clicked(glib::clone!(
            #[weak]
            code,
            move |_| code.clipboard().set_text(&code.text())
        ));
        let browser = gtk::Button::with_label("Open Browser");
        browser.add_css_class("suggested-action");
        browser.connect_clicked(glib::clone!(
            #[weak]
            summary,
            move |_| {
                glib::spawn_future_local(async move {
                    if gio::AppInfo::launch_default_for_uri_future(
                        "https://www.microsoft.com/link",
                        None::<&gio::AppLaunchContext>,
                    )
                    .await
                    .is_err()
                    {
                        summary.set_text(
                            "Open microsoft.com/link in your browser and enter this code.",
                        );
                    }
                });
            }
        ));
        buttons.append(&copy);
        buttons.append(&browser);
        login.append(&buttons);
        login.set_visible(false);
        let buffer = gtk::TextBuffer::default();
        let view = gtk::TextView::builder()
            .buffer(&buffer)
            .editable(false)
            .monospace(true)
            .wrap_mode(gtk::WrapMode::WordChar)
            .left_margin(8)
            .right_margin(8)
            .top_margin(8)
            .bottom_margin(8)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .min_content_height(200)
            .max_content_height(400)
            .propagate_natural_height(true)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&view)
            .build();
        let adjustment = scroll.vadjustment();
        let following = Rc::new(Cell::new(true));
        let flag = following.clone();
        adjustment
            .connect_value_changed(move |a| flag.set(a.value() + a.page_size() >= a.upper() - 4.0));
        adjustment.connect_changed(move |a| {
            if following.get() {
                a.set_value(a.upper() - a.page_size());
            }
        });
        let details = gtk::Expander::builder()
            .label("Technical Details")
            .child(&scroll)
            .visible(false)
            .build();
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 10);
        panel.set_margin_start(16);
        panel.set_margin_end(16);
        panel.set_margin_top(14);
        panel.set_margin_bottom(14);
        let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        title_row.append(&icon);
        title_row.append(&heading);
        panel.append(&title_row);
        panel.append(&summary);
        panel.append(&login);
        panel.append(&details);
        summary.set_text("Your latest launcher action will appear here.");
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.add_css_class("card");
        card.append(&panel);
        // Only the expanded log should claim the page's remaining height.
        for widget in [details.upcast_ref::<gtk::Widget>(), panel.upcast_ref(), card.upcast_ref()] {
            details.bind_property("expanded", widget, "vexpand")
                .sync_create()
                .build();
        }
        Self {
            busy: Rc::default(),
            login_cancel: Rc::default(),
            window: window.downgrade(),
            controls: controls.downgrade(),
            overlay: overlay.downgrade(),
            panel: card,
            heading,
            summary,
            icon,
            login,
            code,
            details,
            buffer,
        }
    }

    pub fn cancel_pending_login(&self) {
        if let Some(cancel) = self.login_cancel.borrow().as_ref() {
            cancel.cancel();
        }
    }

    pub fn start(&self, name: &str, args: Vec<OsString>) {
        self.run(name, args, |_| {}, || {});
    }

    pub fn run(
        &self,
        name: &str,
        args: Vec<OsString>,
        mut on_line: impl FnMut(&str) + 'static,
        on_done: impl FnOnce() + 'static,
    ) {
        let (Some(window), Some(controls)) = (self.window.upgrade(), self.controls.upgrade())
        else {
            return;
        };
        if self.busy.replace(true) {
            return;
        }
        let command = args.first().and_then(|a| a.to_str()).unwrap_or("");
        let xbox = command == "login";
        let cancel = xbox.then(gio::Cancellable::new);
        self.login_cancel.replace(cancel.clone());
        let (running_icon, running, done) = match command {
            "play" => ("media-playback-start-symbolic", "Minecraft session in progress", "Minecraft session ended"),
            "login" | "store-login" => ("system-users-symbolic", "Signing in…", "Account linked"),
            "remove" => ("user-trash-symbolic", "Removing installation…", "Installation removed"),
            "activate" => ("view-refresh-symbolic", "Switching version…", "Active version changed"),
            "setup" => ("folder-download-symbolic", "Preparing Minecraft…", "Minecraft is ready to play"),
            "versions" => ("view-refresh-symbolic", "Loading available versions…", "Version list updated"),
            "import" => ("document-open-symbolic", "Importing content…", "Content imported"),
            "doctor" => ("dialog-information-symbolic", "Checking system requirements…", "System checks passed"),
            "shortcut" => ("list-add-symbolic", "Creating shortcut…", "Game shortcut created"),
            _ => ("system-run-symbolic", "Working…", "Complete"),
        };
        controls.set_sensitive(false);
        self.heading.grab_focus();
        self.heading.set_label(name);
        self.buffer.set_text("");
        self.code.set_text("");
        self.details.set_expanded(false);
        self.details.set_visible(false);
        self.login.set_visible(false);
        self.summary.set_label(running);
        self.icon.set_icon_name(Some(running_icon));
        let a = self.clone();
        glib::spawn_future_local(async move {
            let mut reason = None;
            let result = engine::run(args, cancel.as_ref(), |line| {
                on_line(line);
                if let Some(code) = xbox.then(|| device_code(line)).flatten() {
                    a.code.set_text(code);
                    a.login.set_visible(true);
                    a.summary
                        .set_label("Enter this code on the Microsoft sign-in page.");
                    a.code.grab_focus();
                    return;
                }
                if let Some(msg) = line.strip_prefix("Error: ") {
                    reason = Some(msg.to_owned());
                }
                a.append(line);
            })
            .await;
            a.login.set_visible(false);
            a.code.set_text("");
            controls.set_sensitive(true);
            a.busy.set(false);
            a.login_cancel.take();
            if cancel.is_some_and(|c| c.is_cancelled()) {
                a.heading.set_label("Xbox sign-in");
                a.summary.set_label("Sign-in cancelled");
                a.icon.set_icon_name(Some("system-users-symbolic"));
                if !window.is_visible() {
                    window.close();
                }
                return;
            }
            match result {
                Ok(()) => {
                    a.icon.set_icon_name(Some("object-select-symbolic"));
                    on_done();
                    a.summary.set_label(done);
                    if let Some(overlay) = a.overlay.upgrade() {
                        overlay.add_toast(adw::Toast::new(done));
                    }
                }
                Err(error) => {
                    a.icon.set_icon_name(Some("dialog-warning-symbolic"));
                    a.append(&error);
                    let message = format!("{} failed", a.heading.text());
                    a.heading.set_text(&message);
                    a.heading.grab_focus();
                    a.summary.set_label(
                        reason
                            .as_deref()
                            .unwrap_or("Open Technical Details for the error message."),
                    );
                }
            }
            if !window.is_visible() {
                window.close();
            }
        });
    }

    fn append(&self, line: &str) {
        self.buffer
            .insert(&mut self.buffer.end_iter(), &format!("{line}\n"));
        self.details.set_visible(true);
        if self.buffer.line_count() > 1500 {
            if let Some(mut end) = self.buffer.iter_at_line(150) {
                self.buffer.delete(&mut self.buffer.start_iter(), &mut end);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extracts_only_a_device_prompt() {
        assert_eq!(
            device_code("info Microsoft sign-in → https://www.microsoft.com/link code ABCD-1234"),
            Some("ABCD-1234")
        );
        assert_eq!(device_code("unrelated code ABCD-1234"), None);
    }
}
