//! Help › Check for Updates, also run at start and daily per Settings › Add-ons.

use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::notification::Notification;
use gpui_kit::*;
use sc_core::t;

/// After the window is up, then a day apart.
const FIRST: Duration = Duration::from_secs(5);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

pub fn init(cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut wait = FIRST;
        loop {
            cx.background_executor().timer(wait).await;
            wait = DAY;
            cx.update(|cx| {
                if crate::current_settings(cx).is_some_and(|settings| settings.update_check) && !sc_core::system::packaged() {
                    check(false, cx);
                }
            });
        }
    })
    .detach();
}

/// Asks GitHub; `asked` from the menu, which also says when this is the newest or asking failed.
pub fn check(asked: bool, cx: &mut App) {
    // The Store updates its copies: its Downloads page, not GitHub's.
    if sc_core::system::packaged() {
        return cx.open_url("ms-windows-store://downloadsandupdates");
    }
    let found = cx.background_spawn(async { sc_core::update::newer() });
    cx.spawn(async move |cx| {
        let found = found.await;
        cx.update(|cx| {
            let current = env!("CARGO_PKG_VERSION");
            let note = match found {
                Ok(Some(release)) => Notification::info(t!("update.newer", version = release.version, current = current)).action(move |_, _, _| {
                    let page = release.page.clone();
                    Button::new("update-download").primary().label(t!("update.download")).on_click(move |_, _, cx| cx.open_url(&page))
                }),
                Ok(None) if asked => Notification::success(t!("update.latest", current = current)),
                Err(err) if asked => Notification::error(t!("update.failed", err = err)),
                _ => return,
            };
            crate::notify_main(note, cx);
        });
    })
    .detach();
}
