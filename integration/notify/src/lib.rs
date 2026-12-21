//! System notifications for Bitras apps.
//!
//! Linux-first client for the `org.freedesktop.Notifications` service,
//! adapted from Rune's `rune-notify` design: post with an optional
//! string tag, re-posting the same tag replaces the live notification,
//! and removing goes through the server id returned on post. Calls are
//! synchronous-blocking -- post from a worker thread (see
//! [`spawn_post`]), never from the UI thread's hot path.
//!
//! Pure payload construction ([`NotifyArgs`]) is transport-agnostic and
//! unit-tested without a daemon; [`LinuxTransport`] is the real zbus
//! blocking backend. Click/activation callbacks, the Flatpak portal
//! fallback, and permission flows are deliberately out of scope here.

use std::collections::HashMap;
use std::fmt;

/// Hint urgency (`urgency` hint byte 0/1/2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

impl Urgency {
    pub fn to_byte(self) -> u8 {
        match self {
            Urgency::Low => 0,
            Urgency::Normal => 1,
            Urgency::Critical => 2,
        }
    }
}

/// One hint value in a `Notify` call (`a{sv}` entry).
#[derive(Clone, Debug, PartialEq)]
pub enum HintValue {
    Byte(u8),
    Str(String),
    Bool(bool),
}

/// A notification to post. Silent by default; `sound(true)` opts into
/// the daemon's default sound.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notification {
    title: String,
    body: String,
    tag: Option<String>,
    icon: Option<String>,
    actions: Vec<(String, String)>,
    default_action_label: Option<String>,
    urgency: Urgency,
    category: Option<String>,
    sound: bool,
    expire_timeout_ms: i32,
}

impl Notification {
    pub fn new(title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            body: body.into(),
            expire_timeout_ms: -1,
            ..Default::default()
        }
    }

    /// Tag used for replace/remove bookkeeping (the server id is what
    /// `replaces_id` carries; the tag is our own stable key).
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tag = Some(tag.into());
        self
    }

    /// Themed icon name or absolute icon path (`icon` argument).
    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Extra action button `(id, label)`; ids are daemon-defined and
    /// round-trip on activation (click callbacks are out of scope).
    pub fn with_action(mut self, id: impl Into<String>, label: impl Into<String>) -> Self {
        self.actions.push((id.into(), label.into()));
        self
    }

    /// Label for the implicit `default` action emitted first when set.
    pub fn with_default_action(mut self, label: impl Into<String>) -> Self {
        self.default_action_label = Some(label.into());
        self
    }

    pub fn with_urgency(mut self, urgency: Urgency) -> Self {
        self.urgency = urgency;
        self
    }

    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = Some(category.into());
        self
    }

    pub fn with_sound(mut self, sound: bool) -> Self {
        self.sound = sound;
        self
    }

    /// Server semantics: -1 = server default, 0 = never expires, > 0 = ms.
    pub fn with_expire_timeout_ms(mut self, ms: i32) -> Self {
        self.expire_timeout_ms = ms;
        self
    }

    pub fn tag(&self) -> Option<&str> {
        self.tag.as_deref()
    }
}

/// Transport-agnostic `Notify` arguments (pure; testable offline).
#[derive(Clone, Debug, PartialEq)]
pub struct NotifyArgs {
    pub app_name: String,
    pub replaces_id: u32,
    pub icon: String,
    pub summary: String,
    pub body: String,
    /// Flattened `[id, label, id, label, ...]` (`"default"` first when set).
    pub actions: Vec<String>,
    pub hints: Vec<(String, HintValue)>,
    pub expire_timeout_ms: i32,
}

/// Build [`NotifyArgs`] for `n`: `replaces_id` is the live server id
/// for the notification's tag (0 = post new).
pub fn build_notify_args(app_name: &str, replaces_id: u32, n: &Notification) -> NotifyArgs {
    let mut actions = Vec::new();
    if let Some(label) = &n.default_action_label {
        actions.push("default".to_string());
        actions.push(label.clone());
    }
    for (id, label) in &n.actions {
        actions.push(id.clone());
        actions.push(label.clone());
    }
    let mut hints = vec![("urgency".to_string(), HintValue::Byte(n.urgency.to_byte()))];
    if let Some(category) = &n.category {
        hints.push(("category".to_string(), HintValue::Str(category.clone())));
    }
    if n.sound {
        hints.push((
            "sound-name".to_string(),
            HintValue::Str("dialog-information".to_string()),
        ));
    } else {
        hints.push(("suppress-sound".to_string(), HintValue::Bool(true)));
    }
    NotifyArgs {
        app_name: app_name.to_string(),
        replaces_id,
        icon: n.icon.clone().unwrap_or_default(),
        summary: n.title.clone(),
        body: n.body.clone(),
        actions,
        hints,
        expire_timeout_ms: n.expire_timeout_ms,
    }
}

/// Backend failure (session connect, call, or reply decode).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotifyError {
    Message(String),
}

impl fmt::Display for NotifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotifyError::Message(m) => write!(f, "notify: {m}"),
        }
    }
}

impl std::error::Error for NotifyError {}

/// Notification backend. Implementations must be callable from any
/// thread; calls may block briefly on the session bus.
pub trait Transport: Send + Sync {
    fn notify(&self, args: &NotifyArgs) -> Result<u32, NotifyError>;
    fn close_notification(&self, id: u32) -> Result<(), NotifyError>;
    fn capabilities(&self) -> Result<Vec<String>, NotifyError>;
}

/// Tag-aware notifier over a [`Transport`]: posting with a tag that is
/// already live replaces that notification (`replaces_id`).
pub struct Notifier<T: Transport> {
    transport: T,
    app_name: String,
    live_by_tag: HashMap<String, u32>,
}

impl<T: Transport> Notifier<T> {
    pub fn new(transport: T, app_name: impl Into<String>) -> Self {
        Self {
            transport,
            app_name: app_name.into(),
            live_by_tag: HashMap::new(),
        }
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    /// Post `n`; returns the server notification id.
    pub fn post(&mut self, n: &Notification) -> Result<u32, NotifyError> {
        let replaces_id = n
            .tag()
            .and_then(|tag| self.live_by_tag.get(tag).copied())
            .unwrap_or(0);
        let id = self
            .transport
            .notify(&build_notify_args(&self.app_name, replaces_id, n))?;
        if let Some(tag) = &n.tag {
            self.live_by_tag.insert(tag.clone(), id);
        }
        Ok(id)
    }

    /// Remove a live notification by tag, if tracked.
    pub fn remove_by_tag(&mut self, tag: &str) -> Result<bool, NotifyError> {
        match self.live_by_tag.remove(tag) {
            Some(id) => {
                self.transport.close_notification(id)?;
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Remove a notification by server id (untracks its tag).
    pub fn remove_by_id(&mut self, id: u32) -> Result<(), NotifyError> {
        self.live_by_tag.retain(|_, v| *v != id);
        self.transport.close_notification(id)
    }
}

/// Post on a background thread (blocking D-Bus calls off the UI path).
pub fn spawn_post<T>(
    mut notifier: Notifier<T>,
    n: Notification,
) -> std::thread::JoinHandle<Result<u32, NotifyError>>
where
    T: Transport + Send + 'static,
{
    std::thread::spawn(move || notifier.post(&n))
}

/// Linux `org.freedesktop.Notifications` backend over a blocking
/// session-bus connection.
#[cfg(unix)]
pub struct LinuxTransport {
    conn: zbus::blocking::Connection,
}

#[cfg(unix)]
const DEST: &str = "org.freedesktop.Notifications";
#[cfg(unix)]
const PATH: &str = "/org/freedesktop/Notifications";
#[cfg(unix)]
const IFACE: &str = "org.freedesktop.Notifications";

#[cfg(unix)]
impl LinuxTransport {
    pub fn session() -> Result<Self, NotifyError> {
        let conn = zbus::blocking::Connection::session()
            .map_err(|e| NotifyError::Message(format!("session bus: {e}")))?;
        Ok(Self { conn })
    }

    fn call<'a>(
        &self,
        method: &'a str,
        body: &'a (impl zbus::export::serde::ser::Serialize + zbus::zvariant::DynamicType + Sync),
    ) -> Result<zbus::Message, NotifyError> {
        self.conn
            .call_method(Some(DEST), PATH, Some(IFACE), method, body)
            .map_err(|e| NotifyError::Message(format!("{method}: {e}")))
    }
}

#[cfg(unix)]
impl Transport for LinuxTransport {
    fn notify(&self, args: &NotifyArgs) -> Result<u32, NotifyError> {
        use std::collections::HashMap as StdMap;
        use zbus::zvariant::Value;

        let mut hints: StdMap<String, Value> = StdMap::new();
        for (key, value) in &args.hints {
            let value = match value {
                HintValue::Byte(b) => Value::U8(*b),
                HintValue::Str(s) => Value::Str(s.clone().into()),
                HintValue::Bool(b) => Value::Bool(*b),
            };
            hints.insert(key.clone(), value);
        }
        let actions: Vec<&str> = args.actions.iter().map(String::as_str).collect();
        let body = (
            args.app_name.as_str(),
            args.replaces_id,
            args.icon.as_str(),
            args.summary.as_str(),
            args.body.as_str(),
            actions,
            hints,
            args.expire_timeout_ms,
        );
        let reply = self.call("Notify", &body)?;
        reply
            .body()
            .deserialize::<u32>()
            .map_err(|e| NotifyError::Message(format!("Notify reply: {e}")))
    }

    fn close_notification(&self, id: u32) -> Result<(), NotifyError> {
        let _ = self.call("CloseNotification", &(id,))?;
        Ok(())
    }

    fn capabilities(&self) -> Result<Vec<String>, NotifyError> {
        let reply = self.call("GetCapabilities", &())?;
        reply
            .body()
            .deserialize::<Vec<String>>()
            .map_err(|e| NotifyError::Message(format!("GetCapabilities reply: {e}")))
    }
}

/// Convenience constructor: a [`Notifier`] over the Linux session bus.
#[cfg(unix)]
pub fn linux(app_name: impl Into<String>) -> Result<Notifier<LinuxTransport>, NotifyError> {
    Ok(Notifier::new(LinuxTransport::session()?, app_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeTransport {
        calls: Mutex<Vec<NotifyArgs>>,
        next_id: Mutex<u32>,
        closed: Mutex<Vec<u32>>,
    }

    impl FakeTransport {
        fn new() -> Self {
            Self {
                next_id: Mutex::new(41),
                ..Default::default()
            }
        }
        fn calls(&self) -> Vec<NotifyArgs> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Transport for FakeTransport {
        fn notify(&self, args: &NotifyArgs) -> Result<u32, NotifyError> {
            // Mirrors the daemon: replaces_id 0 allocates, otherwise the
            // same notification keeps its id.
            let mut next = self.next_id.lock().unwrap();
            let id = if args.replaces_id == 0 {
                let id = *next;
                *next += 1;
                id
            } else {
                args.replaces_id
            };
            self.calls.lock().unwrap().push(args.clone());
            Ok(id)
        }
        fn close_notification(&self, id: u32) -> Result<(), NotifyError> {
            self.closed.lock().unwrap().push(id);
            Ok(())
        }
        fn capabilities(&self) -> Result<Vec<String>, NotifyError> {
            Ok(vec!["actions".to_string(), "body".to_string()])
        }
    }

    #[test]
    fn post_replace_and_remove_by_tag() {
        let mut notifier = Notifier::new(FakeTransport::new(), "BitrasTest");
        let n = Notification::new("Build done", "core + backends green")
            .with_tag("build")
            .with_urgency(Urgency::Critical);
        let id1 = notifier.post(&n).unwrap();
        let id2 = notifier.post(&n).unwrap();
        assert_eq!(id1, id2, "same tag must replace, not allocate");
        let calls = notifier.transport().calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].replaces_id, 0);
        assert_eq!(calls[1].replaces_id, id1);
        assert_eq!(calls[0].app_name, "BitrasTest");
        assert_eq!(calls[0].summary, "Build done");
        assert_eq!(calls[0].expire_timeout_ms, -1);

        assert!(notifier.remove_by_tag("build").unwrap());
        assert_eq!(*notifier.transport().closed.lock().unwrap(), vec![id1]);
        assert!(!notifier.remove_by_tag("build").unwrap());
        // After removal the next post allocates a fresh id.
        let id3 = notifier.post(&n).unwrap();
        assert_ne!(id3, id1);
    }

    #[test]
    fn actions_flatten_default_first() {
        let n = Notification::new("t", "b")
            .with_default_action("Open")
            .with_action("dismiss", "Dismiss");
        let args = build_notify_args("app", 0, &n);
        assert_eq!(args.actions, vec!["default", "Open", "dismiss", "Dismiss"]);
    }

    #[test]
    fn hints_urgency_category_and_sound() {
        let silent = Notification::new("t", "b").with_category("im.received");
        let args = build_notify_args("app", 7, &silent);
        assert_eq!(args.replaces_id, 7);
        assert!(args
            .hints
            .contains(&("urgency".to_string(), HintValue::Byte(1))));
        assert!(args
            .hints
            .contains(&("category".to_string(), HintValue::Str("im.received".into()))));
        assert!(args
            .hints
            .contains(&("suppress-sound".to_string(), HintValue::Bool(true))));

        let loud = Notification::new("t", "b")
            .with_sound(true)
            .with_urgency(Urgency::Low)
            .with_expire_timeout_ms(0);
        let args = build_notify_args("app", 0, &loud);
        assert!(args
            .hints
            .contains(&("urgency".to_string(), HintValue::Byte(0))));
        assert!(args.hints.iter().any(|(k, _)| k == "sound-name"));
        assert!(!args.hints.iter().any(|(k, _)| k == "suppress-sound"));
        assert_eq!(args.expire_timeout_ms, 0);
    }

    #[test]
    #[ignore = "requires a running org.freedesktop.Notifications daemon"]
    #[cfg(unix)]
    fn linux_daemon_roundtrip() {
        let mut notifier = linux("bitras-notify-test").unwrap();
        let caps = notifier.transport().capabilities().unwrap();
        assert!(!caps.is_empty());
        let id = notifier
            .post(&Notification::new("Bitras notify", "daemon roundtrip").with_tag("test"))
            .unwrap();
        assert!(id > 0);
        assert!(notifier.remove_by_tag("test").unwrap());
    }
}
