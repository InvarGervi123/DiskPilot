use super::{button, label, scroll, text::Text};
use adw::prelude::*;
use diskpilot::model::{Item, MAX_ITEMS, estimate};
use gtk::glib;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const PAGE: usize = 60;

struct Review {
    text: Text,
    items: Vec<Item>,
    selected: RefCell<Vec<bool>>,
    page: Cell<usize>,
    list: gtk::ListBox,
    search: gtk::SearchEntry,
    prev: gtk::Button,
    next: gtk::Button,
    position: gtk::Label,
    total: gtk::Label,
    confirm: gtk::Button,
}

impl Review {
    fn selected(&self) -> Vec<Item> {
        self.items
            .iter()
            .zip(self.selected.borrow().iter())
            .filter(|(_, selected)| **selected)
            .map(|(item, _)| item.clone())
            .collect()
    }

    fn update_total(&self) {
        let items = self.selected();
        let (bytes, unknown) = estimate(&items);
        self.total.set_label(&format!(
            "{} {}  ·  {}",
            items.len(),
            self.text.get("selected", "נבחרו"),
            self.text.size(bytes, unknown)
        ));
        self.confirm
            .set_sensitive(!items.is_empty() && items.len() <= MAX_ITEMS);
    }

    fn render(self: &Rc<Self>) {
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        let query = self.search.text().trim().to_lowercase();
        let entries: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                query.is_empty()
                    || i.target.id.to_lowercase().contains(&query)
                    || self
                        .text
                        .name(i.target.category)
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        let pages = entries.len().div_ceil(PAGE).max(1);
        let page = self.page.get().min(pages - 1);
        self.page.set(page);
        self.prev.set_sensitive(page > 0);
        self.next.set_sensitive(page + 1 < pages);
        self.position
            .set_label(&format!("{} / {}", page + 1, pages));
        for (index, item) in entries.into_iter().skip(page * PAGE).take(PAGE) {
            let size = self
                .text
                .size(item.bytes.unwrap_or_default(), item.bytes.is_none());
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(self.text.number(&item.target.id))
                .title_lines(2)
                .subtitle(format!(
                    "{}  ·  {size}",
                    self.text.name(item.target.category)
                ))
                .build();
            row.set_tooltip_text(Some(&format!(
                "{}\n{}",
                item.target.id,
                self.text.policy(item.target.category)
            )));
            if item.target.category.caution() {
                row.add_css_class("risk");
            }
            let check = gtk::CheckButton::new();
            check.set_active(self.selected.borrow()[index]);
            check.set_valign(gtk::Align::Center);
            row.add_prefix(&check);
            row.set_activatable_widget(Some(&check));
            let weak = Rc::downgrade(self);
            check.connect_toggled(move |check| {
                if let Some(review) = weak.upgrade() {
                    review.selected.borrow_mut()[index] = check.is_active();
                    review.update_total();
                }
            });
            self.list.append(&row);
        }
        if self.list.first_child().is_none() {
            let empty = label(
                self.text.get("No matching items", "אין פריטים תואמים"),
                &["dim-label"],
            );
            empty.set_margin_top(18);
            empty.set_margin_bottom(18);
            self.list.append(&empty);
        }
        self.update_total();
    }
}

pub fn present(
    parent: &adw::ApplicationWindow,
    items: Vec<Item>,
    text: Text,
    apply: impl FnOnce(Vec<Item>) + 'static,
) {
    let dialog = adw::Window::builder()
        .title(text.get("Review cleanup", "סקירת ניקוי"))
        .transient_for(parent)
        .modal(true)
        .default_width(760)
        .default_height(630)
        .build();
    let layout = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    layout.add_top_bar(&header);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(14);
    content.set_margin_bottom(14);
    content.set_margin_start(18);
    content.set_margin_end(18);

    let notice = label(text.get(
        "Review the exact targets below. Clear any item you want to keep. Selected operations can permanently remove data.",
        "בדקו את הפריטים המדויקים שלהלן. בטלו את הסימון של כל פריט שתרצו לשמור. פעולות שסומנו עלולות להסיר נתונים לצמיתות.",
    ), &["dim-label"]);
    content.append(&notice);

    let search = gtk::SearchEntry::builder()
        .placeholder_text(text.get("Find a reviewed item", "חיפוש פריט לסקירה"))
        .build();
    content.append(&search);
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    let scroller = scroll(&list);
    scroller.set_vexpand(true);
    content.append(&scroller);

    let navigation = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    navigation.set_halign(gtk::Align::Center);
    let prev = button(text.get("Previous", "הקודם"), None);
    let next = button(text.get("Next", "הבא"), None);
    let position = label("", &["numeric"]);
    for widget in [
        prev.upcast_ref::<gtk::Widget>(),
        position.upcast_ref(),
        next.upcast_ref(),
    ] {
        navigation.append(widget);
    }
    content.append(&navigation);
    layout.set_content(Some(&content));

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 9);
    footer.add_css_class("selection-panel");
    let total = label("", &["dim-label"]);
    total.set_hexpand(true);
    footer.append(&total);
    let back = button(text.get("Back", "חזרה"), None);
    let confirm = button(text.get("Confirm…", "אישור…"), Some("suggested-action"));
    footer.append(&back);
    footer.append(&confirm);
    layout.add_bottom_bar(&footer);
    dialog.set_content(Some(&layout));

    let count = items.len();
    let review = Rc::new(Review {
        text,
        items,
        selected: RefCell::new(vec![true; count]),
        page: Cell::new(0),
        list,
        search,
        prev,
        next,
        position,
        total,
        confirm,
    });
    review.render();
    // The dialog owns the review state through this signal.
    let hold = review.clone();
    dialog.connect_close_request(move |_| {
        let _ = &hold;
        glib::Propagation::Proceed
    });
    let weak = Rc::downgrade(&review);
    review.search.connect_search_changed(move |_| {
        if let Some(review) = weak.upgrade() {
            review.page.set(0);
            review.render();
        }
    });
    for (button, forward) in [(&review.prev, false), (&review.next, true)] {
        let weak = Rc::downgrade(&review);
        button.connect_clicked(move |_| {
            if let Some(review) = weak.upgrade() {
                let page = review.page.get();
                review.page.set(if forward {
                    page + 1
                } else {
                    page.saturating_sub(1)
                });
                review.render();
            }
        });
    }
    let weak_dialog = dialog.downgrade();
    back.connect_clicked(move |_| {
        if let Some(dialog) = weak_dialog.upgrade() {
            dialog.close();
        }
    });
    let weak = Rc::downgrade(&review);
    let weak_dialog = dialog.downgrade();
    let apply = Rc::new(RefCell::new(Some(apply)));
    review.confirm.connect_clicked(move |_| {
        let (Some(review), Some(dialog)) = (weak.upgrade(), weak_dialog.upgrade()) else {
            return;
        };
        let selection = review.selected();
        if selection.is_empty() || selection.len() > MAX_ITEMS {
            return;
        }
        let description = format!(
            "{} {}\n{}",
            selection.len(),
            text.get("items will be processed.", "פריטים יעובדו."),
            text.get(
                "Cleanup cannot be undone here.",
                "אי אפשר לבטל את הניקוי מתוך היישום."
            ),
        );
        let alert = adw::AlertDialog::new(
            Some(text.get(
                "Permanently clean selection?",
                "לנקות את הפריטים שנבחרו לצמיתות?",
            )),
            Some(&description),
        );
        alert.add_responses(&[
            ("back", text.get("Back", "חזרה")),
            ("clean", text.get("Clean selected", "ניקוי הפריטים שנבחרו")),
        ]);
        alert.set_response_appearance("clean", adw::ResponseAppearance::Destructive);
        alert.set_default_response(Some("back"));
        alert.set_close_response("back");
        let apply = apply.clone();
        let weak_dialog = dialog.downgrade();
        alert.choose(
            Some(&dialog),
            None::<&gtk::gio::Cancellable>,
            move |response| {
                if response == "clean"
                    && let Some(apply) = apply.borrow_mut().take()
                {
                    apply(selection);
                    if let Some(dialog) = weak_dialog.upgrade() {
                        dialog.close();
                    }
                }
            },
        );
    });
    dialog.present();
}
