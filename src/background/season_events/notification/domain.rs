use crate::error::Result;

/// A request to display a native OS notification.
#[derive(Debug, Clone)]
pub struct NativeNotification {
    /// Heading shown as the notification title.
    pub title: String,
    /// Body text shown under the title.
    pub body: String,
    /// Inline SVG markup used as the notification image (written to a temp file by the OS impl).
    pub icon_svg: String,
}

/// OS contract for showing a native system notification. Each platform implements its own way of
/// writing the icon to a temp file and handing title/body to the system notification center.
pub trait NotificationSystem {
    fn show(notification: &NativeNotification) -> Result<()>;
}
