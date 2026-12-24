//! The tray menu: built from the [`MenuItem`] list each time it is shown.
//!
//! Port: Electron drew its own menu (`Menu.buildFromTemplate`,
//! `electron.js:4901`); this is the native Win32 popup menu.

use crate::MenuItem;

/// One entry ready for `AppendMenuW`. Commands are numbered from 1 in the
/// order the items appear, so any `u32` id works (0 included) and
/// `TrackPopupMenuEx`'s 0 still means "nothing chosen".
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Item {
        command: u32,
        label: String,
        checked: bool,
    },
    Separator,
    Submenu {
        label: String,
        entries: Vec<Entry>,
    },
}

/// A menu label shown as written: Win32 menus treat `&` as the start of a
/// keyboard mnemonic, so each one is doubled.
pub(crate) fn escape_label(label: &str) -> String {
    label.replace('&', "&&")
}

/// The entries for `items`, and the item ids by command (`ids[command - 1]`).
pub(crate) fn plan(items: &[MenuItem]) -> (Vec<Entry>, Vec<u32>) {
    fn walk(items: &[MenuItem], ids: &mut Vec<u32>) -> Vec<Entry> {
        items
            .iter()
            .map(|item| match item {
                MenuItem::Item { id, label } => {
                    ids.push(*id);
                    Entry::Item {
                        command: ids.len() as u32,
                        label: escape_label(label),
                        checked: false,
                    }
                }
                MenuItem::Check { id, label, checked } => {
                    ids.push(*id);
                    Entry::Item {
                        command: ids.len() as u32,
                        label: escape_label(label),
                        checked: *checked,
                    }
                }
                MenuItem::Separator => Entry::Separator,
                MenuItem::Submenu { label, items } => Entry::Submenu {
                    label: escape_label(label),
                    entries: walk(items, ids),
                },
            })
            .collect()
    }
    let mut ids = Vec::new();
    let entries = walk(items, &mut ids);
    (entries, ids)
}

/// The item id for what `TrackPopupMenuEx` returned; `None` for 0 (the menu
/// was dismissed) or anything unknown.
pub(crate) fn chosen(ids: &[u32], command: i32) -> Option<u32> {
    let index = usize::try_from(command).ok()?.checked_sub(1)?;
    ids.get(index).copied()
}

#[cfg(windows)]
pub(crate) use win::PopupMenu;

#[cfg(windows)]
mod win {
    use super::Entry;
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, HMENU, MF_CHECKED, MF_POPUP, MF_SEPARATOR,
        MF_STRING,
    };
    use windows::core::{HSTRING, PCWSTR};

    /// A popup menu, destroyed (with its submenus) when dropped.
    pub(crate) struct PopupMenu(pub HMENU);

    impl Drop for PopupMenu {
        fn drop(&mut self) {
            // SAFETY: the menu came from CreatePopupMenu and is destroyed
            // once; destroying it also destroys the submenus appended to it.
            let _ = unsafe { DestroyMenu(self.0) };
        }
    }

    impl PopupMenu {
        pub(crate) fn build(entries: &[Entry]) -> Option<PopupMenu> {
            // SAFETY: no arguments.
            let menu = PopupMenu(unsafe { CreatePopupMenu() }.ok()?);
            for entry in entries {
                // SAFETY: the label strings live for each call; a submenu
                // handle passed with MF_POPUP becomes owned by `menu`.
                let appended = unsafe {
                    match entry {
                        Entry::Item {
                            command,
                            label,
                            checked,
                        } => {
                            let flags = if *checked {
                                MF_STRING | MF_CHECKED
                            } else {
                                MF_STRING
                            };
                            AppendMenuW(
                                menu.0,
                                flags,
                                *command as usize,
                                &HSTRING::from(label.as_str()),
                            )
                        }
                        Entry::Separator => AppendMenuW(menu.0, MF_SEPARATOR, 0, PCWSTR::null()),
                        Entry::Submenu { label, entries } => match PopupMenu::build(entries) {
                            Some(submenu) => {
                                let handle = submenu.0;
                                let result = AppendMenuW(
                                    menu.0,
                                    MF_STRING | MF_POPUP,
                                    handle.0 as usize,
                                    &HSTRING::from(label.as_str()),
                                );
                                if result.is_ok() {
                                    // Now owned by `menu`
                                    std::mem::forget(submenu);
                                }
                                result
                            }
                            None => continue,
                        },
                    }
                };
                if appended.is_err() {
                    log::warn!("tt-shell: couldn't add a tray menu entry: {entry:?}");
                }
            }
            Some(menu)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ampersands_show_as_written() {
        assert_eq!(escape_label("Refresh & rescan"), "Refresh && rescan");
        assert_eq!(escape_label("&&"), "&&&&");
        assert_eq!(escape_label("Settings"), "Settings");
    }

    #[test]
    fn commands_number_the_items_in_order_through_submenus() {
        let items = vec![
            MenuItem::Check {
                id: 50,
                label: "Pause time adjustments".into(),
                checked: true,
            },
            MenuItem::Separator,
            MenuItem::Submenu {
                label: "Profiles".into(),
                items: vec![
                    MenuItem::Item {
                        id: 0,
                        label: "Day & night".into(),
                    },
                    MenuItem::Item {
                        id: 7,
                        label: "Movie".into(),
                    },
                ],
            },
            MenuItem::Item {
                id: u32::MAX,
                label: "Quit".into(),
            },
        ];
        let (entries, ids) = plan(&items);
        assert_eq!(ids, [50, 0, 7, u32::MAX]);
        assert_eq!(
            entries,
            [
                Entry::Item {
                    command: 1,
                    label: "Pause time adjustments".into(),
                    checked: true
                },
                Entry::Separator,
                Entry::Submenu {
                    label: "Profiles".into(),
                    entries: vec![
                        Entry::Item {
                            command: 2,
                            label: "Day && night".into(),
                            checked: false
                        },
                        Entry::Item {
                            command: 3,
                            label: "Movie".into(),
                            checked: false
                        },
                    ]
                },
                Entry::Item {
                    command: 4,
                    label: "Quit".into(),
                    checked: false
                },
            ]
        );
        assert_eq!(chosen(&ids, 0), None);
        assert_eq!(chosen(&ids, 2), Some(0));
        assert_eq!(chosen(&ids, 4), Some(u32::MAX));
        assert_eq!(chosen(&ids, 5), None);
        assert_eq!(chosen(&ids, -1), None);
    }

    /// Builds (but never shows) a real menu.
    #[cfg(windows)]
    #[test]
    fn builds_a_native_menu() {
        use windows::Win32::UI::WindowsAndMessaging::GetMenuItemCount;
        let (entries, _) = plan(&[
            MenuItem::Item {
                id: 1,
                label: "A".into(),
            },
            MenuItem::Separator,
            MenuItem::Submenu {
                label: "B".into(),
                items: vec![MenuItem::Item {
                    id: 2,
                    label: "C".into(),
                }],
            },
        ]);
        let menu = PopupMenu::build(&entries).expect("menu");
        // SAFETY: a live menu handle.
        assert_eq!(unsafe { GetMenuItemCount(Some(menu.0)) }, 3);
    }
}
