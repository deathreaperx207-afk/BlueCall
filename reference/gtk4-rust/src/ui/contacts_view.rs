//! The Contacts tab: the phone's phonebook with search, alphabetical
//! sections and a fast-scroll index.

use std::cell::RefCell;

use gtk::prelude::*;

use super::overlay::Dispatch;
use super::widgets::{avatar, ellipsized_label, label, on_click};
use crate::contacts::Contact;
use crate::core::event::Event;
use crate::core::state::AppState;
use crate::core::time::Timestamp;

/// One row of the flattened list.
enum ContactItem {
    Header(char),
    Contact(Contact),
}

type Key = (u64, u64, Option<String>, String);

pub struct ContactsView {
    root: gtk::Box,
    search: gtk::SearchEntry,
    list: gtk::ListView,
    store: gtk::gio::ListStore,
    index: gtk::Box,
    status: gtk::Label,
    /// `(letter, position in the list)` for the fast-scroll index.
    sections: RefCell<Vec<(char, u32)>>,
    rendered: RefCell<Option<Key>>,
}

impl ContactsView {
    pub fn new(dispatch: Dispatch) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_vexpand(true);

        let title = label("Contacts", "section-title");
        title.set_xalign(0.0);
        root.append(&title);

        let search = gtk::SearchEntry::new();
        search.add_css_class("blu");
        search.set_placeholder_text(Some("Search name or number"));
        search.set_margin_start(16);
        search.set_margin_end(16);
        search.set_margin_top(6);
        {
            let dispatch = dispatch.clone();
            search.connect_search_changed(move |entry| {
                dispatch(Event::ContactsQueryChanged {
                    query: entry.text().to_string(),
                })
            });
        }
        root.append(&search);

        let status = label("", "empty-state");
        status.set_xalign(0.0);
        status.set_wrap(true);
        status.set_visible(false);
        root.append(&status);

        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.set_vexpand(true);
        let scroller = gtk::ScrolledWindow::new();
        scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroller.set_hexpand(true);
        scroller.set_vexpand(true);

        let store = gtk::gio::ListStore::new::<gtk::glib::BoxedAnyObject>();
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, object| {
            let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let root = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            root.set_margin_end(8);
            root.set_margin_top(7);
            root.set_margin_bottom(7);

            let header = label("", "section-header");
            header.set_hexpand(true);
            header.set_xalign(0.0);
            root.append(&header);

            let avatar_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
            avatar_slot.set_valign(gtk::Align::Center);
            avatar_slot.set_margin_start(16);
            root.append(&avatar_slot);

            let text = gtk::Box::new(gtk::Orientation::Vertical, 1);
            text.set_hexpand(true);
            text.set_valign(gtk::Align::Center);
            text.append(&ellipsized_label("", "row-title"));
            text.append(&ellipsized_label("", "row-sub"));
            root.append(&text);

            item.set_child(Some(&root));
        });
        factory.connect_bind(|_, object| {
            let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
                return;
            };
            let Some(object) = item.item().and_downcast::<gtk::glib::BoxedAnyObject>() else {
                return;
            };
            let Some(root) = item.child().and_downcast::<gtk::Box>() else {
                return;
            };
            let data = object.borrow::<ContactItem>();
            let header = root.first_child().and_downcast::<gtk::Label>();
            let avatar_slot = header
                .as_ref()
                .and_then(|h| h.next_sibling())
                .and_downcast::<gtk::Box>();
            let text = avatar_slot
                .as_ref()
                .and_then(|a| a.next_sibling())
                .and_downcast::<gtk::Box>();
            match &*data {
                ContactItem::Header(letter) => {
                    if let Some(header) = &header {
                        header.set_text(&letter.to_string());
                        header.set_visible(true);
                    }
                    if let Some(slot) = &avatar_slot {
                        slot.set_visible(false);
                    }
                    if let Some(text) = &text {
                        text.set_visible(false);
                    }
                }
                ContactItem::Contact(contact) => {
                    if let Some(header) = &header {
                        header.set_visible(false);
                    }
                    if let Some(slot) = &avatar_slot {
                        while let Some(child) = slot.first_child() {
                            slot.remove(&child);
                        }
                        slot.append(&avatar(40, &contact.display_name, contact.photo.as_deref()));
                        slot.set_visible(true);
                    }
                    if let Some(text) = &text {
                        if let Some(title) = text.first_child().and_downcast::<gtk::Label>() {
                            title.set_text(&contact.display_name);
                        }
                        if let Some(sub) = text.last_child().and_downcast::<gtk::Label>() {
                            let numbers: Vec<String> =
                                contact.numbers.iter().map(|n| n.number.clone()).collect();
                            sub.set_text(&numbers.join(" · "));
                            sub.set_visible(!numbers.is_empty());
                        }
                        text.set_visible(true);
                    }
                }
            }
        });

        let selection = gtk::SingleSelection::new(Some(store.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);
        let list = gtk::ListView::new(Some(selection), Some(factory));
        list.set_single_click_activate(true);
        list.add_css_class("list");
        {
            let dispatch = dispatch.clone();
            let store = store.clone();
            list.connect_activate(move |_, position| {
                let Some(object) = store
                    .item(position)
                    .and_downcast::<gtk::glib::BoxedAnyObject>()
                else {
                    return;
                };
                let data = object.borrow::<ContactItem>();
                if let ContactItem::Contact(contact) = &*data {
                    dispatch(Event::ContactOpened {
                        id: Some(contact.id.clone()),
                    });
                }
            });
        }
        scroller.set_child(Some(&list));
        body.append(&scroller);

        let index = gtk::Box::new(gtk::Orientation::Vertical, 0);
        index.add_css_class("index-bar");
        index.set_valign(gtk::Align::Center);
        body.append(&index);
        root.append(&body);

        Self {
            root,
            search,
            list,
            store,
            index,
            status,
            sections: RefCell::new(Vec::new()),
            rendered: RefCell::new(None),
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.root
    }

    pub fn sync(&self, state: &AppState, _now: Timestamp) {
        let phone = state.selected_phone_address();
        let key: Key = (
            state.contacts_version,
            state.dialer_version,
            phone.clone(),
            state.dialer.contacts_query.clone(),
        );
        if *self.rendered.borrow() == Some(key.clone()) {
            return;
        }
        *self.rendered.borrow_mut() = Some(key);

        if self.search.text() != state.dialer.contacts_query {
            self.search.set_text(&state.dialer.contacts_query);
        }

        let mut items: Vec<gtk::glib::BoxedAnyObject> = Vec::new();
        let mut sections: Vec<(char, u32)> = Vec::new();
        let mut message: Option<String> = None;
        match phone
            .as_ref()
            .and_then(|address| state.contacts.get(address))
        {
            None => message = Some("Select a paired phone to see its contacts.".to_string()),
            Some(entry) if entry.loading => {
                message = Some("Loading contacts from the phone…".to_string())
            }
            Some(entry) if entry.error.is_some() => {
                message = Some(entry.error.clone().unwrap_or_default())
            }
            Some(entry) => {
                let matches = entry.store.search(&state.dialer.contacts_query, usize::MAX);
                if matches.is_empty() {
                    message = Some(if entry.store.is_empty() {
                        "The phone did not return any contacts.".to_string()
                    } else {
                        "No contacts match this search.".to_string()
                    });
                }
                let mut current: Option<char> = None;
                for contact in matches {
                    let letter = contact.section();
                    if current != Some(letter) {
                        current = Some(letter);
                        sections.push((letter, items.len() as u32));
                        items.push(gtk::glib::BoxedAnyObject::new(ContactItem::Header(letter)));
                    }
                    items.push(gtk::glib::BoxedAnyObject::new(ContactItem::Contact(
                        contact.clone(),
                    )));
                }
            }
        }
        self.store.remove_all();
        for item in &items {
            self.store.append(item);
        }
        *self.sections.borrow_mut() = sections;

        // Fast-scroll index.
        while let Some(child) = self.index.first_child() {
            self.index.remove(&child);
        }
        for (letter, position) in self.sections.borrow().iter() {
            let cell = label(&letter.to_string(), "index-letter");
            cell.set_xalign(0.5);
            let list = self.list.clone();
            let position = *position;
            on_click(&cell, move |_, _| {
                list.scroll_to(position, gtk::ListScrollFlags::NONE, None);
            });
            self.index.append(&cell);
        }
        self.index.set_visible(!self.sections.borrow().is_empty());

        self.status.set_visible(message.is_some());
        self.status.set_text(message.as_deref().unwrap_or(""));
    }
}
