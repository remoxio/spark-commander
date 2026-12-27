//! Lister's viewing, from remoxio-shared's file-viewer (shared with Sirona Mail); where a file comes
//! from and comparing files are Spark Commander's own.

pub mod compare;
pub mod origin;

pub use file_viewer::*;

/// The viewer's libraries, saved searches and cache are the app's; once, before any viewing.
pub fn init() {
    set_hooks(Hooks {
        bundled: |dir, name| crate::addons::bundled::path(dir, name),
        read_json: |name| crate::settings::read_json(name),
        write_json: |name, value| crate::settings::write_json(name, value),
        cache_dir: || Some(dirs::cache_dir()?.join("sparkcommander")),
    });
}
