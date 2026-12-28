# Spark Commander

A twin-panel file manager for Linux, Windows and macOS, in the tradition of
Total Commander, Krusader and Midnight Commander. It comes in two forms that
share one core: **Spark Commander**, the desktop app, and **scmd**, the same
file manager in a text terminal. Written in Rust; open source software under the
GPL.

![Spark Commander: a project folder on the left, photos as thumbnails on the right](docs/screenshots/linux/kde/main-dark.png)

## What it does

**Panels**
- Two panels with tabs; full, brief or thumbnail view; sorting by name,
  extension, size or time. Full view's columns are picked by right-clicking
  their titles: also Created, Owner, Type, a picture's dimensions and a
  recording's length.
- Folders on this computer update by themselves as other programs change them.
- A sidebar with the folder tree, Places (bookmarks, drives, network and
  cloud places, phones through KDE Connect), saved connections and the
  operation queue, chosen by a row of icons or by their names one under
  another.
- Workspaces (sets of tabs to switch between), bookmarks, folder history,
  synchronized browsing, quick search and a quick filter as you type, and a
  Quick View panel.

**Files**
- Copy and move in the background, queued, with undo and redo; a broken copy
  picks up where it stopped. The sidebar's Operations list shows each one,
  stopped from its × after asking; delete to the trash or for good. Their
  progress also fills the app's taskbar button on Windows, KDE Plasma and
  Cinnamon, its icon in Ubuntu's dock (and Dash to Dock, Dash to Panel or
  Plank on GNOME), and its Dock icon on macOS; GNOME without such a dock,
  Xfce, MATE, Budgie, LXQt and COSMIC have no place for it.
- Find Files (also in its own window): by name as you type, similar names
  too (`rprt` finds report), the best fits first; by text (also in Office
  files and PDFs), size, date and attributes, or typed filters (`ext:pdf
  size:>10mb dm:7d`); or duplicates by name, size or content. The folders are
  walked on every core, or names come from the app's own index of the whole
  computer, made without administrator rights and kept fresh in the
  background; the results sort by any column and go to a panel.
- Multi-Rename Tool, Synchronize Directories, Compare By Content, checksums
  (CRC32, MD5, SHA-1, SHA-256, SHA-512) made and verified, split and combine,
  attributes, links, occupied space.
- Archives open like folders: 7z, zip, rar, tar and others, through the 7-Zip
  that comes with the app, which also packs, unpacks and tests them.

**Viewing and editing**
- A viewer (F3) for text with syntax colouring and other character sets,
  pictures, PDF, HTML and e-books; with the add-ons below also video and
  sound, HEIC and AVIF photos, and Word, Excel and PowerPoint files.
- A built-in editor (F4) with search and a minimap, or the editor of your
  choice.
- In a terminal, `scview FILE` (or `scmd -v FILE`) is scmd's viewer alone, as
  Midnight Commander's mcview, and `scedit FILE` (`scmd -e FILE`) its editor,
  as mcedit: mcedit's keys (F3 marks a block, F5 copies it, F6 moves it) with
  the common ones beside them, syntax colours (in scmd's viewer too), word
  wrap, F9 menus, find and replace asking at each match, undo. scmd's F4
  opens it too, or `$EDITOR` instead (Configuration › Settings › Edit/View).

**Servers and the terminal**
- SFTP and FTP/FTPS; SMB and NFS shares through the system's own bridge
  (kio-fuse on KDE, gvfs on GNOME, the system's clients on Windows and macOS).
  A server's folder seen once shows again at once for the session, and one
  still reading can be left with Esc.
- With the rclone add-on, WebDAV, S3-compatible storage, Backblaze B2 and
  OpenStack Swift, alike on every system. Google Drive, OneDrive, Dropbox and
  other services are on the way: each needs the app registered with the
  provider first.
- Settings, connections and saved passwords are in one profile folder;
  Settings › Profile backs it up. The passwords are encrypted, their key in
  the system's keychain; with a master password, a backup restored on a new
  computer opens them once it is typed. `--profile FOLDER` uses another one.
- A terminal inside the window, with tabs, and a command line under the
  panels.
- Your own commands in the Tools menu, with placeholders for the panel's
  folder and the selected files.

**Fitting in**
- Total Commander's keys; every shortcut can be changed, and sets of them
  saved (Configuration › Shortcuts).
- F1 opens Quick Open, as Ctrl+Shift+P does: any command, its keys beside it, or a place.
- Every menu and menu item has a letter to press (underlined): Alt and the
  letter opens a menu, the letter alone picks in it, on Windows and Linux and
  in scmd, whose F9 opens the same menus.
- scmd does the window's work too: copies and moves through the same queue,
  the archive, checksum, split, link and attribute tools, Find Files,
  Synchronize Dirs, Multi-Rename, Compare By Content, Quick View, Quick Open,
  the user's tools and associations; the sidebar's sections open in a panel.
  Its Settings has the pages that matter in a terminal; its Shortcuts lists
  every key, which are set in the window for now.
- scmd has two skins of its own, Pastel Night (the default) and Pastel Gray
  (Settings › Display, or `scmd -S pastel-gray`); they are Midnight Commander
  skins too (`crates/sc-tui/skins/`), and mc's own load with `scmd -S <name>`
  (`default` is mc's classic blue).
- It follows the desktop's look: light or dark, the KDE, GNOME, COSMIC,
  Windows 11 or macOS style of controls, and the sidebar's blur on KDE
  Plasma and GNOME.
- Folders and files from other programs open in it (`sparkcommander FOLDER`,
  or a second start, which goes to the running window); on Linux it can be
  the desktop's file manager, answering browsers' "Show in folder".
- Help › Check for Updates, and daily if Settings › Add-ons says so.
- 36 languages ([the list](#translations)).

## Screenshots

| | |
|---|---|
| ![Inside a zip archive, with the terminal open, in the light look](docs/screenshots/linux/kde/main-light.png) | ![The viewer showing Rust code with syntax colouring](docs/screenshots/linux/kde/viewer.png) |
| Inside a zip archive, with the terminal open | The viewer |
| ![The Multi-Rename Tool previewing new names for eight photos](docs/screenshots/linux/kde/multi-rename.png) | ![scmd, the terminal version, in its Pastel Night skin](docs/screenshots/linux/scmd/main-pastel-night.png) |
| The Multi-Rename Tool | scmd, in a text terminal |

More, on [KDE Plasma, GNOME, Xfce, Cinnamon, MATE, Budgie, LXQt, COSMIC and
macOS, and scmd in both its skins](docs/screenshots.md).

## Download

[The releases](https://github.com/remoxio/spark-commander/releases) have it for
Linux (a .deb, an .rpm or a tar.gz) and Windows (an installer or a zip), for
x86_64 and ARM64, and macOS (a disk image), for Apple silicon and Intel. Or build it from source as below; the packaging scripts for each system
are in [`packaging/`](packaging).

## Building from source

You need [Rust](https://rustup.rs) 1.100 or newer (GPUI needs it) and, on
Linux, the development files of the usual desktop libraries. On Debian and
Ubuntu:

```sh
sudo apt install build-essential pkg-config clang cmake \
    libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libvulkan-dev \
    libfontconfig1-dev libfreetype-dev libx11-dev libx11-xcb-dev libxcb1-dev \
    libxcb-xkb-dev libxi-dev libdbus-1-dev libssl-dev libzstd-dev libasound2-dev
```

7-Zip and PDFium are not kept in git. Fetch them once after cloning (they are
checked against their published checksums), then build and run:

```sh
git clone https://github.com/remoxio/spark-commander.git
cd spark-commander
vendor/7zip/fetch.sh && vendor/pdfium/fetch.sh   # Windows: vendor\7zip\fetch.bat, vendor\pdfium\fetch.bat

cargo run -p sc-gui    # Spark Commander
cargo run -p sc-tui    # scmd
```

`cargo build --release -p sc-gui -p sc-tui` builds both programs,
`sparkcommander` and `scmd`. For a release folder with everything that goes
with them, see [Linux](packaging/linux/README.md),
[macOS](packaging/macos/README.md) and [Windows](packaging/windows/README.md).

| Crate | What it is |
|---|---|
| `sc-core` | everything the file manager does: panels, operations, archives, servers, viewers' content, settings |
| `sc-gui` | the desktop app, on [GPUI](https://www.gpui.rs) and GPUI Kit |
| `sc-tui` | scmd, on [ratatui](https://ratatui.rs) |

The desktop's look and the patched GPUI Kit come from [gpui-helper](https://github.com/remoxio/gpui-helper),
shared with other apps: `desktop-look` (colours, fonts, the control style, and small helpers
through which KDE's Qt style, a GTK 3 theme or libadwaita draw the controls) and `gpui-look`
(that look on GPUI Kit).

## Add-ons

The app works without them; Configuration › Settings › Add-ons downloads the
ones for your system, and the app offers them when a file needs one.

| Add-on | For |
|---|---|
| rclone | online storage |
| libmpv | video and sound, HEIC and AVIF photos |
| Craft tools | Word, Excel and PowerPoint files, shown as PDF |

7-Zip (archives) and PDFium (PDF) come with the app itself.

## Translations

Both programs speak 36 languages; Configuration › Settings › Language
chooses one, else the system's is used.

|   |   |   |   |
|---|---|---|---|
| Български<br>Bulgarian | Català<br>Catalan | 简体中文<br>Chinese (Simplified) | 繁體中文<br>Chinese (Traditional) |
| Hrvatski<br>Croatian | Čeština<br>Czech | Dansk<br>Danish | Nederlands<br>Dutch |
| English | Eesti<br>Estonian | Suomi<br>Finnish | Français<br>French |
| Deutsch<br>German | Ελληνικά<br>Greek | हिन्दी<br>Hindi | Magyar<br>Hungarian |
| Bahasa Indonesia<br>Indonesian | Italiano<br>Italian | 日本語<br>Japanese | 한국어<br>Korean |
| Latviešu<br>Latvian | Lietuvių<br>Lithuanian | Norsk bokmål<br>Norwegian Bokmål | Polski<br>Polish |
| Português (Brasil)<br>Portuguese (Brazil) | Português (Portugal)<br>Portuguese (Portugal) | Română<br>Romanian | Српски<br>Serbian |
| Slovenčina<br>Slovak | Slovenščina<br>Slovenian | Español<br>Spanish | Svenska<br>Swedish |
| ไทย<br>Thai | Türkçe<br>Turkish | Українська<br>Ukrainian | Tiếng Việt<br>Vietnamese |

The words of both programs are in [`l10n/`](l10n), one file per language,
with English as the source; [`l10n/README.md`](l10n/README.md) explains the
format.

## License

Spark Commander is free software: you can redistribute it and/or modify it
under the terms of the [GNU General Public License](LICENSE), version 3 or
(at your option) any later version.

The programs and libraries that come with it keep their own licenses: Help ›
About lists them, and a release folder carries their license files. The
patched GPUI Kit crates in [gpui-helper](https://github.com/remoxio/gpui-helper) are Apache-2.0.
