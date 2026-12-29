//! Desktop notifications.

use std::collections::HashMap;

/// Waits until it has been handed over. `icon` is a standard icon name.
pub fn show(title: &str, text: &str, icon: &str) {
    if let Err(e) = zbus::block_on(send(title, text, icon)) {
        eprintln!("Could not show a notification: {e}");
    }
}

async fn send(title: &str, text: &str, icon: &str) -> zbus::Result<()> {
    const SERVER: &str = "org.freedesktop.Notifications";
    let actions: [&str; 0] = [];
    let hints = HashMap::from([("desktop-entry", zbus::Variant::from("loadout"))]);
    let default_timeout = -1;
    let message = (
        "Loadout",
        0u32,
        icon,
        title,
        text,
        &actions[..],
        hints,
        default_timeout,
    );
    let connection = zbus::Connection::session().await?;
    connection
        .call_method(
            Some(SERVER),
            "/org/freedesktop/Notifications",
            Some(SERVER),
            "Notify",
            &message,
        )
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a desktop, so run it by hand: `cargo test -- --ignored`.
    #[test]
    #[ignore = "shows a real notification"]
    fn shows_a_notification() {
        zbus::block_on(send("Test battery is low", "12% left.", "battery-low")).unwrap();
    }
}
