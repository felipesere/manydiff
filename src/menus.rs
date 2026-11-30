//! The native menu bar: app, File, Edit, Conflict, View, Window, Help.
//!
//! macOS shows each item's shortcut from the *first* key binding registered
//! for its action, so `ui::bind_keys` registers modifier shortcuts (⌘…)
//! before the bare vim-style keys. A bare key as a menu key equivalent could
//! otherwise swallow typing in the editor.

use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::{App, KeyBinding, Menu, MenuItem, OsAction, PromptLevel, SystemMenuType, actions};

use crate::ui::{
    EditResult, NextFile, NextHunk, PrevFile, PrevHunk, Quit, ResetHunk, SaveFile, Take1, Take2,
    Take3, Take4, Take5, Take6, Take7, Take8, Take9, ToggleFileList,
};

actions!(
    manydiff,
    [
        About,
        Hide,
        HideOthers,
        ShowAll,
        CloseWindow,
        Minimize,
        Zoom,
        ToggleFullScreen,
        ShowShortcuts
    ]
);

const SHORTCUTS: &str = "\
j / ↓   or ⌥⌘↓    next conflict
k / ↑   or ⌥⌘↑    previous conflict
J       or ⇧⌘]    next file
K       or ⇧⌘[    previous file
1–9     or ⌘1–⌘9  take side
e       or ⌘E     edit the result file (toggle)
u       or ⌘⌫     reset conflict
b       or ⌘B     show/hide file list
⌘S                save file
⌘W / ⌘Q           close manydiff";

pub fn install(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
    ]);

    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &CloseWindow, cx| with_window(cx, |w, _| w.remove_window()));
    cx.on_action(|_: &Minimize, cx| with_window(cx, |w, _| w.minimize_window()));
    cx.on_action(|_: &Zoom, cx| with_window(cx, |w, _| w.zoom_window()));
    cx.on_action(|_: &ToggleFullScreen, cx| with_window(cx, |w, _| w.toggle_fullscreen()));
    cx.on_action(|_: &About, cx| {
        let detail = format!(
            "Version {}\nResolve N-sided jj conflicts.",
            env!("CARGO_PKG_VERSION")
        );
        with_window(cx, move |w, cx| {
            let _ = w.prompt(PromptLevel::Info, "manydiff", Some(&detail), &["OK"], cx);
        })
    });
    cx.on_action(|_: &ShowShortcuts, cx| {
        with_window(cx, |w, cx| {
            let _ = w.prompt(
                PromptLevel::Info,
                "Keyboard shortcuts",
                Some(SHORTCUTS),
                &["OK"],
                cx,
            );
        })
    });

    refresh(true, cx);
}

/// (Re)builds the menu bar; labels depend on whether the file list is shown.
pub fn refresh(file_list_visible: bool, cx: &mut App) {
    cx.set_menus([
        Menu::new("manydiff").items([
            MenuItem::action("About manydiff", About),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide manydiff", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit manydiff", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("Save", SaveFile),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("Conflict").items([
            MenuItem::action("Next Conflict", NextHunk),
            MenuItem::action("Previous Conflict", PrevHunk),
            MenuItem::separator(),
            MenuItem::action("Next File", NextFile),
            MenuItem::action("Previous File", PrevFile),
            MenuItem::separator(),
            MenuItem::submenu(Menu::new("Take Side").items([
                MenuItem::action("Side 1", Take1),
                MenuItem::action("Side 2", Take2),
                MenuItem::action("Side 3", Take3),
                MenuItem::action("Side 4", Take4),
                MenuItem::action("Side 5", Take5),
                MenuItem::action("Side 6", Take6),
                MenuItem::action("Side 7", Take7),
                MenuItem::action("Side 8", Take8),
                MenuItem::action("Side 9", Take9),
            ])),
            MenuItem::action("Edit Result", EditResult),
            MenuItem::action("Reset Conflict", ResetHunk),
        ]),
        Menu::new("View").items([
            MenuItem::action(
                if file_list_visible {
                    "Hide File List"
                } else {
                    "Show File List"
                },
                ToggleFileList,
            ),
            MenuItem::separator(),
            MenuItem::action("Enter Full Screen", ToggleFullScreen),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
        Menu::new("Help").items([MenuItem::action("Keyboard Shortcuts", ShowShortcuts)]),
    ]);
}

/// Runs `f` against the active window, if any.
fn with_window(cx: &mut App, f: impl FnOnce(&mut gpui_kit::Window, &mut App)) {
    if let Some(handle) = cx.active_window() {
        let _ = handle.update(cx, |_, window, cx| f(window, cx));
    }
}
