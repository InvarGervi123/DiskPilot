use super::{button, label, scroll, show_message, text::Text};
use adw::prelude::*;
use diskpilot::{
    model::Outcome,
    state::{Settings, Store, Trend, sync_autostart},
    storage::{Volume, bytes, percent_free},
};
use gtk::{glib, pango};
use std::rc::Rc;

pub fn titled(text: &str) -> gtk::Label {
    label(text, &["section-title"])
}

pub fn column() -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 13);
    content.set_margin_top(18);
    content.set_margin_bottom(24);
    content.set_margin_start(18);
    content.set_margin_end(18);
    content
}

pub fn page(content: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder()
        .maximum_size(830)
        .tightening_threshold(660)
        .child(content)
        .build();
    scroll(&clamp)
}

fn date(timestamp: i64, format: &str) -> String {
    glib::DateTime::from_unix_local(timestamp)
        .and_then(|d| d.format(format))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn graph(rows: &[Trend]) -> gtk::DrawingArea {
    let samples: Vec<_> = rows
        .iter()
        .rev()
        .map(|row| (row.sampled, percent_free(&row.volume)))
        .collect();
    let area = gtk::DrawingArea::builder()
        .content_height(112)
        .hexpand(true)
        .build();
    area.add_css_class("card");
    area.set_draw_func(move |_, ctx, w, h| {
        let interval = (samples.last().unwrap().0 - samples[0].0).max(1) as f64;
        let w = f64::from(w);
        let h = f64::from(h);
        let point = |t: i64, free: f64| {
            (
                13.0 + (w - 26.0) * (t - samples[0].0) as f64 / interval,
                14.0 + (h - 28.0) * (1.0 - free),
            )
        };
        ctx.set_line_width(1.0);
        ctx.set_source_rgba(0.70, 0.61, 0.81, 0.28);
        for y in [14.0, h / 2.0, h - 14.0] {
            ctx.move_to(13.0, y);
            ctx.line_to(w - 13.0, y);
        }
        let _ = ctx.stroke();
        ctx.set_source_rgb(0.77, 0.59, 1.0);
        ctx.set_line_width(2.3);
        for &(time, value) in &samples {
            let (x, y) = point(time, value);
            ctx.line_to(x, y);
        }
        let _ = ctx.stroke();
        for &(time, value) in &samples {
            let (x, y) = point(time, value);
            ctx.arc(x, y, 2.4, 0.0, std::f64::consts::TAU);
            let _ = ctx.fill();
        }
    });
    area
}

pub fn outcome_details(parent: &adw::ApplicationWindow, outcomes: &[Outcome], txt: Text) {
    let heading = txt.get("Cleanup results", "תוצאות הניקוי");
    let dialog = adw::Window::builder()
        .title(heading)
        .transient_for(parent)
        .modal(true)
        .default_width(670)
        .default_height(470)
        .build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    let mut lines = String::new();
    for outcome in outcomes {
        use std::fmt::Write;
        let name = txt.name(outcome.target.category);
        let result = if outcome.success {
            txt.get("Completed", "הושלם")
        } else {
            txt.get("Failed or skipped", "נכשל או דולג")
        };
        let _ = writeln!(lines, "{name} • {result}\n{}", outcome.target.id);
        if let Some(detail) = &outcome.error {
            let _ = writeln!(lines, "{detail}");
        }
        lines.push('\n');
    }
    let display = gtk::TextView::builder()
        .editable(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(14)
        .bottom_margin(14)
        .left_margin(15)
        .right_margin(15)
        .build();
    display.buffer().set_text(&lines);
    toolbar.set_content(Some(&scroll(&display)));
    dialog.set_content(Some(&toolbar));
    dialog.present();
}

pub fn history(page: &gtk::Box, parent: &adw::ApplicationWindow, volumes: &[Volume], txt: Text) {
    while let Some(child) = page.first_child() {
        page.remove(&child);
    }
    let store = match Store::open() {
        Ok(store) => store,
        Err(e) => {
            page.append(&label(
                &format!(
                    "{}\n{e:#}",
                    txt.get("History unavailable", "ההיסטוריה אינה זמינה")
                ),
                &["dim-label"],
            ));
            return;
        }
    };

    page.append(&titled(
        txt.get("Available space over time", "שטח פנוי לאורך זמן"),
    ));
    if volumes.is_empty() {
        page.append(&label(
            txt.get(
                "Scan storage to record a sample.",
                "סרקו את האחסון כדי לתעד מדידה.",
            ),
            &["dim-label"],
        ));
    }
    for volume in volumes {
        let rows = match store.trends(&volume.key) {
            Ok(rows) => rows,
            Err(e) => {
                page.append(&label(&format!("{e:#}"), &["dim-label"]));
                continue;
            }
        };
        if rows.is_empty() {
            continue;
        }
        let heading = format!("{}  ·  {}", volume.mount.display(), volume.filesystem);
        page.append(&label(&heading, &["heading"]));
        if rows.len() > 1 {
            page.append(&graph(&rows));
        }
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        let details = adw::ExpanderRow::builder()
            .title(txt.get("Daily readings", "מדידות יומיות"))
            .build();
        details.set_expanded(rows.len() <= 1);
        for row in rows {
            let measurement = adw::ActionRow::builder()
                .title(date(row.sampled, "%Y-%m-%d"))
                .subtitle(format!(
                    "{} ({:.1}%)",
                    bytes(row.volume.free),
                    percent_free(&row.volume) * 100.0
                ))
                .build();
            details.add_row(&measurement);
        }
        list.append(&details);
        page.append(&list);
    }

    page.append(&titled(txt.get("Cleanup history", "היסטוריית ניקוי")));
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    match store.history() {
        Ok(entries) if !entries.is_empty() => {
            for entry in entries {
                let summary = if let Some(succeeded) = entry.succeeded {
                    format!(
                        "{succeeded}/{} {}  ·  {} {}",
                        entry.selected,
                        txt.get("completed", "הושלמו"),
                        txt.delta(entry.delta),
                        txt.get("free-space change", "שינוי בשטח הפנוי")
                    )
                } else {
                    format!(
                        "{}  ·  {} {}",
                        txt.get("Outcome unrecorded", "התוצאה לא תועדה"),
                        entry.selected,
                        txt.get("selected", "נבחרו")
                    )
                };
                let row = adw::ActionRow::builder()
                    .title(date(entry.started, "%Y-%m-%d  %H:%M"))
                    .subtitle(summary)
                    .build();
                if !entry.detail.is_empty() {
                    let detail = Rc::new(entry.detail);
                    let view = button(txt.get("Details", "פרטים"), None);
                    view.set_valign(gtk::Align::Center);
                    row.add_suffix(&view);
                    let parent = parent.downgrade();
                    view.connect_clicked(move |_| {
                        if let Some(parent) = parent.upgrade() {
                            outcome_details(&parent, &detail, txt);
                        }
                    });
                }
                list.append(&row);
            }
        }
        Ok(_) => page.append(&label(
            txt.get("No cleanups recorded yet.", "עדיין לא תועדו פעולות ניקוי."),
            &["dim-label"],
        )),
        Err(e) => page.append(&label(&format!("{e:#}"), &["dim-label"])),
    }
    if list.first_child().is_some() {
        page.append(&list);
    }
}

fn switch(title: &str, subtitle: &str, active: bool) -> (adw::ActionRow, gtk::Switch) {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .build();
    let control = gtk::Switch::builder()
        .active(active)
        .valign(gtk::Align::Center)
        .build();
    row.add_suffix(&control);
    row.set_activatable_widget(Some(&control));
    (row, control)
}

pub fn settings(
    parent: &adw::ApplicationWindow,
    initial: &Settings,
    txt: Text,
    saved: impl Fn(Settings) + 'static,
) -> gtk::ScrolledWindow {
    let content = column();
    content.append(&titled(txt.get("Storage and startup", "אחסון והפעלה")));
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let threshold_row = adw::ActionRow::builder()
        .title(txt.get("Low storage threshold (%)", "סף שטח אחסון נמוך (%)"))
        .subtitle(txt.get(
            "Warn when free space on a monitored volume falls below this percentage.",
            "הצגת אזהרה כאשר השטח הפנוי בכונן מנוטר יורד מתחת לאחוז זה.",
        ))
        .build();
    let threshold = gtk::SpinButton::with_range(1.0, 99.0, 1.0);
    threshold.set_value(f64::from(initial.threshold));
    threshold.set_valign(gtk::Align::Center);
    threshold_row.add_suffix(&threshold);
    list.append(&threshold_row);
    let (startup_row, startup) = switch(
        txt.get("Launch after login", "הפעלה לאחר הכניסה"),
        txt.get(
            "Uses the desktop’s XDG Autostart support.",
            "משתמש בתמיכת שולחן העבודה בהפעלה אוטומטית של XDG.",
        ),
        initial.autostart,
    );
    let (low_row, low) = switch(
        txt.get(
            "Show only when storage is low at login",
            "הצגה בכניסה רק כאשר השטח נמוך",
        ),
        txt.get(
            "Records a reading quietly when space is above the threshold.",
            "כאשר השטח מעל הסף, המדידה מתועדת ללא פתיחת חלון.",
        ),
        initial.low_only,
    );
    let (language_row, language) = switch(
        txt.get("Hebrew interface", "ממשק בעברית"),
        txt.get(
            "Restart DiskPilot to switch language and text direction.",
            "יש להפעיל מחדש את DiskPilot לשינוי השפה וכיוון הכתיבה.",
        ),
        initial.hebrew,
    );
    for row in [&startup_row, &low_row, &language_row] {
        list.append(row);
    }
    low.set_sensitive(initial.autostart);
    let weak = low.downgrade();
    startup.connect_active_notify(move |startup| {
        if let Some(low) = weak.upgrade() {
            low.set_sensitive(startup.is_active());
        }
    });
    content.append(&list);
    let save = button(
        txt.get("Save preferences", "שמירת העדפות"),
        Some("suggested-action"),
    );
    save.set_halign(gtk::Align::End);
    content.append(&save);
    let parent = parent.downgrade();
    save.connect_clicked(move |_| {
        let next = Settings {
            threshold: threshold.value_as_int() as u8,
            autostart: startup.is_active(),
            low_only: low.is_active(),
            hebrew: language.is_active(),
        };
        let result = (|| {
            let store = Store::open()?;
            let previous = store.settings()?;
            // The desktop entry uses the same app ID and overrides system defaults.
            sync_autostart(next.autostart)?;
            if let Err(error) = store.save_settings(&next) {
                if let Err(restore) = sync_autostart(previous.autostart) {
                    return Err(error.context(format!(
                        "Could not restore autostart preference: {restore:#}"
                    )));
                }
                return Err(error);
            }
            Ok(())
        })();
        if let Some(parent) = parent.upgrade() {
            match result {
                Ok(()) => {
                    saved(next);
                    show_message(&parent, txt.get("Preferences saved", "ההעדפות נשמרו"), "");
                }
                Err(error) => show_message(
                    &parent,
                    txt.get("Preferences could not be saved", "לא ניתן לשמור את ההעדפות"),
                    &format!("{error:#}"),
                ),
            }
        }
    });
    page(&content)
}

pub fn storage_panel() -> (
    gtk::Box,
    gtk::DropDown,
    gtk::Label,
    gtk::Label,
    gtk::ProgressBar,
) {
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 10);
    panel.add_css_class("storage-panel");
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 9);
    let icon = gtk::Image::from_icon_name("drive-harddisk-symbolic");
    icon.add_css_class("provider-icon");
    header.append(&icon);
    let list = gtk::DropDown::from_strings(&[]);
    header.append(&list);
    panel.append(&header);
    let amount = label("—", &["storage-amount"]);
    amount.set_ellipsize(pango::EllipsizeMode::End);
    panel.append(&amount);
    let bar = gtk::ProgressBar::new();
    panel.append(&bar);
    let details = label("", &["dim-label"]);
    panel.append(&details);
    (panel, list, amount, details, bar)
}
