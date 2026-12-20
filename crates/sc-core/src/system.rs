//! What the system and the desktop give: look, disks, menus, clipboard, shells, admin rights.
//! The look (`theme`, `toolkit_style`, `adwaita`) is desktop-look's, kept at these paths.

#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub use desktop_look::adwaita;
pub mod clipboard;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub mod desktop;
pub mod devices;
pub mod elevate;
#[cfg(target_os = "macos")]
pub mod finder;
pub mod in_use;
pub mod instance;
pub mod properties;
#[cfg(windows)]
pub mod shell_icon;
#[cfg(windows)]
pub mod shell_menu;
pub mod shells;
pub mod tags;
pub mod taskbar;
pub mod user_path;
pub use desktop_look::theme;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub use desktop_look::toolkit_style;
