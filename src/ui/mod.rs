mod pages;
mod review;
mod text;
mod work;

use adw::prelude::*;
use diskpilot::{
    auth,
    model::{Category, Inventory, Item, ScanState, estimate},
    state::{Settings, Store},
    storage::{Volume, bytes, percent_free},
};
use gtk::{gio, glib, prelude::AccessibleExtManual};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};
use text::Text;
use work::{CleanEvent, ScanEvent};

const APP_ID: &str = "io.github.diskpilot.DiskPilot";

pub fn run(args: &[String]) -> u8 {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.connect_startup(|_| {
        adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        if let Some(display) = gtk::gdk::Display::default() {
            let css = gtk::CssProvider::new();
            css.load_from_data(include_str!("style.css"));
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    let current: Rc<RefCell<Option<Rc<Dashboard>>>> = Rc::new(RefCell::new(None));
    let active = current.clone();
    app.connect_activate(move |app| {
        if let Some(dashboard) = active.borrow().as_ref() {
            dashboard.window.present();
            return;
        }
        let app = app
            .downcast_ref::<adw::Application>()
            .expect("Libadwaita application");
        let (settings, warning) = match Store::open().and_then(|s| s.settings()) {
            Ok(s) => (s, None),
            Err(e) => (Settings::default(), Some(format!("{e:#}"))),
        };
        let dashboard = Dashboard::new(app, settings);
        let owner = Rc::downgrade(&active);
        let weak = Rc::downgrade(&dashboard);
        dashboard.window.connect_close_request(move |_| {
            if weak.upgrade().is_some_and(|d| d.cleaning.get()) {
                return glib::Propagation::Stop;
            }
            if let Some(owner) = owner.upgrade() {
                owner.borrow_mut().take();
            }
            glib::Propagation::Proceed
        });
        dashboard.window.present();
        if let Some(warning) = warning {
            show_message(
                &dashboard.window,
                dashboard
                    .txt
                    .get("Local storage unavailable", "האחסון המקומי אינו זמין"),
                &warning,
            );
        }
        dashboard.start_scan(false);
        active.replace(Some(dashboard));
    });
    app.connect_command_line(move |app, cmd| {
        let autostart = cmd
            .arguments()
            .iter()
            .skip(1)
            .any(|arg| arg == "--autostart");
        if autostart && current.borrow().is_some() {
            return glib::ExitCode::SUCCESS;
        }
        if autostart {
            let settings = Store::open().and_then(|s| s.settings()).unwrap_or_default();
            if !settings.autostart {
                return glib::ExitCode::SUCCESS;
            }
            if settings.low_only {
                let (sender, receiver) = mpsc::channel();
                std::thread::spawn(move || {
                    let show = diskpilot::storage::volumes().map_or(true, |volumes| {
                        if let Err(error) = Store::open().and_then(|mut s| s.sample(&volumes)) {
                            tracing::warn!(%error, "Could not record startup reading");
                        }
                        volumes.is_empty()
                            || volumes
                                .iter()
                                .filter(|v| {
                                    v.mount != std::path::Path::new("/tmp")
                                        || v.filesystem != "tmpfs"
                                })
                                .any(|v| percent_free(v) * 100.0 < f64::from(settings.threshold))
                    });
                    let _ = sender.send(show);
                });
                let app = app.clone();
                let mut hold = Some(app.hold());
                poll(receiver, move |show| {
                    if show.unwrap_or(true) {
                        app.activate();
                    }
                    hold.take();
                    false
                });
                return glib::ExitCode::SUCCESS;
            }
        }
        app.activate();
        glib::ExitCode::SUCCESS
    });
    let mut argv = vec!["diskpilot".to_owned()];
    argv.extend_from_slice(args);
    app.run_with_args(&argv).get()
}

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .halign(gtk::Align::Start)
        .xalign(0.0)
        .css_classes(classes.to_vec())
        .build()
}

pub fn button(text: &str, class: Option<&str>) -> gtk::Button {
    let button = gtk::Button::with_label(text);
    if let Some(class) = class {
        button.add_css_class(class);
    }
    button
}

pub fn scroll(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .child(child)
        .build()
}

pub fn show_message(parent: &adw::ApplicationWindow, title: &str, detail: &str) {
    let dialog = adw::AlertDialog::new(Some(title), (!detail.is_empty()).then_some(detail));
    dialog.add_response(
        "ok",
        if parent.direction() == gtk::TextDirection::Rtl {
            "סגירה"
        } else {
            "Close"
        },
    );
    dialog.set_close_response("ok");
    dialog.present(Some(parent));
}

fn poll<T: 'static>(receiver: Receiver<T>, mut callback: impl FnMut(Option<T>) -> bool + 'static) {
    glib::timeout_add_local(Duration::from_millis(75), move || {
        loop {
            match receiver.try_recv() {
                Ok(event) => {
                    if !callback(Some(event)) {
                        return glib::ControlFlow::Break;
                    }
                }
                Err(TryRecvError::Empty) => return glib::ControlFlow::Continue,
                Err(TryRecvError::Disconnected) => {
                    callback(None);
                    return glib::ControlFlow::Break;
                }
            }
        }
    });
}

struct ProviderRow {
    row: adw::ActionRow,
    choice: gtk::CheckButton,
    status: gtk::Label,
    inventory: RefCell<Option<Inventory>>,
}

struct Dashboard {
    window: adw::ApplicationWindow,
    txt: Text,
    settings: RefCell<Settings>,
    stack: adw::ViewStack,
    rows: Vec<ProviderRow>,
    volumes: RefCell<Vec<Volume>>,
    volume_list: gtk::DropDown,
    amount: gtk::Label,
    space_detail: gtk::Label,
    usage_bar: gtk::ProgressBar,
    progress: gtk::ProgressBar,
    note: gtk::Label,
    summary: gtk::Label,
    rescan: gtk::Button,
    inspect: gtk::Button,
    skip: gtk::Button,
    review: gtk::Button,
    history: gtk::Box,
    scanning: Cell<bool>,
    cleaning: Cell<bool>,
}

impl Dashboard {
    fn new(app: &adw::Application, settings: Settings) -> Rc<Self> {
        let txt = Text(settings.hebrew);
        gtk::Widget::set_default_direction(if txt.0 {
            gtk::TextDirection::Rtl
        } else {
            gtk::TextDirection::Ltr
        });
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("DiskPilot")
            .default_width(900)
            .default_height(820)
            .build();
        let toolbar = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        let title =
            adw::WindowTitle::new("DiskPilot", txt.get("Disk space manager", "מנהל שטח אחסון"));
        header.set_title_widget(Some(&title));
        toolbar.add_top_bar(&header);

        let stack = adw::ViewStack::new();
        let switcher = adw::ViewSwitcher::builder()
            .stack(&stack)
            .policy(adw::ViewSwitcherPolicy::Narrow)
            .build();
        toolbar.add_top_bar(&switcher);
        toolbar.set_content(Some(&stack));
        window.set_content(Some(&toolbar));

        let overview = pages::column();
        let (panel, volume_list, amount, space_detail, usage_bar) = pages::storage_panel();
        overview.append(&panel);

        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        let heading = pages::titled(txt.get("Reclaimable storage", "שטח שניתן לפנות"));
        heading.set_hexpand(true);
        controls.append(&heading);
        let inspect = gtk::Button::from_icon_name("changes-allow-symbolic");
        let access = txt.get(
            "Inspect system categories with Polkit",
            "בדיקת קטגוריות מערכת באמצעות Polkit",
        );
        inspect.set_tooltip_text(Some(access));
        inspect.update_property(&[gtk::accessible::Property::Label(access)]);
        let rescan = gtk::Button::from_icon_name("view-refresh-symbolic");
        let refresh = txt.get("Scan again", "סריקה חוזרת");
        rescan.set_tooltip_text(Some(refresh));
        rescan.update_property(&[gtk::accessible::Property::Label(refresh)]);
        controls.append(&inspect);
        controls.append(&rescan);
        overview.append(&controls);

        let note = label("", &["dim-label"]);
        overview.append(&note);
        let progress = gtk::ProgressBar::new();
        progress.set_visible(false);
        overview.append(&progress);

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let icons = [
            "package-x-generic-symbolic",
            "folder-download-symbolic",
            "document-open-recent-symbolic",
            "text-x-generic-symbolic",
            "user-trash-symbolic",
            "application-x-addon-symbolic",
            "drive-multidisk-symbolic",
            "drive-multidisk-symbolic",
        ];
        let mut rows = Vec::new();
        for (category, icon) in Category::ALL.into_iter().zip(icons) {
            let safety = if category.caution() {
                txt.get("Review carefully", "נדרשת בדיקה קפדנית")
            } else {
                txt.get("Lower risk", "סיכון נמוך יותר")
            };
            let row = adw::ActionRow::builder()
                .title(txt.name(category))
                .subtitle(safety)
                .build();
            row.set_use_markup(false);
            let icon = gtk::Image::from_icon_name(icon);
            icon.add_css_class("provider-icon");
            row.add_prefix(&icon);
            let status = label("—", &["dim-label", "numeric"]);
            status.set_margin_start(6);
            status.set_wrap(false);
            status.set_max_width_chars(25);
            status.set_ellipsize(gtk::pango::EllipsizeMode::End);
            row.add_suffix(&status);
            let choice = gtk::CheckButton::builder()
                .sensitive(false)
                .valign(gtk::Align::Center)
                .build();
            let name = format!("{} {}", txt.get("Select", "בחירה"), txt.name(category));
            choice.update_property(&[gtk::accessible::Property::Label(&name)]);
            row.add_suffix(&choice);
            row.set_activatable_widget(Some(&choice));
            row.set_tooltip_text(Some(txt.policy(category)));
            list.append(&row);
            rows.push(ProviderRow {
                row,
                choice,
                status,
                inventory: RefCell::new(None),
            });
        }
        overview.append(&list);

        let summary = label("", &["dim-label"]);
        summary.set_hexpand(true);
        let skip = button(txt.get("Skip", "דילוג"), None);
        let review = button(
            txt.get("Review selection", "סקירת הבחירה"),
            Some("suggested-action"),
        );
        let selection_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        selection_bar.add_css_class("selection-panel");
        selection_bar.append(&summary);
        selection_bar.append(&skip);
        selection_bar.append(&review);
        let overview_layout = adw::ToolbarView::new();
        overview_layout.set_content(Some(&pages::page(&overview)));
        overview_layout.add_bottom_bar(&selection_bar);
        stack.add_titled_with_icon(
            &overview_layout,
            Some("storage"),
            txt.get("Storage", "אחסון"),
            "drive-harddisk-symbolic",
        );
        let history = pages::column();
        stack.add_titled_with_icon(
            &pages::page(&history),
            Some("history"),
            txt.get("History", "היסטוריה"),
            "document-open-recent-symbolic",
        );

        let dashboard = Rc::new(Self {
            window,
            txt,
            settings: RefCell::new(settings),
            stack,
            rows,
            volumes: RefCell::new(Vec::new()),
            volume_list,
            amount,
            space_detail,
            usage_bar,
            progress,
            note,
            summary,
            rescan,
            inspect,
            skip,
            review,
            history,
            scanning: Cell::new(false),
            cleaning: Cell::new(false),
        });
        dashboard.connect();
        dashboard
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let settings = pages::settings(
            &self.window,
            &self.settings.borrow(),
            self.txt,
            move |settings| {
                if let Some(d) = weak.upgrade() {
                    d.settings.replace(settings);
                    d.refresh_volume();
                }
            },
        );
        self.stack.add_titled_with_icon(
            &settings,
            Some("settings"),
            self.txt.get("Settings", "הגדרות"),
            "preferences-system-symbolic",
        );
        for row in &self.rows {
            let weak = Rc::downgrade(self);
            row.choice.connect_toggled(move |_| {
                if let Some(d) = weak.upgrade() {
                    d.refresh_selection();
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.volume_list.connect_selected_notify(move |_| {
            if let Some(d) = weak.upgrade() {
                d.refresh_volume();
            }
        });
        let weak = Rc::downgrade(self);
        self.stack.connect_visible_child_name_notify(move |stack| {
            if stack.visible_child_name().as_deref() == Some("history")
                && let Some(d) = weak.upgrade()
            {
                d.refresh_history();
            }
        });
        for (button, system) in [(&self.rescan, false), (&self.inspect, true)] {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(d) = weak.upgrade() {
                    d.start_scan(system);
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.skip.connect_clicked(move |_| {
            if let Some(d) = weak.upgrade() {
                d.clear_selection();
                d.note
                    .set_label(d.txt.get("Cleanup skipped.", "הניקוי דולג."));
            }
        });
        let weak = Rc::downgrade(self);
        self.review.connect_clicked(move |_| {
            if let Some(d) = weak.upgrade() {
                let items = d.selection();
                if items.is_empty() {
                    return;
                }
                let weak = Rc::downgrade(&d);
                review::present(&d.window, items, d.txt, move |items| {
                    if let Some(d) = weak.upgrade() {
                        d.clean(items);
                    }
                });
            }
        });
    }

    fn clear_selection(&self) {
        for row in &self.rows {
            row.choice.set_active(false);
        }
        self.refresh_selection();
    }

    fn selection(&self) -> Vec<Item> {
        self.rows
            .iter()
            .filter(|row| row.choice.is_active())
            .flat_map(|row| {
                row.inventory
                    .borrow()
                    .as_ref()
                    .map(|i| i.items.clone())
                    .unwrap_or_default()
            })
            .collect()
    }

    fn refresh_selection(&self) {
        let items = self.selection();
        let count = items.len();
        let (size, unknown) = estimate(&items);
        self.summary.set_label(&format!(
            "{count} {}  ·  {}",
            self.txt.get("selected", "נבחרו"),
            self.txt.size(size, unknown)
        ));
        let idle = !self.cleaning.get() && !self.scanning.get();
        let needs_helper = items.iter().any(|i| i.target.category.privileged());
        self.rescan.set_sensitive(idle);
        self.inspect.set_sensitive(idle && auth::available());
        self.skip.set_sensitive(idle && count > 0);
        self.review
            .set_sensitive(idle && count > 0 && (!needs_helper || auth::available()));
        for row in &self.rows {
            row.choice.set_sensitive(
                idle && row.inventory.borrow().as_ref().is_some_and(|i| {
                    !i.items.is_empty() && (!i.category.privileged() || auth::available())
                }),
            );
        }
    }

    fn refresh_volume(&self) {
        let volumes = self.volumes.borrow();
        let Some(volume) = volumes.get(self.volume_list.selected() as usize) else {
            self.amount.set_label("—");
            self.space_detail
                .set_label(self.txt.get("No volume readings", "אין מדידות אחסון"));
            self.usage_bar.set_fraction(0.0);
            return;
        };
        let free = percent_free(volume);
        let used = volume.total.saturating_sub(volume.free);
        self.amount.set_label(&format!(
            "{} {}",
            self.txt.number(bytes(volume.free)),
            self.txt.get("available", "פנויים")
        ));
        self.usage_bar.set_fraction(1.0 - free);
        let low = free * 100.0 < f64::from(self.settings.borrow().threshold);
        let details = format!(
            "{} {}  ·  {} {}  ·  {} {}{}",
            self.txt.number(bytes(used)),
            self.txt.get("used", "בשימוש"),
            self.txt.number(bytes(volume.total)),
            self.txt.get("total", "סה״כ"),
            self.txt.number(format!("{:.1}%", free * 100.0)),
            self.txt.get("free", "פנוי"),
            if low {
                self.txt.get("  ·  Low space", "  ·  שטח נמוך")
            } else {
                ""
            }
        );
        self.space_detail.set_label(&details);
        if low {
            self.space_detail.add_css_class("low-space");
        } else {
            self.space_detail.remove_css_class("low-space");
        }
    }

    fn show_volumes(&self, volumes: Vec<Volume>) {
        let selected = self
            .volumes
            .borrow()
            .get(self.volume_list.selected() as usize)
            .map(|v| v.key.clone());
        let selected = selected
            .and_then(|key| volumes.iter().position(|v| v.key == key))
            .unwrap_or(0);
        let entries: Vec<_> = volumes
            .iter()
            .map(|v| format!("{}  ·  {}", v.mount.display(), v.filesystem))
            .collect();
        let names: Vec<_> = entries.iter().map(String::as_str).collect();
        self.volumes.replace(volumes);
        self.volume_list
            .set_model(Some(&gtk::StringList::new(&names)));
        self.volume_list.set_selected(selected as u32);
        self.refresh_volume();
    }

    fn show_inventory(&self, inventory: Inventory) {
        let category = inventory.category;
        let index = Category::ALL
            .iter()
            .position(|c| *c == category)
            .expect("known category");
        let row = &self.rows[index];
        let status = match inventory.state {
            ScanState::Ready => {
                let (size, unknown) = inventory.size();
                format!(
                    "{}  ·  {}",
                    inventory.items.len(),
                    self.txt.size(size, unknown)
                )
            }
            state => self.txt.status(state).into(),
        };
        row.status.set_label(&status);
        row.status.set_tooltip_text(Some(&status));
        let policy = self.txt.policy(category);
        let info = match &inventory.detail {
            Some(detail) => format!("{policy}\n{detail}"),
            None => policy.into(),
        };
        row.row.set_tooltip_text(Some(&info));
        row.choice.set_active(false);
        row.inventory.replace(Some(inventory));
    }

    fn refresh_history(&self) {
        pages::history(
            &self.history,
            &self.window,
            &self.volumes.borrow(),
            self.txt,
        );
    }

    fn start_scan(self: &Rc<Self>, system: bool) {
        if self.cleaning.get() || self.scanning.replace(true) {
            return;
        }
        self.clear_selection();
        self.note.set_label(if system {
            self.txt
                .get("Waiting for system inspection…", "ממתין לבדיקת המערכת…")
        } else {
            self.txt.get(
                "Scanning storage and local tools…",
                "סריקת האחסון והכלים המקומיים…",
            )
        });
        self.progress.set_visible(true);
        self.progress.pulse();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || work::scan(system, sender));
        let weak = Rc::downgrade(self);
        let mut error_seen = false;
        poll(receiver, move |event| {
            let Some(d) = weak.upgrade() else {
                return false;
            };
            match event {
                Some(ScanEvent::Volume(volumes)) => d.show_volumes(volumes),
                Some(ScanEvent::Provider(inventory)) => d.show_inventory(inventory),
                Some(ScanEvent::Error(error)) => {
                    error_seen = true;
                    d.note.set_label(
                        d.txt
                            .get("Scan completed with an issue.", "אירעה בעיה במהלך הסריקה."),
                    );
                    show_message(&d.window, d.txt.get("Scan issue", "בעיית סריקה"), &error);
                }
                None => {
                    d.scanning.set(false);
                    d.progress.set_visible(false);
                    if !error_seen {
                        d.note.set_label(if auth::available() {
                            d.txt.get("Select categories for review. Use the lock button to inspect restricted categories.", "בחרו קטגוריות לסקירה. לחצו על כפתור המנעול לבדיקת קטגוריות מוגבלות.")
                        } else {
                            d.txt.get("Select categories for review. Installation enables Polkit-backed cleanup.", "בחרו קטגוריות לסקירה. התקנה מאפשרת ניקוי באמצעות Polkit.")
                        });
                    }
                    d.refresh_selection();
                    if d.stack.visible_child_name().as_deref() == Some("history") {
                        d.refresh_history();
                    }
                    return false;
                }
            }
            d.progress.pulse();
            true
        });
    }

    fn clean(self: &Rc<Self>, items: Vec<Item>) {
        if self.scanning.get() || self.cleaning.replace(true) {
            return;
        }
        let count = items.len();
        self.refresh_selection();
        self.stack.set_visible_child_name("storage");
        self.progress.set_visible(true);
        self.progress.set_fraction(0.0);
        self.note.set_label(self.txt.get(
            "Rechecking and cleaning approved items…",
            "בדיקה חוזרת וניקוי של פריטים שאושרו…",
        ));
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || work::clean(items, sender));
        let weak = Rc::downgrade(self);
        poll(receiver, move |event| {
            let Some(d) = weak.upgrade() else {
                return false;
            };
            match event {
                Some(CleanEvent::System) => {
                    d.note.set_label(d.txt.get(
                        "System cleanup is awaiting authorization or running…",
                        "ניקוי המערכת ממתין לאישור או מתבצע…",
                    ));
                    d.progress.pulse();
                }
                Some(CleanEvent::Progress(done)) => {
                    d.progress
                        .set_fraction((done as f64 / count as f64).min(1.0));
                    d.note.set_label(&format!(
                        "{done}/{count} {}",
                        d.txt.get("processed", "עובדו")
                    ));
                }
                Some(CleanEvent::Done {
                    delta,
                    outcomes,
                    warnings,
                }) => {
                    d.cleaning.set(false);
                    let succeeded = outcomes.iter().filter(|o| o.success).count();
                    let mut body = format!("{succeeded}/{count} {}\n{} {}\n\n{}",
                        d.txt.get("completed", "הושלמו"), d.txt.get("Measured free-space change", "השינוי שנמדד בשטח הפנוי"),
                        d.txt.delta(delta), d.txt.get(
                            "This is the observed change across monitored volumes. Other activity and delayed filesystem reclamation can affect it.",
                            "זהו השינוי שנצפה בכוננים המנוטרים. פעילות אחרת ושחרור שטח מושהה במערכת הקבצים עשויים להשפיע עליו."));
                    if !warnings.is_empty() {
                        body.push_str("\n\n");
                        body.push_str(&warnings.join("\n"));
                    }
                    let alert = adw::AlertDialog::new(
                        Some(d.txt.get("Cleanup finished", "הניקוי הסתיים")),
                        Some(&body),
                    );
                    alert.add_responses(&[
                        ("close", d.txt.get("Close", "סגירה")),
                        ("details", d.txt.get("Details", "פרטים")),
                    ]);
                    alert.set_close_response("close");
                    let weak = Rc::downgrade(&d);
                    alert.choose(
                        Some(&d.window),
                        None::<&gio::Cancellable>,
                        move |response| {
                            if response == "details"
                                && let Some(d) = weak.upgrade()
                            {
                                pages::outcome_details(&d.window, &outcomes, d.txt);
                            }
                        },
                    );
                    d.start_scan(false);
                    return false;
                }
                None | Some(CleanEvent::Error(_)) => {
                    d.cleaning.set(false);
                    d.progress.set_visible(false);
                    d.refresh_selection();
                    let detail = match event {
                        Some(CleanEvent::Error(e)) => e,
                        _ => d.txt.get("The worker stopped before its outcome was recorded. Review cleanup history before retrying.",
                            "העיבוד הופסק לפני שהתוצאה תועדה. בדקו את היסטוריית הניקוי לפני ניסיון נוסף.").into(),
                    };
                    d.note.set_label(
                        d.txt
                            .get("Cleanup could not finish.", "לא ניתן היה להשלים את הניקוי."),
                    );
                    show_message(
                        &d.window,
                        d.txt.get("Cleanup interrupted", "הניקוי הופסק"),
                        &detail,
                    );
                    return false;
                }
            }
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diskpilot::model::Target;

    fn settle() {
        let context = glib::MainContext::default();
        for _ in 0..35 {
            while context.pending() {
                context.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn find_button(root: &gtk::Widget, caption: &str) -> Option<gtk::Button> {
        if let Ok(button) = root.clone().downcast::<gtk::Button>()
            && button.label().as_deref() == Some(caption)
        {
            return Some(button);
        }
        let mut child = root.first_child();
        while let Some(widget) = child {
            if let Some(found) = find_button(&widget, caption) {
                return Some(found);
            }
            child = widget.next_sibling();
        }
        None
    }

    #[test]
    #[ignore = "requires a Wayland or X11 display"]
    fn review_requires_confirmation_and_hebrew_mirrors_the_window() {
        gtk::test_synced(|| {
            adw::init().unwrap();
            let app = adw::Application::builder()
                .application_id("io.github.diskpilot.DiskPilot.Test")
                .flags(gio::ApplicationFlags::NON_UNIQUE)
                .build();
            app.register(None::<&gio::Cancellable>).unwrap();
            adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
            let display = gtk::gdk::Display::default().unwrap();
            let css = gtk::CssProvider::new();
            css.load_from_data(include_str!("style.css"));
            gtk::style_context_add_provider_for_display(
                &display,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );

            let window = Dashboard::new(
                &app,
                Settings {
                    hebrew: true,
                    ..Settings::default()
                },
            );
            window.show_volumes(vec![Volume {
                key: "fixture".into(),
                mount: "/".into(),
                filesystem: "btrfs".into(),
                total: 128_000_000_000,
                free: 21_000_000_000,
            }]);
            let item = Item {
                target: Target {
                    category: Category::Temporary,
                    id: "/fixture/old-log".into(),
                    stamp: "fixture".into(),
                },
                bytes: Some(4096),
            };
            for category in Category::ALL {
                let items = if category == Category::Temporary {
                    vec![item.clone()]
                } else {
                    Vec::new()
                };
                window.show_inventory(Inventory::ready(category, items));
            }
            window.refresh_selection();
            window.window.present();
            settle();
            assert_eq!(window.window.direction(), gtk::TextDirection::Rtl);
            assert_eq!(window.rows[4].row.title(), "קבצים זמניים");
            if let Some(path) = std::env::var_os("DISKPILOT_TEST_SCREENSHOT") {
                let paintable = gtk::WidgetPaintable::new(Some(&window.window));
                let snapshot = gtk::Snapshot::new();
                paintable.snapshot(
                    &snapshot,
                    f64::from(window.window.width()),
                    f64::from(window.window.height()),
                );
                let surface = window.window.surface().unwrap();
                let renderer = gtk::gsk::Renderer::for_surface(&surface).unwrap();
                let texture = renderer.render_texture(snapshot.to_node().unwrap(), None);
                texture.save_to_png(path).unwrap();
                renderer.unrealize();
            }
            let applied = Rc::new(RefCell::new(Vec::new()));
            let result = applied.clone();
            review::present(
                &window.window,
                vec![item.clone()],
                window.txt,
                move |items| {
                    result.replace(items);
                },
            );
            settle();
            let dialog = gtk::Window::list_toplevels()
                .into_iter()
                .find_map(|w| w.downcast::<adw::Window>().ok())
                .expect("review window");
            assert!(applied.borrow().is_empty());
            find_button(dialog.upcast_ref(), "אישור…")
                .unwrap()
                .emit_clicked();
            settle();
            let alert = dialog
                .visible_dialog()
                .unwrap()
                .downcast::<adw::AlertDialog>()
                .unwrap();
            assert_eq!(alert.default_response().as_deref(), Some("back"));
            assert!(applied.borrow().is_empty());
            find_button(alert.upcast_ref(), "ניקוי הפריטים שנבחרו")
                .unwrap()
                .emit_clicked();
            settle();
            assert_eq!(applied.borrow()[0].target, item.target);
            window.window.close();
        });
    }
}
