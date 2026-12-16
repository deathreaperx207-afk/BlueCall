//! The Recents tab: call history from the phone, with filters and search.

use std::cell::RefCell;

use gtk::prelude::*;

use super::format_mm_ss;
use super::icons::{Icon, IconView, Rgba};
use super::overlay::Dispatch;
use super::widgets::{avatar, circle_button, ellipsized_label, icon_button, label};
use crate::core::event::Event;
use crate::core::state::AppState;
use crate::core::time::Timestamp;
use crate::recents::{CallKind, CallRecord, RecentsFilter};

type Key = (u64, u64, u64, RecentsFilter, String, Option<String>, bool);

pub struct RecentsView {
    root: gtk::Box,
    chips: Vec<(RecentsFilter, gtk::Button)>,
    search: gtk::SearchEntry,
    status: gtk::Label,
    list: gtk::ListBox,
    rendered: RefCell<Option<Key>>,
    dispatch: Dispatch,
}

impl RecentsView {
    pub fn new(dispatch: Dispatch) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_vexpand(true);

        let header = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let title = label("Recents", "section-title");
        title.set_hexpand(true);
        title.set_xalign(0.0);
        header.append(&title);
        let (refresh, _) = icon_button(Icon::Refresh, 18, &["round", "small"], Rgba::SECONDARY);
        refresh.set_tooltip_text(Some("Refresh call history"));
        {
            let dispatch = dispatch.clone();
            refresh.connect_clicked(move |_| dispatch(Event::RecentsRequested { refresh: true }));
        }
        refresh.set_valign(gtk::Align::Center);
        refresh.set_margin_end(10);
        header.append(&refresh);
        root.append(&header);

        let search = gtk::SearchEntry::new();
        search.add_css_class("blu");
        search.set_placeholder_text(Some("Search calls"));
        search.set_margin_start(16);
        search.set_margin_end(16);
        search.set_margin_top(6);
        {
            let dispatch = dispatch.clone();
            search.connect_search_changed(move |entry| {
                dispatch(Event::RecentsQueryChanged {
                    query: entry.text().to_string(),
                })
            });
        }
        root.append(&search);

        let chip_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        chip_row.set_margin_start(16);
        chip_row.set_margin_end(16);
        chip_row.set_margin_top(10);
        chip_row.set_margin_bottom(4);
        let mut chips = Vec::new();
        for filter in RecentsFilter::ALL {
            let chip = gtk::Button::with_label(filter.label());
            chip.set_has_frame(false);
            chip.set_focus_on_click(false);
            chip.set_cursor_from_name(Some("pointer"));
            chip.add_css_class("blu");
            chip.add_css_class("chip");
            {
                let dispatch = dispatch.clone();
                chip.connect_clicked(move |_| dispatch(Event::RecentsFilterChanged(filter)));
            }
            chip_row.append(&chip);
            chips.push((filter, chip));
        }
        root.append(&chip_row);

        let status = label("", "empty-state");
        status.set_xalign(0.0);
        status.set_wrap(true);
        status.set_visible(false);
        root.append(&status);

        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.set_vexpand(true);
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("list");
        scroller.set_child(Some(&list));
        root.append(&scroller);

        Self {
            root,
            chips,
            search,
            status,
            list,
            rendered: RefCell::new(None),
            dispatch,
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn sync(&self, state: &AppState, _now: Timestamp) {
        let phone = state.selected_phone_address();
        let key: Key = (
            state.recents_version,
            state.contacts_version,
            state.dialer_version,
            state.dialer.recents_filter,
            state.dialer.recents_query.clone(),
            phone.clone(),
            state.selected_contacts().is_some(),
        );
        if *self.rendered.borrow() == Some(key.clone()) {
            return;
        }
        *self.rendered.borrow_mut() = Some(key);

        for (filter, chip) in &self.chips {
            if *filter == state.dialer.recents_filter {
                chip.add_css_class("on");
            } else {
                chip.remove_css_class("on");
            }
        }
        if self.search.text() != state.dialer.recents_query {
            self.search.set_text(&state.dialer.recents_query);
        }

        self.list.remove_all();
        let mut messages: Vec<String> = Vec::new();
        let entry = phone
            .as_ref()
            .and_then(|address| state.recents.get(address));
        match entry {
            None => messages.push("Select a paired phone to see its call history.".to_string()),
            Some(entry) if entry.loading => {
                messages.push("Loading call history from the phone…".to_string())
            }
            Some(entry) if entry.error.is_some() => {
                messages.push(entry.error.clone().unwrap_or_default())
            }
            Some(entry) => {
                let contacts = state.selected_contacts().map(|c| c.store.as_ref());
                let records = entry.store.search(
                    state.dialer.recents_filter,
                    &state.dialer.recents_query,
                    contacts,
                );
                if records.is_empty() {
                    if entry.store.is_empty() {
                        messages.push("The phone did not return any calls.".to_string());
                    } else {
                        messages.push("No calls match this filter.".to_string());
                    }
                }
                for record in records {
                    self.list.append(&self.row(record, contacts));
                }
                messages.extend(entry.notes.iter().cloned());
            }
        }
        let has_messages = !messages.is_empty();
        self.status.set_visible(has_messages);
        self.status.set_text(&messages.join("\n"));
    }

    fn row(
        &self,
        record: &CallRecord,
        contacts: Option<&crate::contacts::ContactStore>,
    ) -> gtk::ListBoxRow {
        let row = gtk::ListBoxRow::new();
        row.set_activatable(false);
        row.add_css_class("list-row");
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        content.set_margin_start(16);
        content.set_margin_end(12);
        content.set_margin_top(8);
        content.set_margin_bottom(8);

        let title = record.display_title(contacts);
        content.append(&avatar(40, &title, None));

        let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
        text.set_hexpand(true);
        text.set_valign(gtk::Align::Center);
        text.append(&ellipsized_label(&title, "row-title"));

        let sub = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let (icon, color) = match record.kind {
            CallKind::Incoming => (Icon::CallIncoming, Rgba::SECONDARY),
            CallKind::Outgoing => (Icon::CallOutgoing, Rgba::SECONDARY),
            CallKind::Missed => (Icon::CallMissed, Rgba::RED),
            CallKind::Unknown => (Icon::History, Rgba::SECONDARY),
        };
        let kind_icon = IconView::new(icon, 14, color);
        sub.append(kind_icon.widget());
        let mut parts = vec![record.kind.label().to_string()];
        if let Some(timestamp) = &record.timestamp {
            parts.push(timestamp.format());
        }
        if let Some(duration) = record.duration_secs {
            parts.push(format_mm_ss(u64::from(duration)));
        }
        sub.append(&ellipsized_label(&parts.join(" · "), "row-sub"));
        text.append(&sub);
        content.append(&text);

        let (call, _) = circle_button(Icon::Phone, "small", "green");
        call.set_tooltip_text(Some("Call back"));
        let number = record.number.clone();
        call.set_sensitive(number.is_some() && self.can_dial());
        content.append(&call);
        row.set_child(Some(&content));

        if let Some(number) = number {
            let dispatch = self.dispatch.clone();
            // Only the button places a call; a stray click on the row must not.
            call.connect_clicked(move |_| {
                dispatch(Event::UserDial {
                    number: number.clone(),
                })
            });
        }
        row
    }

    fn can_dial(&self) -> bool {
        // Kept simple: the reducer rejects a dial when no phone is connected.
        true
    }
}
