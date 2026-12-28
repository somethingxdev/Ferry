use crate::{App, Event, ID, Job, Request, devices, inventory, run};
use isideload::util::storage::SideloadingStorage;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::sleep;
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
#[cfg(windows)]
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    core::HSTRING,
};

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0},
    System::{Com::CoTaskMemFree, Threading::*},
    UI::{
        Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath},
        WindowsAndMessaging::*,
    },
};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(windows)]
pub fn local_data() -> std::io::Result<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut path = std::ptr::null_mut();
    // SAFETY: The shell returns an allocated, null-terminated UTF-16 path on success.
    unsafe {
        if SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut path) < 0 {
            return Err(std::io::Error::other("LocalAppData unavailable"));
        }
        let mut len = 0;
        while *path.add(len) != 0 {
            len += 1;
        }
        let dir = std::ffi::OsString::from_wide(std::slice::from_raw_parts(path, len));
        CoTaskMemFree(path.cast());
        Ok(dir.into())
    }
}

#[cfg(windows)]
pub fn startup_error() {
    // SAFETY: All strings are static, null-terminated; there is no parent window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            windows_sys::w!("Ferry could not start. Check the Windows tray and graphics driver."),
            windows_sys::w!("Ferry"),
            MB_ICONERROR,
        );
    }
}

#[cfg(windows)]
pub fn first_instance(hidden: bool, events: UnboundedSender<Event>) -> std::io::Result<bool> {
    let mutex: Vec<_> = format!("{ID}-sim\0").encode_utf16().collect();
    let signal: Vec<_> = format!("{ID}-restore\0").encode_utf16().collect();
    // SAFETY: Names are terminated and the handles live until process exit.
    let (wake, existing, native) = unsafe {
        let wake = CreateEventW(std::ptr::null(), 0, 0, signal.as_ptr());
        let native = GetLastError() == ERROR_ALREADY_EXISTS;
        if wake.is_null() || CreateMutexW(std::ptr::null(), 0, mutex.as_ptr()).is_null() {
            return Err(std::io::Error::last_os_error());
        }
        (
            wake as usize,
            GetLastError() == ERROR_ALREADY_EXISTS,
            native,
        )
    };
    if existing {
        if !hidden {
            // SAFETY: wake is valid until process exit; message strings are static.
            unsafe {
                if native {
                    SetEvent(wake as _);
                } else {
                    MessageBoxW(
                        std::ptr::null_mut(),
                        windows_sys::w!(
                            "Close the previous version of Ferry in the tray before starting this one.\nСначала закройте предыдущую версию Ferry через меню в трее."
                        ),
                        windows_sys::w!("Ferry"),
                        MB_ICONINFORMATION,
                    );
                }
            }
        }
        return Ok(false);
    }
    std::thread::Builder::new()
        .name("restore".into())
        .spawn(move || {
            // SAFETY: No other thread closes this process-lifetime event handle.
            while unsafe { WaitForSingleObject(wake as _, INFINITE) } == WAIT_OBJECT_0 {
                if events.send(Event::Show).is_err() {
                    break;
                }
            }
        })?;
    Ok(true)
}

#[cfg(windows)]
pub fn visible(window: &gpui_kit::Window, show: bool, _: &mut gpui_kit::App) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(raw) = handle.as_raw()
    {
        let hwnd = raw.hwnd.get() as _;
        // SAFETY: GPUI owns this live window on the current UI thread.
        unsafe {
            let cmd = if !show {
                SW_HIDE
            } else if IsIconic(hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            ShowWindowAsync(hwnd, cmd);
        }
        if show {
            window.activate_window();
        }
    }
}

#[cfg(windows)]
pub fn startup(enabled: Option<bool>) -> Result<bool, ()> {
    let exe = std::env::current_exe().map_err(|_| ())?;
    let command = format!(r#""{}" --tray"#, exe.to_str().ok_or(())?);
    let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let run = r"Software\Microsoft\Windows\CurrentVersion\Run";
    let key = if enabled == Some(true) {
        if command.encode_utf16().count() >= 260 {
            return Err(());
        }
        root.create_subkey(run).map_err(|_| ())?.0
    } else {
        let access = winreg::enums::KEY_QUERY_VALUE
            | if enabled.is_some() {
                winreg::enums::KEY_SET_VALUE
            } else {
                0
            };
        match root.open_subkey_with_flags(run, access) {
            Ok(key) => key,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err(()),
        }
    };
    startup_value(&key, ID, &command, enabled).map_err(|_| ())
}

#[cfg(windows)]
fn startup_value(
    key: &winreg::RegKey,
    name: &str,
    command: &str,
    enabled: Option<bool>,
) -> std::io::Result<bool> {
    let current = match key.get_value::<String, _>(name) {
        Ok(value) => Some(value),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if let Some(enable) = enabled {
        if enable {
            key.set_value(name, &command)?;
        } else if current.as_deref() == Some(command) {
            key.delete_value(name)?;
        }
        return Ok(enable);
    }
    Ok(current.as_deref() == Some(command))
}

#[test]
#[cfg(windows)]
fn startup_toggles_only_its_own_value() -> std::io::Result<()> {
    let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let path = format!(r"Software\FerryStartupTest-{}", std::process::id());
    let (key, _) = root.create_subkey(&path)?;
    let cmd = r#""C:\My Apps\Ferry.exe" --tray"#;
    key.set_value("unrelated", &"other")?;
    let set = |enabled| startup_value(&key, "test", cmd, enabled);
    assert!(!set(None)?);
    assert!(set(Some(true))? && set(None)?);
    startup_value(&key, "test", "different path", Some(false))?;
    assert_eq!(key.get_value::<String, _>("test")?, cmd);
    assert!(!set(Some(false))? && !set(None)?);
    assert_eq!(key.get_value::<String, _>("unrelated")?, "other");
    drop(key);
    root.delete_subkey(path)
}

pub struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    exit: MenuItem,
}

impl Tray {
    pub fn new(events: UnboundedSender<Event>) -> Result<Self, Box<dyn std::error::Error>> {
        let open = MenuItem::with_id("open", "Open Ferry", true, None);
        let exit = MenuItem::with_id("exit", "Quit", true, None);
        let menu = Menu::with_items(&[&open, &exit])?;
        let builder = TrayIconBuilder::new();
        #[cfg(windows)]
        let builder = builder.with_icon(Icon::from_resource(1, Some((32, 32)))?);
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(Icon::from_rgba(
            include_bytes!("../icons/menu.rgba").to_vec(),
            36,
            36,
        )?);
        let icon = builder
            .with_tooltip("Ferry")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        let actions = events.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let _ = actions.send(if event.id().as_ref() == "exit" {
                Event::Quit
            } else {
                Event::Show
            });
        })));
        TrayIconEvent::set_event_handler(Some(move |event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                let _ = events.send(Event::Show);
            }
        }));
        Ok(Self {
            _icon: icon,
            open,
            exit,
        })
    }

    pub fn localize(&self, ru: bool) {
        self.open.set_text(if ru {
            "Открыть Ferry"
        } else {
            "Open Ferry"
        });
        self.exit.set_text(if ru { "Выйти" } else { "Quit" });
    }
}

#[derive(Clone, Copy)]
pub enum Alert {
    Due(u64),
    Failed,
    Renewed,
}

// Only the public interval may appear in Windows notification history.
fn alert_text(alert: Alert, ru: bool) -> String {
    let reminder;
    let text = match (alert, ru) {
        (Alert::Due(hours), ru) => {
            reminder = if ru {
                format!(
                    "Срок подписи истекает в ближайшие {hours} ч или уже истёк. Откройте Ferry для продления."
                )
            } else {
                format!(
                    "A signature expires within {hours} hours or has expired. Open Ferry to renew."
                )
            };
            reminder.as_str()
        }
        (Alert::Failed, false) => "Renewal failed. Open Ferry to check the details.",
        (Alert::Failed, true) => "Продлить подпись не удалось. Подробности в Ferry.",
        (Alert::Renewed, false) => "App signature renewed.",
        (Alert::Renewed, true) => "Подпись приложения продлена.",
    };
    text.to_owned()
}

#[cfg(windows)]
fn toast_xml(alert: Alert, ru: bool) -> String {
    let text = alert_text(alert, ru);
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>Ferry</text><text>{text}</text></binding></visual></toast>"#
    )
}

#[cfg(windows)]
fn toast(id: &str, xml: &str) -> Result<(), Box<dyn std::error::Error>> {
    // Portable builds have no installer to register a Windows notification sender.
    let (key, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(format!(r"Software\Classes\AppUserModelId\{id}"))?;
    key.set_value("DisplayName", &"Ferry")?;
    let content = XmlDocument::new()?;
    content.LoadXml(&HSTRING::from(xml))?;
    let notification = ToastNotification::CreateToastNotification(&content)?;
    #[cfg(test)]
    {
        notification.SetSuppressPopup(true)?;
        notification.SetTag(&HSTRING::from("ferry-test"))?;
        notification.SetGroup(&HSTRING::from("test"))?;
    }
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(id))?.Show(&notification)?;
    Ok(())
}

#[test]
#[cfg(windows)]
#[ignore = "Posts a silent test notification to the local Windows notification service"]
fn windows_accepts_notification() -> Result<(), Box<dyn std::error::Error>> {
    let id = "local.myloader.desktop";
    toast(id, &toast_xml(Alert::Renewed, true))?;
    ToastNotificationManager::History()?.RemoveGroupedTagWithId(
        &HSTRING::from("ferry-test"),
        &HSTRING::from("test"),
        &HSTRING::from(id),
    )?;
    Ok(())
}

pub fn alert(app: &App, alert: Alert) {
    let vault = app.vault.clone();
    let events = app.events.clone();
    tokio::task::spawn_blocking(move || {
        let ru = vault.retrieve("language").ok().flatten().as_deref() == Some("ru");
        #[cfg(windows)]
        let failed = toast(ID, &toast_xml(alert, ru)).is_err();
        #[cfg(target_os = "macos")]
        let failed = !mac::notify(&alert_text(alert, ru));
        if failed {
            let _ = events.send(Event::NotificationError);
        }
    });
}

pub fn renewal_cutoff(now: u64, hours: u64) -> u64 {
    now.saturating_add(hours * 3600)
}

fn due(job: &Job, cutoff: u64) -> bool {
    !job.missing && job.expires.is_some_and(|expires| expires <= cutoff)
}

type Key = (String, String, Option<u64>);

fn key(job: &Job) -> Key {
    (job.device.clone(), job.id.clone(), job.expires)
}

struct Retry {
    next: Instant,
    failures: usize,
}

fn queue_for<'a>(
    jobs: &'a [Job],
    device: &str,
    cutoff: u64,
    attempts: &HashMap<Key, Retry>,
) -> Vec<&'a Job> {
    let mut queue = jobs
        .iter()
        .filter(|j| {
            j.device == device
                && j.session.is_some()
                && due(j, cutoff)
                && attempts
                    .get(&key(j))
                    .is_none_or(|retry| retry.next <= Instant::now())
        })
        .collect::<Vec<_>>();
    queue.sort_by_key(|j| j.expires);
    queue
}

#[test]
fn queue_orders_by_expiry_and_isolates_opt_ins_and_retries_per_phone() {
    let job = |device, id, expires| {
        serde_json::from_value::<Job>(serde_json::json!({
            "device":device, "id":id, "name":"demo", "path":"test.ipa", "digest":"test",
            "expires": expires, "session":["test",{"token":"test","duration":0,"expiry":0},"test"]
        }))
        .unwrap()
    };
    let mut jobs = vec![
        job("a", "later", 500),
        job("b", "same", 200),
        job("a", "same", 200),
        job("a", "manual", 80),
        job("a", "missing", 90),
        job("a", "early", 172801),
    ];
    jobs[3].session = None;
    jobs[4].missing = true;
    let mut attempts = HashMap::new();
    let ids = |device, attempts: &HashMap<Key, Retry>| {
        queue_for(&jobs, device, renewal_cutoff(0, 48), attempts)
            .iter()
            .map(|j| j.id.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(ids("a", &attempts), ["same", "later"]);
    assert_eq!(
        queue_for(&jobs, "a", renewal_cutoff(0, 72), &attempts).len(),
        3
    );
    attempts.insert(
        key(&jobs[2]),
        Retry {
            next: Instant::now() + Duration::from_secs(300),
            failures: 1,
        },
    );
    assert_eq!(ids("a", &attempts), ["later"]);
    assert_eq!(ids("b", &attempts), ["same"]);
}

fn retry_delay(error: &str, failures: usize) -> Duration {
    let temporary = matches!(error, crate::DEVICE | inventory::UNAVAILABLE)
        || error.starts_with("I06 · ")
        || error.starts_with("I05 · ");
    let minutes = if temporary {
        [5, 15, 60].get(failures).copied().unwrap_or(360)
    } else {
        360
    };
    Duration::from_secs(minutes * 60)
}

#[test]
fn connection_retries_back_off_without_repeating_apple_requests_immediately() {
    for error in [
        crate::DEVICE,
        inventory::UNAVAILABLE,
        "I06 · lost",
        "I05 · locked",
    ] {
        assert_eq!(
            [0, 1, 2, 3, 4].map(|n| retry_delay(error, n).as_secs()),
            [300, 900, 3600, 21600, 21600]
        );
    }
    for error in [
        "S07 · expired",
        "N05 · limited",
        "I04 · signature",
        inventory::DIFFERENT,
    ] {
        assert_eq!(retry_delay(error, 0).as_secs(), 21600);
    }
}

pub async fn monitor(app: Arc<App>) {
    let mut warned = HashSet::new();
    let mut attempts = HashMap::new();
    let connected = Arc::new(tokio::sync::Notify::new());
    tokio::spawn(devices::watch(app.events.clone(), connected.clone()));
    let mut delay = Duration::from_secs(8);
    loop {
        tokio::select! {
            _ = sleep(delay) => {},
            _ = connected.notified() => {},
        }
        check(&app, &mut warned, &mut attempts).await;
        delay = Duration::from_secs(300);
    }
}

async fn check(state: &App, warned: &mut HashSet<Key>, attempts: &mut HashMap<Key, Retry>) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let Ok(hours) = state.renewal_hours() else {
        return;
    };
    let cutoff = renewal_cutoff(now, hours);
    let Ok(jobs) = state.jobs() else { return };
    // Changing the interval must not reset a failed Apple request's cooldown.
    let active: HashSet<_> = jobs.iter().filter(|j| !j.missing).map(key).collect();
    warned.retain(|id| active.contains(id));
    attempts.retain(|id, _| active.contains(id));
    if !jobs.iter().any(|j| due(j, cutoff)) {
        return;
    }
    let mut renewed = false;
    for device in devices::available(false).await.unwrap_or_default() {
        let device = &device.udid;
        let queue = queue_for(&jobs, device, cutoff, attempts);
        if queue.is_empty() {
            continue;
        }
        if let Ok(rows) = inventory::rows(state, device).await {
            for job in queue {
                let id = key(job);
                if !rows.iter().any(|r| r.can_renew(job)) {
                    continue;
                }
                let Ok(_guard) = state.lock.try_lock() else {
                    return;
                };
                if state.renewal_hours() != Ok(hours) {
                    return;
                }
                let Ok(current) = state.jobs() else { return };
                if !current.iter().any(|j| {
                    key(j) == id && j.session.is_some() && due(j, cutoff) && j.digest == job.digest
                }) {
                    continue;
                }
                let _ = state.events.send(Event::AutoStart(device.clone()));
                let request = Request {
                    device: device.clone(),
                    renew: Some(job.id.clone()),
                    ..Default::default()
                };
                let result = run(state, request, None).await;
                let error = result.err();
                let _ = state.events.send(Event::AutoFinish(error.clone()));
                drop(_guard);
                if let Some(error) = error {
                    let failures = attempts.get(&id).map_or(0, |retry| retry.failures);
                    attempts.insert(
                        id.clone(),
                        Retry {
                            next: Instant::now() + retry_delay(&error, failures),
                            failures: failures + 1,
                        },
                    );
                    warned.insert(id);
                    if failures == 0 {
                        alert(state, Alert::Failed);
                    }
                    break;
                }
                renewed = true;
            }
        }
    }
    if renewed {
        alert(state, Alert::Renewed);
    }
    if state.renewal_hours() != Ok(hours) {
        return;
    }
    let Ok(current) = state.jobs() else { return };
    let mut remind = false;
    for j in current.iter().filter(|j| due(j, cutoff)) {
        remind |= warned.insert(key(j));
    }
    if remind {
        alert(state, Alert::Due(hours));
    }
}

#[test]
fn reminders_are_per_device_and_expiry_and_skip_missing_apps() {
    let mut job: Job = serde_json::from_str(
        r#"{"device":"a","id":"app","name":"App","digest":"x","path":"x.ipa","expires":172801}"#,
    )
    .unwrap();
    for hours in [24, 48, 72] {
        job.expires = Some(1 + hours * 3600);
        assert!(!due(&job, renewal_cutoff(0, hours)));
        assert!(due(&job, renewal_cutoff(1, hours)));
        assert!(due(&job, renewal_cutoff(300_000, hours)));
        for ru in [true, false] {
            assert!(alert_text(Alert::Due(hours), ru).contains(&hours.to_string()));
        }
    }
    job.expires = None;
    assert!(!due(&job, renewal_cutoff(1, 72)));
    job.expires = Some(172801);
    let mut warned = HashSet::new();
    assert!(warned.insert(key(&job)));
    assert!(!warned.insert(key(&job)));
    job.device = "b".into();
    assert!(warned.insert(key(&job)));
    job.expires = Some(86402);
    assert!(warned.insert(key(&job)));
    job.missing = true;
    assert!(!due(&job, 100000));
}
