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
pub mod trash;
pub mod taskbar;
pub mod user_path;
pub use desktop_look::theme;
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
pub use desktop_look::toolkit_style;

/// Installed from the Microsoft Store (an MSIX package), which updates it and puts scmd on the PATH.
#[cfg(windows)]
pub fn packaged() -> bool {
    use windows::Win32::Foundation::APPMODEL_ERROR_NO_PACKAGE;
    let mut length = 0;
    let found = unsafe { windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName(&mut length, None) };
    found != APPMODEL_ERROR_NO_PACKAGE
}

#[cfg(not(windows))]
pub fn packaged() -> bool {
    false
}
