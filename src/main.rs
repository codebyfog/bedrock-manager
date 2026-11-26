mod activity;
mod engine;
mod native;
mod versions;
use activity::Activity;
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::RefCell, rc::Rc};

const APP_ID: &str = "io.github.codebyfog.BedrockManager";

fn action(
    title: &str,
    subtitle: &str,
    button_label: &str,
    f: impl Fn() + 'static,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .activatable(true)
        .build();
    let button = gtk::Button::with_label(button_label);
    button.set_width_request(82);
    button.set_valign(gtk::Align::Center);
    button.connect_clicked(move |_| f());
    row.set_activatable_widget(Some(&button));
    row.add_suffix(&button);
    row
}

fn command(
    activity: &Activity,
    title: &'static str,
    subtitle: &str,
    button_label: &str,
    args: &'static [&'static str],
) -> adw::ActionRow {
    let activity = activity.clone();
    action(title, subtitle, button_label, move || {
        activity.start(title, engine::words(args))
    })
}

fn pick_content(activity: &Activity) {
    let Some(window) = activity.window.upgrade() else {
        return;
    };
    let dialog = gtk::FileChooserNative::new(
        Some("Import Content"),
        Some(&window),
        gtk::FileChooserAction::Open,
        Some("Import"),
        Some("Cancel"),
    );
    dialog.set_select_multiple(true);
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Minecraft content"));
    for ext in ["mcpack", "mcaddon", "mcworld", "mctemplate", "mcskin"] {
        filter.add_pattern(&format!("*.{ext}"));
    }
    dialog.add_filter(&filter);
    let activity = activity.clone();
    dialog.connect_response(move |dialog, response| {
        if response == gtk::ResponseType::Accept {
            let files = dialog
                .files()
                .iter::<gio::File>()
                .filter_map(Result::ok)
                .filter_map(|f| f.path())
                .collect::<Vec<_>>();
            if !files.is_empty() {
                activity.start("Import Content", engine::import(files));
            }
        }
        dialog.destroy();
    });
    dialog.show();
}

fn page() -> (gtk::Box, gtk::ScrolledWindow) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.set_margin_top(18);
    content.set_margin_bottom(24);
    content.set_margin_start(16);
    content.set_margin_end(16);
    let clamp = adw::Clamp::builder()
        .maximum_size(680)
        .child(&content)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build();
    (content, scroll)
}

fn build(app: &adw::Application) {
    if let Some(window) = app.active_window() {
        window.present();
        return;
    }
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Bedrock Manager")
        .width_request(300)
        .height_request(250)
        .default_width(760)
        .default_height(650)
        .build();
    let (content, scroll) = page();
    let controls = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.append(&controls);
    let overlay = adw::ToastOverlay::new();
    let activity = Activity::new(&window, &controls, &overlay);
    let bar = adw::HeaderBar::new();
    let accounts = adw::ExpanderRow::builder()
        .title("Accounts")
        .subtitle("Microsoft Store and Xbox")
        .build();
    let installation = adw::ExpanderRow::builder()
        .title("Installation")
        .subtitle("Editions, versions, and diagnostics")
        .build();
    let launch_card = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    launch_card.add_css_class("card");
    launch_card.add_css_class("launch-card");
    let launch_row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    launch_row.set_hexpand(true);
    launch_row.set_margin_start(20);
    launch_row.set_margin_end(20);
    launch_row.set_margin_top(20);
    launch_row.set_margin_bottom(20);

    let identity = gtk::Box::new(gtk::Orientation::Vertical, 4);
    identity.set_hexpand(true);
    identity.set_valign(gtk::Align::Center);
    let title = gtk::Label::builder()
        .label("Minecraft Bedrock")
        .xalign(0.0)
        .wrap(true)
        .build();
    title.add_css_class("title-1");
    let status = gtk::Label::builder()
        .label("Checking installation…")
        .xalign(0.0)
        .wrap(true)
        .build();
    status.add_css_class("dim-label");
    identity.append(&title);
    identity.append(&status);

    let play = gtk::Button::with_label("Play");
    play.add_css_class("pill");
    play.add_css_class("suggested-action");
    play.set_width_request(88);
    play.set_valign(gtk::Align::Center);
    launch_row.append(&identity);
    launch_row.append(&play);
    launch_card.append(&launch_row);
    controls.append(&launch_card);
    let needs_install = Rc::new(std::cell::Cell::new(false));
    play.connect_clicked(glib::clone!(
        #[strong(rename_to=a)]
        activity,
        #[weak]
        installation,
        #[weak]
        accounts,
        #[strong]
        needs_install,
        move |_| {
            if needs_install.get() {
                accounts.set_expanded(true);
                installation.set_expanded(true);
                accounts.grab_focus();
            } else {
                a.start("Minecraft Bedrock", engine::words(&["play"]));
            }
        }
    ));
    let revision = Rc::new(std::cell::Cell::new(0u64));
    let check_installation = glib::clone!(
        #[weak]
        play,
        #[weak]
        status,
        #[strong]
        needs_install,
        #[strong]
        revision,
        move || {
            play.set_sensitive(false);
            let generation = revision.get() + 1;
            revision.set(generation);
            let revision = revision.clone();
            let needs_install = needs_install.clone();
            glib::spawn_future_local(async move {
                let mut empty = false;
                let mut inactive = false;
                let mut active = None;
                let result = engine::run(engine::words(&["status"]), None, |line| {
                    if line.contains("No Minecraft build is installed.") {
                        empty = true;
                    }
                    if line == "No active version selected." { inactive = true; }
                    if line.contains("(in use") {
                        active = line
                            .split_whitespace()
                            .next()
                            .filter(|s| s.starts_with(|c: char| c.is_ascii_digit()))
                            .map(str::to_owned);
                    }
                })
                .await;
                if revision.get() != generation {
                    return;
                }
                let missing = result.is_ok() && (empty || inactive);
                needs_install.set(missing);
                play.set_sensitive(true);
                play.set_label(if missing { "Set Up" } else { "Play" });
                let label = match (result.is_ok(), empty, active) {
                    (false, _, _) => "Installation status unavailable".to_owned(),
                    (true, true, _) => {
                        "No version installed".to_owned()
                    }
                    (true, false, _) if inactive => "Choose a version in Installed Versions".to_owned(),
                    (true, false, Some(version)) => format!("Active version · {version}"),
                    _ => "Manage installed versions in Installation.".to_owned(),
                };
                status.set_label(&label);
            });
        }
    );
    check_installation();

    accounts.add_row(&command(
        &activity,
        "Microsoft Store",
        "Use the account that owns Minecraft",
        "Link",
        &["store-login"],
    ));
    accounts.add_row(&command(
        &activity,
        "Xbox",
        "Multiplayer, friends, and Realms",
        "Sign In",
        &["login"],
    ));
    let edition_row = adw::ActionRow::builder().title("Edition").build();
    let choices = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    choices.set_valign(gtk::Align::Center);
    choices.add_css_class("linked");
    let stable = gtk::ToggleButton::with_label("Stable");
    let preview = gtk::ToggleButton::with_label("Preview");
    preview.set_group(Some(&stable));
    stable.set_active(true);
    choices.append(&stable);
    choices.append(&preview);
    edition_row.add_suffix(&choices);
    let version = adw::ComboRow::builder()
        .title("Version")
        .model(&gtk::StringList::new(&["Latest"]))
        .build();
    let catalog = Rc::new(RefCell::new(engine::Catalog::default()));
    let update_versions = {
        let catalog = catalog.clone();
        let version = version.clone();
        move |preview: &gtk::ToggleButton| {
            let catalog = catalog.borrow();
            let list = if preview.is_active() {
                &catalog.preview
            } else {
                &catalog.stable
            };
            let entries = gtk::StringList::new(&["Latest"]);
            for build in list {
                entries.append(build);
            }
            version.set_model(Some(&entries));
            version.set_selected(0);
        }
    };
    preview.connect_toggled(update_versions.clone());
    installation.add_row(&edition_row);
    installation.add_row(&version);
    let a = activity.clone();
    let selected_edition = preview.clone();
    installation.add_row(&action(
        "Version Catalog",
        "Find available builds for each edition",
        "Refresh",
        move || {
            let pending = Rc::new(RefCell::new(engine::Catalog::default()));
            let incoming = pending.clone();
            let cached = catalog.clone();
            let row = selected_edition.clone();
            let update = update_versions.clone();
            a.run(
                "Load Versions",
                engine::words(&["versions", "--beta", "--refresh"]),
                move |line| incoming.borrow_mut().accept(line),
                move || {
                    cached.replace(pending.take());
                    update(&row);
                },
            );
        },
    ));
    let a = activity.clone();
    let apply = gtk::Button::with_label("Install");
    apply.set_valign(gtk::Align::Center);
    let refresh_status: Rc<dyn Fn()> = Rc::new(check_installation.clone());
    apply.connect_clicked(move |_| {
        a.run(
            "Install and Activate",
            engine::setup(
                preview.is_active(),
                &version
                    .selected_item()
                    .and_downcast::<gtk::StringObject>()
                    .filter(|_| version.selected() > 0)
                    .map(|item| item.string().to_string())
                    .unwrap_or_default(),
            ),
            |_| {},
            check_installation.clone(),
        )
    });
    let install_row = adw::ActionRow::builder().title("Install Version").build();
    install_row.add_suffix(&apply);
    install_row.set_activatable_widget(Some(&apply));
    installation.add_row(&install_row);

    let tools = adw::PreferencesGroup::builder().title("Game Tools").build();
    let manager_activity = activity.clone();
    installation.add_row(&action(
        "Installed Versions",
        "Manage installed builds and disk usage",
        "View",
        move || versions::show(&manager_activity, refresh_status.clone()),
    ));
    let a = activity.clone();
    tools.add(&action(
        "Worlds and Packs",
        "Import worlds, packs, templates, and skins",
        "Import",
        move || pick_content(&a),
    ));
    tools.add(&command(
        &activity,
        "Game Shortcut",
        "Launch Minecraft directly from the app menu",
        "Create",
        &["shortcut"],
    ));

    installation.add_row(&command(
        &activity,
        "Diagnostics",
        "Check system requirements",
        "Check",
        &["doctor"],
    ));
    controls.append(&tools);
    let management = adw::PreferencesGroup::builder().title("Manage Minecraft").build();
    management.add(&accounts);
    management.add(&installation);
    controls.append(&management);
    let activity_group = adw::PreferencesGroup::builder().title("Activity").build();
    activity_group.add(&activity.panel);
    content.append(&activity_group);
    let layout = adw::ToolbarView::new();
    layout.add_top_bar(&bar);
    overlay.set_child(Some(&scroll));
    layout.set_content(Some(&overlay));
    window.set_content(Some(&layout));
    window.connect_close_request(move |w| {
        if activity.busy.get() {
            w.set_visible(false);
            activity.cancel_pending_login();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    let close = gio::SimpleAction::new("close", None);
    close.connect_activate(glib::clone!(
        #[weak]
        window,
        move |_, _| window.close()
    ));
    window.add_action(&close);
    app.set_accels_for_action("win.close", &["<Control>w"]);
    window.present();
}

fn main() -> glib::ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let task = if args.first().is_some_and(|s| s == "--install-desktop") {
        Some(native::install_desktop())
    } else if let Some(stage) = std::env::var_os("BEDROCK_GUEST_STAGE") {
        Some(native::launch_guest(&stage))
    } else if args.first().is_some_and(|s| s == "--engine") {
        Some(native::dispatch(&args[1..]))
    } else {
        None
    };
    if let Some(result) = task {
        return match result {
            Ok(()) => glib::ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("Error: {err:#}");
                glib::ExitCode::FAILURE
            }
        };
    }
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        let style = gtk::CssProvider::new();
        style.load_from_data(
            ".launch-card {
                background-image: linear-gradient(115deg, transparent 32%,
                    alpha(@accent_bg_color, 0.05) 32%, alpha(@accent_bg_color, 0.05) 65%,
                    alpha(@accent_bg_color, 0.11) 65%);
            }",
        );
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &style,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    app.connect_activate(build);
    app.run()
}
