//! The commands' keys: a preset's, with the user's changes. Keys are in
//! GPUI's syntax (`ctrl-shift-f4`, a chord as `ctrl-x d`); `secondary` is
//! Cmd on macOS and Ctrl elsewhere; numpad keys are `add`, `subtract`,
//! `multiply`, `divide`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::menu::Command::{self, *};

/// Whose keys to start from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    TotalCommander,
    Krusader,
    MidnightCommander,
    /// ForkLift 4's, for macOS.
    ForkLift,
    /// Total Commander's, where no system takes them; keys on every keyboard.
    /// Also a preset no longer known (serde wants it last), so settings with one still load.
    #[default]
    #[serde(other)]
    SparkCommander,
}

impl Preset {
    pub const ALL: [Preset; 5] = [
        Preset::SparkCommander,
        Preset::TotalCommander,
        Preset::Krusader,
        Preset::MidnightCommander,
        Preset::ForkLift,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Preset::SparkCommander => "Spark Commander",
            Preset::TotalCommander => "Total Commander",
            Preset::Krusader => "Krusader",
            Preset::MidnightCommander => "Midnight Commander",
            Preset::ForkLift => "ForkLift",
        }
    }

    fn table(self) -> Table {
        match self {
            Preset::SparkCommander => SPARK_COMMANDER,
            Preset::TotalCommander => TOTAL_COMMANDER,
            Preset::Krusader => KRUSADER,
            Preset::MidnightCommander => MIDNIGHT_COMMANDER,
            Preset::ForkLift => FORKLIFT,
        }
    }
}

/// A command's shortcut and alternate; "" for none.
type Table = &'static [(Command, &'static str, &'static str)];

/// Total Commander's key where macOS leaves it to programs (Ctrl+arrows, Ctrl+F-keys are its).
const fn not_mac(key: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { "" } else { key }
}

/// macOS's own key (Get Info's Cmd+I), elsewhere another command's.
const fn mac(key: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { key } else { "" }
}

/// Total Commander's key on Windows only: KDE, GNOME and macOS take it.
const fn windows(key: &'static str) -> &'static str {
    if cfg!(windows) { key } else { "" }
}

const SPARK_COMMANDER: Table = &[
    (QuickOpen, "secondary-shift-p", ""),
    (LeftDrives, windows("alt-f1"), ""),
    (RightDrives, windows("alt-f2"), ""),
    (ManageWorkspaces, "alt-w", ""),
    (Workspace1, "ctrl-alt-1", ""),
    (Workspace2, "ctrl-alt-2", ""),
    (Workspace3, "ctrl-alt-3", ""),
    (Workspace4, "ctrl-alt-4", ""),
    (Workspace5, "ctrl-alt-5", ""),
    (Workspace6, "ctrl-alt-6", ""),
    (Workspace7, "ctrl-alt-7", ""),
    (Workspace8, "ctrl-alt-8", ""),
    (Workspace9, "ctrl-alt-9", ""),
    (Undo, "secondary-z", ""),
    (Redo, "secondary-shift-z", ""),
    (View, "f3", ""),
    (Edit, "f4", ""),
    (Copy, "f5", ""),
    (Move, "f6", ""),
    (NewFolder, "f7", ""),
    (Delete, "f8", "delete"),
    (DeletePermanently, "shift-f8", "shift-delete"),
    (ToggleMark, "space", not_mac("insert")),
    (Pack, "alt-shift-p", windows("alt-f5")),
    (UnpackSpecificFiles, "alt-f9", "alt-shift-u"),
    (TestArchives, "alt-shift-f9", "alt-shift-e"),
    (Properties, "alt-enter", mac("cmd-i")),
    // Krusader's and Dolphin's filter bar.
    (QuickFilter, "ctrl-i", ""),
    // GNOME Files' and Dolphin's.
    (HiddenFiles, "ctrl-h", "alt-."),
    (EditExternally, "ctrl-shift-f4", ""),
    (CalculateOccupiedSpace, "ctrl-l", ""),
    (AllFolderSizes, "alt-shift-enter", ""),
    // Total Commander's.
    (CreateLink, "ctrl-shift-f5", ""),
    (MultiRenameTool, "ctrl-m", ""),
    (SelectGroup, "alt-shift-s", "add"),
    (UnselectGroup, "alt-shift-r", "subtract"),
    (SelectAll, "secondary-a", ""),
    (UnselectAll, "secondary-shift-a", ""),
    (InvertSelection, "alt-shift-i", "multiply"),
    (SelectAllWithSameExtension, "alt-shift-x", ""),
    (RestoreSelection, "alt-shift-z", "divide"),
    (CompareDirectories, "shift-f2", ""),
    (CopyToClipboard, "secondary-c", ""),
    (CutToClipboard, "secondary-x", ""),
    (PasteFromClipboard, "secondary-v", ""),
    (Search, "secondary-f", windows("alt-f7")),
    (SearchInSeparateProcess, "secondary-shift-f", ""),
    // Total Commander's.
    (Bookmarks, "secondary-d", ""),
    (BookmarkFolder, "secondary-b", ""),
    // Chrome's and Safari's bookmark manager.
    (ManageBookmarks, "secondary-alt-b", ""),
    (GoBack, "alt-left", ""),
    (FolderHistory, "alt-down", ""),
    (GoForward, "alt-right", ""),
    (GoHome, "alt-h", ""),
    (BranchView, "ctrl-shift-b", ""),
    (SwapPanels, "ctrl-u", ""),
    // Krusader's.
    (SyncBrowsing, "alt-shift-y", ""),
    (Disconnect, "secondary-shift-k", ""),
    (SidebarTree, "ctrl-shift-f8", ""),
    (SidebarConnections, "ctrl-shift-f9", ""),
    (ToggleSidebar, "secondary-alt-s", ""),
    (Brief, "alt-shift-b", windows("ctrl-f1")),
    (Full, "alt-shift-d", windows("ctrl-f2")),
    (ThumbnailView, "ctrl-shift-f1", ""),
    (QuickViewPanel, "alt-shift-q", ""),
    // Midnight Commander's Ctrl+O; drop-down terminals' F12 (Yakuake, Guake).
    (TerminalPanel, "ctrl-o", "f12"),
    (NewTerminal, "ctrl-shift-o", "shift-f12"),
    (DuplicateTab, "secondary-t", ""),
    (AllFiles, "ctrl-shift-f10", ""),
    (Programs, "ctrl-shift-f11", ""),
    (CustomFilter, "ctrl-shift-f12", ""),
    (SortByName, "secondary-1", windows("ctrl-f3")),
    (SortByExtension, "secondary-2", windows("ctrl-f4")),
    (SortByTime, "secondary-3", not_mac("ctrl-f5")),
    (SortBySize, "secondary-4", not_mac("ctrl-f6")),
    (Unsorted, "secondary-5", windows("ctrl-f7")),
    (RereadSource, "secondary-r", ""),
    (Settings, "secondary-,", ""),
    (CloseTab, "secondary-w", ""),
    (CloseAllTabs, "secondary-shift-w", ""),
    (ListTabs, "secondary-shift-l", ""),
    (NextTab, "ctrl-tab", "alt-shift-right"),
    (PreviousTab, "ctrl-shift-tab", "alt-shift-left"),
    (SwapPanelsAndTabs, "ctrl-shift-u", ""),
    (OpenInLeftPanel, not_mac("ctrl-left"), ""),
    (OpenInRightPanel, not_mac("ctrl-right"), ""),
    (GoToRoot, "ctrl-\\", "ctrl-backspace"),
    (OpenInNewTab, not_mac("ctrl-up"), ""),
    (OpenInOtherNewTab, not_mac("ctrl-shift-up"), ""),
    (PathToCommandLine, "ctrl-p", ""),
    (NameToCommandLine, "ctrl-enter", ""),
    (PathAndNameToCommandLine, "ctrl-shift-enter", ""),
    (NewTextFile, "shift-f4", ""),
    // Midnight Commander's.
    (MenuBar, not_mac("f9"), ""),
    (RenameInPlace, "f2", "shift-f6"),
    (Quit, "f10", mac("cmd-q")),
];

const TOTAL_COMMANDER: Table = &[
    (QuickOpen, "ctrl-shift-p", ""),
    (LeftDrives, "alt-f1", ""),
    (RightDrives, "alt-f2", ""),
    (ManageWorkspaces, "alt-w", ""),
    (Workspace1, "ctrl-alt-1", ""),
    (Workspace2, "ctrl-alt-2", ""),
    (Workspace3, "ctrl-alt-3", ""),
    (Workspace4, "ctrl-alt-4", ""),
    (Workspace5, "ctrl-alt-5", ""),
    (Workspace6, "ctrl-alt-6", ""),
    (Workspace7, "ctrl-alt-7", ""),
    (Workspace8, "ctrl-alt-8", ""),
    (Workspace9, "ctrl-alt-9", ""),
    (Undo, "ctrl-z", ""),
    (Redo, "ctrl-shift-z", ""),
    (View, "f3", ""),
    (Edit, "f4", ""),
    (Copy, "f5", ""),
    (Move, "f6", ""),
    (NewFolder, "f7", ""),
    (Delete, "f8", "delete"),
    (DeletePermanently, "shift-f8", "shift-delete"),
    (ToggleMark, "insert", ""),
    (MarkInPlace, "space", ""),
    (Pack, "alt-f5", ""),
    (UnpackSpecificFiles, "alt-f9", ""),
    (TestArchives, "alt-shift-f9", ""),
    (Properties, "alt-enter", ""),
    (EditExternally, "ctrl-shift-f4", ""),
    (CalculateOccupiedSpace, "ctrl-l", ""),
    (AllFolderSizes, "alt-shift-enter", ""),
    // Total Commander's.
    (CreateLink, "ctrl-shift-f5", ""),
    (MultiRenameTool, "ctrl-m", ""),
    (SelectGroup, "add", ""),
    (UnselectGroup, "subtract", ""),
    (SelectAll, "ctrl-add", "ctrl-a"),
    (UnselectAll, "ctrl-subtract", ""),
    (InvertSelection, "multiply", ""),
    (SelectAllWithSameExtension, "alt-add", ""),
    (RestoreSelection, "divide", ""),
    (CompareDirectories, "shift-f2", ""),
    (CopyToClipboard, "ctrl-c", ""),
    (CutToClipboard, "ctrl-x", ""),
    (PasteFromClipboard, "ctrl-v", ""),
    (Search, "alt-f7", ""),
    (SearchInSeparateProcess, "alt-shift-f7", ""),
    (Bookmarks, "ctrl-d", ""),
    (GoBack, "alt-left", ""),
    (FolderHistory, "alt-down", ""),
    (GoForward, "alt-right", ""),
    (BranchView, "ctrl-b", ""),
    (BranchViewSelected, "ctrl-shift-b", ""),
    (SwapPanels, "ctrl-u", ""),
    (Disconnect, "ctrl-shift-f", ""),
    (Brief, "ctrl-f1", ""),
    (Full, "ctrl-f2", ""),
    (SidebarTree, "ctrl-shift-f8", ""),
    (ThumbnailView, "ctrl-shift-f1", ""),
    (QuickViewPanel, "ctrl-q", ""),
    (TerminalPanel, "ctrl-o", "f12"),
    (NewTerminal, "ctrl-shift-o", "shift-f12"),
    (DuplicateTab, "ctrl-t", ""),
    (AllFiles, "ctrl-f10", ""),
    (Programs, "ctrl-f11", ""),
    (CustomFilter, "ctrl-f12", ""),
    (QuickFilter, "ctrl-s", ""),
    (SortByName, "ctrl-f3", ""),
    (SortByExtension, "ctrl-f4", ""),
    (SortByTime, "ctrl-f5", ""),
    (SortBySize, "ctrl-f6", ""),
    (Unsorted, "ctrl-f7", ""),
    (RereadSource, "ctrl-r", ""),
    (CloseTab, "ctrl-w", ""),
    (CloseAllTabs, "ctrl-shift-w", ""),
    (ListTabs, "ctrl-shift-a", ""),
    (NextTab, "ctrl-tab", "alt-shift-right"),
    (PreviousTab, "ctrl-shift-tab", "alt-shift-left"),
    (SwapPanelsAndTabs, "ctrl-shift-u", ""),
    (OpenInLeftPanel, "ctrl-left", ""),
    (OpenInRightPanel, "ctrl-right", ""),
    (GoToRoot, "ctrl-\\", "ctrl-backspace"),
    (OpenInNewTab, "ctrl-up", ""),
    (OpenInOtherNewTab, "ctrl-shift-up", ""),
    (PathToCommandLine, "ctrl-p", ""),
    (NameToCommandLine, "ctrl-enter", ""),
    (PathAndNameToCommandLine, "ctrl-shift-enter", ""),
    (NewTextFile, "shift-f4", ""),
    (MenuBar, not_mac("f9"), ""),
    (RenameInPlace, "f2", "shift-f6"),
    (Quit, "f10", mac("cmd-q")),
];

/// Krusader's own defaults (its kractions, listpanelactions, viewactions
/// and tabactions) and KDE's standard keys.
const KRUSADER: Table = &[
    (QuickOpen, "ctrl-shift-p", ""),
    (ManageWorkspaces, "alt-w", ""),
    (Workspace1, "ctrl-alt-1", ""),
    (Workspace2, "ctrl-alt-2", ""),
    (Workspace3, "ctrl-alt-3", ""),
    (Workspace4, "ctrl-alt-4", ""),
    (Workspace5, "ctrl-alt-5", ""),
    (Workspace6, "ctrl-alt-6", ""),
    (Workspace7, "ctrl-alt-7", ""),
    (Workspace8, "ctrl-alt-8", ""),
    (Workspace9, "ctrl-alt-9", ""),
    (Undo, "ctrl-z", ""),
    (Redo, "ctrl-shift-z", ""),
    (View, "f3", ""),
    (Edit, "f4", ""),
    (Copy, "f5", ""),
    (Move, "f6", ""),
    (NewFolder, "f7", ""),
    (Delete, "f8", "delete"),
    (DeletePermanently, "shift-delete", "ctrl-delete"),
    (OpenTerminal, "secondary-shift-r", ""),
    (ToggleMark, "insert", "space"),
    (MultiRenameTool, "shift-f2", ""),
    // Its New Symlink.
    (CreateLink, "ctrl-alt-s", ""),
    (Pack, "alt-shift-p", ""),
    (UnpackSpecificFiles, "alt-shift-u", ""),
    (TestArchives, "alt-shift-e", ""),
    (Properties, "alt-enter", ""),
    (CompareDirectories, "alt-shift-c", ""),
    (SplitFile, "ctrl-p", ""),
    (Search, "ctrl-s", ""),
    (QuickFilter, "ctrl-i", ""),
    (HiddenFiles, "ctrl-.", ""),
    (SynchronizeDirs, "ctrl-y", ""),
    (SwapPanels, "ctrl-u", ""),
    (SyncBrowsing, "alt-shift-y", ""),
    (Bookmarks, "ctrl-d", ""),
    (GoBack, "alt-left", ""),
    (GoForward, "alt-right", ""),
    (RereadSource, "ctrl-r", ""),
    (Disconnect, "ctrl-shift-d", ""),
    (SelectGroup, "ctrl-add", ""),
    (UnselectGroup, "ctrl-subtract", ""),
    (SelectAll, "alt-add", "ctrl-a"),
    (UnselectAll, "alt-subtract", ""),
    (InvertSelection, "alt-multiply", ""),
    (AllFiles, "shift-f10", ""),
    (CustomFilter, "shift-f12", ""),
    (Brief, "alt-shift-b", ""),
    (Full, "alt-shift-d", ""),
    (QuickViewPanel, "alt-down", ""),
    // Its Show Embedded Terminal.
    (TerminalPanel, "ctrl-alt-e", ""),
    (VerticalArrangement, "ctrl-alt-r", ""),
    (SortByName, "ctrl-1", ""),
    (SortByExtension, "ctrl-2", ""),
    (SortBySize, "ctrl-3", ""),
    (SortByTime, "ctrl-4", ""),
    (CopyToClipboard, "ctrl-c", ""),
    (CutToClipboard, "ctrl-x", ""),
    (PasteFromClipboard, "ctrl-v", ""),
    (Settings, "ctrl-shift-,", ""),
    (DuplicateTab, "ctrl-t", ""),
    (CloseTab, "ctrl-w", ""),
    (NextTab, "ctrl-pagedown", ""),
    (PreviousTab, "ctrl-pageup", ""),
    (RenameInPlace, "f2", "shift-f6"),
    (Quit, "f10", mac("cmd-q")),
];

/// mc.default.keymap's file manager keys; `ctrl-x` starts its chords.
const MIDNIGHT_COMMANDER: Table = &[
    (QuickOpen, "ctrl-shift-p", ""),
    (ManageWorkspaces, "alt-w", ""),
    (Workspace1, "ctrl-alt-1", ""),
    (Workspace2, "ctrl-alt-2", ""),
    (Workspace3, "ctrl-alt-3", ""),
    (Workspace4, "ctrl-alt-4", ""),
    (Workspace5, "ctrl-alt-5", ""),
    (Workspace6, "ctrl-alt-6", ""),
    (Workspace7, "ctrl-alt-7", ""),
    (Workspace8, "ctrl-alt-8", ""),
    (Workspace9, "ctrl-alt-9", ""),
    (View, "f3", ""),
    (Edit, "f4", ""),
    (Copy, "f5", ""),
    (Move, "f6", ""),
    (NewFolder, "f7", ""),
    (Delete, "f8", ""),
    (ToggleMark, "insert", "ctrl-t"),
    (Search, "alt-?", ""),
    (Bookmarks, "ctrl-\\", ""),
    (RereadSource, "ctrl-r", ""),
    (CalculateOccupiedSpace, "ctrl-space", ""),
    (SwapPanels, "ctrl-u", ""),
    (SelectGroup, "add", "alt-+"),
    (UnselectGroup, "subtract", "alt--"),
    (InvertSelection, "multiply", "alt-*"),
    (CompareDirectories, "ctrl-x d", ""),
    (ChangeAttributes, "ctrl-x c", ""),
    (QuickViewPanel, "ctrl-x q", ""),
    // Its subshell's.
    (TerminalPanel, "ctrl-o", ""),
    (GoBack, "alt-y", ""),
    (GoForward, "alt-u", ""),
    (HiddenFiles, "alt-.", ""),
    (TargetEqualsSource, "alt-o", ""),
    (MenuBar, not_mac("f9"), ""),
    (RenameInPlace, "f2", "shift-f6"),
    (Quit, "f10", mac("cmd-q")),
];

/// ForkLift 4's menus and macOS's own keys.
const FORKLIFT: Table = &[
    (QuickOpen, "secondary-shift-o", ""),
    (ManageWorkspaces, "alt-w", ""),
    (Workspace1, "ctrl-alt-1", ""),
    (Workspace2, "ctrl-alt-2", ""),
    (Workspace3, "ctrl-alt-3", ""),
    (Workspace4, "ctrl-alt-4", ""),
    (Workspace5, "ctrl-alt-5", ""),
    (Workspace6, "ctrl-alt-6", ""),
    (Workspace7, "ctrl-alt-7", ""),
    (Workspace8, "ctrl-alt-8", ""),
    (Workspace9, "ctrl-alt-9", ""),
    (Undo, "secondary-z", ""),
    (Redo, "secondary-shift-z", ""),
    (View, "f3", "space"),
    (Edit, "f4", ""),
    (Copy, "f5", ""),
    (Move, "f6", ""),
    (NewFolder, "f7", ""),
    (Delete, "f8", "secondary-backspace"),
    (DeletePermanently, "secondary-alt-backspace", ""),
    (Pack, "alt-f5", ""),
    (UnpackSpecificFiles, "secondary-shift-x", ""),
    (SynchronizeDirs, "secondary-alt-shift-s", ""),
    (Settings, "secondary-,", ""),
    (Search, "alt-f7", ""),
    (Properties, "secondary-i", ""),
    (OpenTerminal, "secondary-shift-r", ""),
    (CalculateOccupiedSpace, "secondary-shift-s", ""),
    (Disconnect, "secondary-shift-e", ""),
    (ToggleSidebar, "secondary-alt-s", ""),
    (Bookmarks, "secondary-alt-f", ""),
    (RereadSource, "secondary-r", ""),
    (GoBack, "secondary-[", ""),
    (GoForward, "secondary-]", ""),
    (GoHome, "secondary-shift-h", ""),
    (HiddenFiles, "secondary-shift-.", ""),
    (SelectAll, "secondary-a", ""),
    (UnselectAll, "secondary-alt-a", ""),
    (SelectGroup, "secondary-s", ""),
    (CopyToClipboard, "secondary-c", ""),
    (CutToClipboard, "secondary-x", ""),
    (PasteFromClipboard, "secondary-v", ""),
    (Full, "secondary-1", ""),
    (Brief, "secondary-2", ""),
    (ThumbnailView, "secondary-3", ""),
    (QuickViewPanel, "secondary-shift-p", ""),
    (TerminalPanel, "secondary-shift-t", ""),
    (TargetEqualsSource, "secondary-shift-c", ""),
    (OperationQueue, "secondary-shift-u", ""),
    (DuplicateTab, "secondary-t", ""),
    (CloseTab, "secondary-w", ""),
    (ListTabs, "secondary-shift-\\", ""),
    (NextTab, "ctrl-tab", ""),
    (PreviousTab, "ctrl-shift-tab", ""),
    (RenameInPlace, "f2", "shift-f6"),
    (Quit, "f10", mac("cmd-q")),
];

/// The button bar's function keys, shortcuts no preset or user changes (Explorer's F2, Midnight
/// Commander's F9 and F10); their alternates are the user's.
const FIXED: &[(Command, &str)] = &[
    (RenameInPlace, "f2"),
    (View, "f3"),
    (Edit, "f4"),
    (Copy, "f5"),
    (Move, "f6"),
    (NewFolder, "f7"),
    (Delete, "f8"),
    (MenuBar, not_mac("f9")),
    (Quit, "f10"),
];

/// A command's fixed shortcut.
pub fn fixed_key(command: Command) -> Option<&'static str> {
    FIXED.iter().find(|(fixed, key)| *fixed == command && !key.is_empty()).map(|(_, key)| *key)
}

pub fn is_fixed(command: Command) -> bool {
    fixed_key(command).is_some()
}

/// The command a fixed key is kept for.
pub fn fixed_for(key: &str) -> Option<Command> {
    let mac = cfg!(target_os = "macos");
    let key = normalize(key, mac);
    let row = FIXED.iter().find(|(_, fixed)| !fixed.is_empty() && normalize(fixed, mac) == key);
    row.map(|(command, _)| *command)
}

/// The user's choice: a preset, and the commands' keys changed from it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeySettings {
    pub preset: Preset,
    #[serde(deserialize_with = "known_commands")]
    pub changed: BTreeMap<Command, [String; 2]>,
    /// The user's own sets, saved under a name.
    pub saved: BTreeMap<String, KeySet>,
    /// The saved set chosen last; the keys are it while unchanged since.
    pub set: Option<String>,
}

/// A saved set of keys: a preset and the keys changed from it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeySet {
    pub preset: Preset,
    #[serde(deserialize_with = "known_commands")]
    pub changed: BTreeMap<Command, [String; 2]>,
}

/// What the keys are, for the Shortcuts dialog's choice.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Preset(Preset),
    Saved(String),
    /// One key or more changed from the preset or set chosen.
    Custom,
}

/// Keys of commands since removed are left out, rather than the settings.
fn known_commands<'de, D: serde::Deserializer<'de>>(keys: D) -> Result<BTreeMap<Command, [String; 2]>, D::Error> {
    let named = BTreeMap::<String, [String; 2]>::deserialize(keys)?;
    let known = named.into_iter().filter_map(|(name, keys)| {
        let name = serde::de::value::StrDeserializer::<serde::de::value::Error>::new(&name);
        Some((Command::deserialize(name).ok()?, keys))
    });
    Ok(known.collect())
}

impl KeySettings {
    pub fn choice(&self) -> Choice {
        let chosen = self.set.as_ref().filter(|name| {
            self.saved.get(*name).is_some_and(|set| set.preset == self.preset && set.changed == self.changed)
        });
        match chosen {
            Some(name) => Choice::Saved(name.clone()),
            None if self.changed.is_empty() => Choice::Preset(self.preset),
            None => Choice::Custom,
        }
    }

    /// A preset's keys, the user's sets kept.
    pub fn use_preset(&mut self, preset: Preset) {
        (self.preset, self.changed, self.set) = (preset, BTreeMap::new(), None);
    }

    pub fn use_saved(&mut self, name: &str) {
        if let Some(set) = self.saved.get(name) {
            (self.preset, self.changed, self.set) = (set.preset, set.changed.clone(), Some(name.to_owned()));
        }
    }

    /// The keys as they are now, under `name`, over a set of that name.
    pub fn save_as(&mut self, name: &str) {
        let set = KeySet { preset: self.preset, changed: self.changed.clone() };
        self.saved.insert(name.to_owned(), set);
        self.set = Some(name.to_owned());
    }

    pub fn delete_saved(&mut self, name: &str) {
        self.saved.remove(name);
        if self.set.as_deref() == Some(name) {
            self.set = None;
        }
    }

    /// The preset's keys of a command.
    fn preset_keys(&self, command: Command) -> [String; 2] {
        let row = self.preset.table().iter().find(|(c, ..)| *c == command);
        let [main, alternate] = row.map_or_else(Default::default, |(_, main, alternate)| [main.to_string(), alternate.to_string()]);
        [fixed_key(command).map_or(main, str::to_owned), alternate]
    }

    /// A command's shortcut and alternate; "" for none.
    pub fn keys_of(&self, command: Command) -> [String; 2] {
        match self.changed.get(&command) {
            Some([main, alternate]) => [fixed_key(command).map_or_else(|| main.clone(), str::to_owned), alternate.clone()],
            None => self.preset_keys(command),
        }
    }

    pub fn is_changed(&self, command: Command) -> bool {
        self.changed.contains_key(&command)
    }

    pub fn reset(&mut self, command: Command) {
        self.changed.remove(&command);
    }

    /// Every key and its command, each command's alternate before its shortcut.
    pub fn bindings(&self) -> Vec<(String, Command)> {
        let fixed = FIXED.iter().map(|(c, _)| *c).filter(|c| is_fixed(*c));
        let preset = self.preset.table().iter().map(|(c, ..)| *c).filter(|c| !is_fixed(*c));
        let changed = self.changed.keys().filter(|c| !is_fixed(**c) && !self.preset.table().iter().any(|(p, ..)| p == *c));
        let commands: Vec<Command> = fixed.chain(preset).chain(changed.copied()).collect();
        let mut out = Vec::new();
        for command in commands {
            let [main, alternate] = self.keys_of(command);
            for key in [alternate, main] {
                // A fixed key given to another before it was (settings of an older version).
                if !key.is_empty() && fixed_for(&key).is_none_or(|fixed| fixed == command) {
                    out.push((key, command));
                }
            }
        }
        out
    }

    /// The command `key` runs, as this platform reads it.
    pub fn command_of(&self, key: &str) -> Option<Command> {
        let key = normalize(key, cfg!(target_os = "macos"));
        let bindings = self.bindings();
        let found = bindings.iter().find(|(bound, _)| normalize(bound, cfg!(target_os = "macos")) == key);
        found.map(|(_, command)| *command)
    }

    /// Puts `key` in a command's slot (0 shortcut, 1 alternate), taking it
    /// from the command that had it, which this returns. Fixed keys stay.
    pub fn set(&mut self, command: Command, slot: usize, key: String) -> Option<Command> {
        if (slot == 0 && is_fixed(command)) || fixed_for(&key).is_some() {
            return None;
        }
        let mut taken = None;
        if !key.is_empty() {
            let mac = cfg!(target_os = "macos");
            let wanted = normalize(&key, mac);
            for (bound, other) in self.bindings() {
                if normalize(&bound, mac) != wanted {
                    continue;
                }
                let mut keys = self.keys_of(other);
                keys.iter_mut().filter(|k| **k == bound).for_each(String::clear);
                self.put(other, keys);
                taken = (other != command).then_some(other);
            }
        }
        let mut keys = self.keys_of(command);
        keys[slot] = key;
        self.put(command, keys);
        taken
    }

    /// Changed, unless the preset has these keys.
    fn put(&mut self, command: Command, keys: [String; 2]) {
        match keys == self.preset_keys(command) {
            true => self.changed.remove(&command),
            false => self.changed.insert(command, keys),
        };
    }
}

/// A key the same way however written: modifiers as `ctrl-alt-shift-cmd-`,
/// `secondary` as this platform's (`mac`). The terminal names keys so too.
pub fn normalize(keys: &str, mac: bool) -> String {
    let strokes = keys.split_whitespace().map(|stroke| {
        let (mut ctrl, mut alt, mut shift, mut cmd) = (false, false, false, false);
        let mut rest = stroke;
        while let Some((modifier, after)) = rest.split_once('-') {
            if after.is_empty() {
                break;
            }
            match modifier {
                "ctrl" => ctrl = true,
                "alt" => alt = true,
                "shift" => shift = true,
                "cmd" | "super" | "win" => cmd = true,
                "secondary" if mac => cmd = true,
                "secondary" => ctrl = true,
                _ => break,
            }
            rest = after;
        }
        let modifiers = [(ctrl, "ctrl-"), (alt, "alt-"), (shift, "shift-"), (cmd, "cmd-")];
        let prefix: String = modifiers.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
        prefix + rest
    });
    strokes.collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Desktop {
    Windows,
    Mac,
    /// Every Linux desktop.
    Linux,
    Kde,
    Gnome,
}

impl Desktop {
    fn name(self) -> &'static str {
        match self {
            Desktop::Windows => "Windows",
            Desktop::Mac => "macOS",
            Desktop::Linux => "Linux",
            Desktop::Kde => "KDE",
            Desktop::Gnome => "GNOME",
        }
    }
}

/// What a system does with a key, said with the system's name.
type Why = fn(&str) -> String;

/// Keys a system takes before programs see them, or gives a meaning every
/// program keeps; `allows` is the command that may have it all the same.
const RESERVED: &[(&str, Desktop, Why, Option<Command>)] = &[
    ("alt-f4", Desktop::Windows, |s| crate::t!("keys.reserved.close_window", system = s), Some(Quit)),
    ("alt-tab", Desktop::Windows, |s| crate::t!("keys.reserved.switch_windows", system = s), None),
    ("alt-space", Desktop::Windows, |s| crate::t!("keys.reserved.window_menu", system = s), None),
    ("alt-escape", Desktop::Windows, |s| crate::t!("keys.reserved.switch_windows", system = s), None),
    ("ctrl-escape", Desktop::Windows, |s| crate::t!("keys.reserved.start_menu", system = s), None),
    ("ctrl-shift-escape", Desktop::Windows, |s| crate::t!("keys.reserved.task_manager", system = s), None),
    ("ctrl-alt-delete", Desktop::Windows, |s| crate::t!("keys.reserved.security_screen", system = s), None),
    ("cmd-q", Desktop::Mac, |s| crate::t!("keys.reserved.quit", system = s), Some(Quit)),
    ("cmd-w", Desktop::Mac, |s| crate::t!("keys.reserved.close_window_or_tab", system = s), Some(CloseTab)),
    ("cmd-shift-w", Desktop::Mac, |s| crate::t!("keys.reserved.close_window", system = s), Some(CloseAllTabs)),
    ("cmd-h", Desktop::Mac, |s| crate::t!("keys.reserved.hide_program", system = s), None),
    ("cmd-m", Desktop::Mac, |s| crate::t!("keys.reserved.minimize", system = s), None),
    ("cmd-tab", Desktop::Mac, |s| crate::t!("keys.reserved.switch_programs", system = s), None),
    ("cmd-space", Desktop::Mac, |s| crate::t!("keys.reserved.spotlight", system = s), None),
    ("cmd-`", Desktop::Mac, |s| crate::t!("keys.reserved.switch_windows", system = s), None),
    ("cmd-shift-q", Desktop::Mac, |s| crate::t!("keys.reserved.log_out", system = s), None),
    ("ctrl-cmd-q", Desktop::Mac, |s| crate::t!("keys.reserved.lock_screen", system = s), None),
    ("alt-cmd-escape", Desktop::Mac, |s| crate::t!("keys.reserved.force_quit", system = s), None),
    ("cmd-shift-3", Desktop::Mac, |s| crate::t!("keys.reserved.screenshot", system = s), None),
    ("cmd-shift-4", Desktop::Mac, |s| crate::t!("keys.reserved.screenshot", system = s), None),
    ("cmd-shift-5", Desktop::Mac, |s| crate::t!("keys.reserved.screenshot", system = s), None),
    ("ctrl-space", Desktop::Mac, |s| crate::t!("keys.reserved.input_source", system = s), None),
    ("ctrl-up", Desktop::Mac, |s| crate::t!("keys.reserved.mission_control", system = s), None),
    ("ctrl-down", Desktop::Mac, |s| crate::t!("keys.reserved.program_windows", system = s), None),
    ("ctrl-left", Desktop::Mac, |s| crate::t!("keys.reserved.space_left", system = s), None),
    ("ctrl-right", Desktop::Mac, |s| crate::t!("keys.reserved.space_right", system = s), None),
    ("ctrl-f1", Desktop::Mac, |s| crate::t!("keys.reserved.keyboard_access", system = s), None),
    ("ctrl-f2", Desktop::Mac, |s| crate::t!("keys.reserved.menu_bar", system = s), None),
    ("ctrl-f3", Desktop::Mac, |s| crate::t!("keys.reserved.dock", system = s), None),
    ("ctrl-f4", Desktop::Mac, |s| crate::t!("keys.reserved.next_window", system = s), None),
    ("ctrl-f5", Desktop::Mac, |s| crate::t!("keys.reserved.toolbar", system = s), None),
    ("ctrl-f6", Desktop::Mac, |s| crate::t!("keys.reserved.floating_window", system = s), None),
    ("ctrl-f7", Desktop::Mac, |s| crate::t!("keys.reserved.keyboard_navigation", system = s), None),
    ("ctrl-f8", Desktop::Mac, |s| crate::t!("keys.reserved.status_menus", system = s), None),
    ("f11", Desktop::Mac, |s| crate::t!("keys.reserved.show_desktop", system = s), None),
    ("ctrl-f1", Desktop::Kde, |s| crate::t!("keys.reserved.switch_to_desktop", system = s, number = 1), None),
    ("ctrl-f2", Desktop::Kde, |s| crate::t!("keys.reserved.switch_to_desktop", system = s, number = 2), None),
    ("ctrl-f3", Desktop::Kde, |s| crate::t!("keys.reserved.switch_to_desktop", system = s, number = 3), None),
    ("ctrl-f4", Desktop::Kde, |s| crate::t!("keys.reserved.switch_to_desktop", system = s, number = 4), None),
    ("ctrl-f7", Desktop::Kde, |s| crate::t!("keys.reserved.present_windows_class", system = s), None),
    ("ctrl-f9", Desktop::Kde, |s| crate::t!("keys.reserved.present_windows", system = s), None),
    ("ctrl-f10", Desktop::Kde, |s| crate::t!("keys.reserved.present_windows_all", system = s), None),
    ("ctrl-f12", Desktop::Kde, |s| crate::t!("keys.reserved.show_desktop", system = s), None),
    ("alt-f1", Desktop::Kde, |s| crate::t!("keys.reserved.application_launcher", system = s), None),
    ("alt-f2", Desktop::Kde, |s| crate::t!("keys.reserved.krunner", system = s), None),
    ("alt-space", Desktop::Kde, |s| crate::t!("keys.reserved.krunner", system = s), None),
    ("alt-f3", Desktop::Kde, |s| crate::t!("keys.reserved.window_menu", system = s), None),
    ("alt-f4", Desktop::Kde, |s| crate::t!("keys.reserved.close_window", system = s), Some(Quit)),
    ("alt-tab", Desktop::Kde, |s| crate::t!("keys.reserved.switch_windows", system = s), None),
    ("alt-shift-tab", Desktop::Kde, |s| crate::t!("keys.reserved.switch_windows", system = s), None),
    ("alt-shift-f12", Desktop::Kde, |s| crate::t!("keys.reserved.suspend_compositing", system = s), None),
    ("ctrl-escape", Desktop::Kde, |s| crate::t!("keys.reserved.system_monitor", system = s), None),
    ("ctrl-alt-delete", Desktop::Kde, |s| crate::t!("keys.reserved.log_out", system = s), None),
    ("ctrl-alt-l", Desktop::Kde, |s| crate::t!("keys.reserved.lock_screen", system = s), None),
    ("alt-f2", Desktop::Gnome, |s| crate::t!("keys.reserved.run_command", system = s), None),
    ("alt-f4", Desktop::Gnome, |s| crate::t!("keys.reserved.close_window", system = s), Some(Quit)),
    ("alt-f5", Desktop::Gnome, |s| crate::t!("keys.reserved.restore_window", system = s), None),
    ("alt-f6", Desktop::Gnome, |s| crate::t!("keys.reserved.switch_program_windows", system = s), None),
    ("alt-shift-f6", Desktop::Gnome, |s| crate::t!("keys.reserved.switch_program_windows", system = s), None),
    ("alt-f7", Desktop::Gnome, |s| crate::t!("keys.reserved.move_window", system = s), None),
    ("alt-f8", Desktop::Gnome, |s| crate::t!("keys.reserved.resize_window", system = s), None),
    ("alt-f10", Desktop::Gnome, |s| crate::t!("keys.reserved.maximize_window", system = s), None),
    ("alt-space", Desktop::Gnome, |s| crate::t!("keys.reserved.window_menu", system = s), None),
    ("alt-tab", Desktop::Gnome, |s| crate::t!("keys.reserved.switch_programs", system = s), None),
    ("alt-escape", Desktop::Gnome, |s| crate::t!("keys.reserved.switch_windows", system = s), None),
    ("alt-shift-escape", Desktop::Gnome, |s| crate::t!("keys.reserved.switch_windows", system = s), None),
    ("ctrl-alt-tab", Desktop::Gnome, |s| crate::t!("keys.reserved.switch_system_controls", system = s), None),
    ("ctrl-alt-escape", Desktop::Gnome, |s| crate::t!("keys.reserved.switch_system_controls", system = s), None),
    ("ctrl-alt-up", Desktop::Gnome, |s| crate::t!("keys.reserved.workspace_up", system = s), None),
    ("ctrl-alt-down", Desktop::Gnome, |s| crate::t!("keys.reserved.workspace_down", system = s), None),
    ("ctrl-alt-left", Desktop::Gnome, |s| crate::t!("keys.reserved.workspace_left", system = s), None),
    ("ctrl-alt-right", Desktop::Gnome, |s| crate::t!("keys.reserved.workspace_right", system = s), None),
];

/// Who takes `key` from `command` on `desktop`, if anyone.
fn taken_on(key: &str, command: Command, desktop: Desktop) -> Option<String> {
    let mac = desktop == Desktop::Mac;
    let key = normalize(key, mac);
    let applies = |on: Desktop| {
        on == desktop || (on == Desktop::Linux && matches!(desktop, Desktop::Kde | Desktop::Gnome))
    };
    // Every Linux desktop switches to a text console with these.
    if matches!(desktop, Desktop::Kde | Desktop::Gnome | Desktop::Linux)
        && key.strip_prefix("ctrl-alt-f").is_some_and(|n| n.parse::<u8>().is_ok())
    {
        return Some(crate::t!("keys.reserved.text_console", system = Desktop::Linux.name()));
    }
    RESERVED
        .iter()
        .find(|(reserved, on, _, allows)| {
            applies(*on) && normalize(reserved, mac) == key && *allows != Some(command)
        })
        .map(|(_, on, by, _)| by(on.name()))
}

fn this_desktop() -> Desktop {
    if cfg!(windows) {
        return Desktop::Windows;
    }
    if cfg!(target_os = "macos") {
        return Desktop::Mac;
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let named = |name: &str| desktop.split(':').any(|part| part.eq_ignore_ascii_case(name));
    match () {
        _ if named("KDE") => Desktop::Kde,
        _ if named("GNOME") => Desktop::Gnome,
        _ => Desktop::Linux,
    }
}

/// Who on this computer takes `key` before it reaches `command`.
pub fn taken_by(key: &str, command: Command) -> Option<String> {
    taken_on(key, command, this_desktop())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_keys_one_way() {
        assert_eq!(normalize("shift-ctrl-f4", false), "ctrl-shift-f4");
        assert_eq!(normalize("secondary-shift-a", false), "ctrl-shift-a");
        assert_eq!(normalize("secondary-shift-a", true), "shift-cmd-a");
        assert_eq!(normalize("ctrl-alt-secondary-1", false), "ctrl-alt-1");
        assert_eq!(normalize("ctrl--", false), "ctrl--");
        assert_eq!(normalize("alt-+", false), "alt-+");
        assert_eq!(normalize("ctrl-x d", false), "ctrl-x d");
    }

    #[test]
    fn no_preset_gives_a_key_to_two_commands() {
        for preset in Preset::ALL {
            for mac in [false, true] {
                let mut keys: Vec<String> = preset.table().iter().flat_map(|(_, a, b)| [*a, *b]).filter(|k| !k.is_empty()).map(|k| normalize(k, mac)).collect();
                let count = keys.len();
                keys.sort();
                keys.dedup();
                assert_eq!(keys.len(), count, "{} gives a key twice", preset.name());
            }
        }
    }

    /// Its keys reach the program on this system's desktops (the table is
    /// this system's), and every keyboard has the main ones.
    #[test]
    fn spark_commander_keys_work_everywhere() {
        let desktops: &[Desktop] = match () {
            _ if cfg!(windows) => &[Desktop::Windows],
            _ if cfg!(target_os = "macos") => &[Desktop::Mac],
            _ => &[Desktop::Kde, Desktop::Gnome],
        };
        let numpad = ["add", "subtract", "multiply", "divide", "insert"];
        for (command, main, alternate) in SPARK_COMMANDER {
            for key in [main, alternate].into_iter().filter(|k| !k.is_empty()) {
                for desktop in desktops {
                    let taken = taken_on(key, *command, *desktop);
                    assert_eq!(taken, None, "{key} of {command:?} on {desktop:?}");
                }
            }
            let last = main.rsplit('-').next().unwrap_or(main);
            assert!(!numpad.contains(&last), "{main}: not on every keyboard");
        }
    }

    #[test]
    fn saves_sets_and_turns_custom() {
        let mut keys = KeySettings::default();
        assert_eq!(keys.choice(), Choice::Preset(Preset::SparkCommander));
        if !cfg!(target_os = "macos") {
            assert_eq!(keys.command_of("ctrl-f6"), Some(SortBySize), "Total Commander's, as an alternate");
            assert_eq!(keys.command_of("ctrl-right"), Some(OpenInRightPanel));
        }
        keys.set(View, 1, "ctrl-shift-v".into());
        assert_eq!(keys.choice(), Choice::Custom, "one key changed");
        keys.save_as("Mine");
        assert_eq!(keys.choice(), Choice::Saved("Mine".into()));
        keys.use_preset(Preset::TotalCommander);
        assert_eq!(keys.choice(), Choice::Preset(Preset::TotalCommander));
        assert_eq!(keys.command_of("ctrl-shift-v"), None);
        keys.use_saved("Mine");
        assert_eq!(keys.command_of("ctrl-shift-v"), Some(View));
        keys.set(Edit, 1, "ctrl-shift-e".into());
        assert_eq!(keys.choice(), Choice::Custom, "the set changed since");
        keys.set(Edit, 1, String::new());
        keys.set(View, 1, String::new());
        assert_eq!(keys.choice(), Choice::Preset(Preset::SparkCommander), "the preset's keys again");
        keys.delete_saved("Mine");
        assert!(keys.saved.is_empty() && keys.set.is_none());
        let text = serde_json::to_string(&keys).unwrap();
        assert_eq!(serde_json::from_str::<KeySettings>(&text).unwrap(), keys);
    }

    #[test]
    fn reads_keys_of_gone_and_renamed_commands() {
        // A preset gone since: the default.
        let saved = r#"{"preset":"Gone","changed":{"Comments":["ctrl-k",""],"Tree":["f9",""]}}"#;
        let keys: KeySettings = serde_json::from_str(saved).unwrap();
        assert_eq!(keys.preset, Preset::SparkCommander);
        assert_eq!(keys.changed.keys().collect::<Vec<_>>(), [&SidebarTree]);
    }

    #[test]
    fn function_keys_stay() {
        // An older version's: Exit and Rename changed, F10 given to View, F2 to Reread.
        let saved = r#"{"preset":"Krusader","changed":{"Quit":["ctrl-q",""],"View":["f10",""],"RenameInPlace":["ctrl-m","alt-m"],"RereadSource":["f2",""]}}"#;
        let mut keys: KeySettings = serde_json::from_str(saved).unwrap();
        assert_eq!(keys.keys_of(Quit)[0], "f10");
        assert_eq!(keys.command_of("f10"), Some(Quit));
        assert_eq!(keys.command_of("ctrl-q"), None);
        assert_eq!(keys.keys_of(RenameInPlace), ["f2", "alt-m"], "the alternate is the user's");
        assert_eq!(keys.command_of("f2"), Some(RenameInPlace));
        assert_eq!(keys.command_of("ctrl-m"), None);
        assert_eq!(keys.set(Edit, 0, "ctrl-e".into()), None);
        assert_eq!(keys.set(Edit, 1, "f10".into()), None);
        assert_eq!(keys.keys_of(Edit), ["f4", ""], "neither a fixed shortcut changed nor a fixed key given");
        keys.set(Edit, 1, "ctrl-e".into());
        assert_eq!(keys.keys_of(Edit), ["f4", "ctrl-e"]);
        assert_eq!(keys.command_of("ctrl-e"), Some(Edit));
        assert_eq!(fixed_for("f10"), Some(Quit));
        for preset in Preset::ALL {
            keys.use_preset(preset);
            for (command, key) in FIXED.iter().filter(|(_, key)| !key.is_empty()) {
                assert_eq!(keys.command_of(key), Some(*command), "{}", preset.name());
            }
            for (command, main, alternate) in preset.table() {
                for key in [main, alternate].into_iter().filter(|k| !k.is_empty()) {
                    assert!(fixed_for(key).is_none_or(|fixed| fixed == *command), "{}: {key} of {command:?}", preset.name());
                }
                assert!(fixed_key(*command).is_none_or(|fixed| fixed == *main), "{}: {command:?}", preset.name());
            }
        }
    }

    #[test]
    fn changes_keys_and_takes_them_from_others() {
        let mut keys = KeySettings::default();
        assert_eq!(keys.command_of("ctrl-1"), Some(SortByName));
        // Ctrl+1 moves to Size; Name has none then.
        assert_eq!(keys.set(SortBySize, 0, "ctrl-1".into()), Some(SortByName));
        assert_eq!(keys.keys_of(SortByName), [String::new(), String::new()]);
        assert_eq!(keys.command_of("ctrl-1"), Some(SortBySize));
        // Back as the preset had it: no longer a change.
        keys.set(SortByName, 0, "secondary-1".into());
        keys.set(SortBySize, 0, "secondary-4".into());
        assert!(keys.changed.is_empty(), "{:?}", keys.changed);
        let desktop_3 = crate::t!("keys.reserved.switch_to_desktop", system = "KDE", number = 3);
        assert_eq!(taken_on("ctrl-f3", SortByName, Desktop::Kde), Some(desktop_3));
        assert_eq!(taken_on("alt-f4", Quit, Desktop::Kde), None);
        assert!(taken_on("ctrl-alt-f2", View, Desktop::Gnome).is_some());
    }
}
