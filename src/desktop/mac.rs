use super::{Event, ID, UnboundedSender};
use std::{fs, io, path::PathBuf, process::Command};

fn home() -> io::Result<PathBuf> {
    std::env::home_dir().ok_or_else(|| io::Error::other("Home directory unavailable"))
}

pub fn local_data() -> io::Result<PathBuf> {
    Ok(home()?.join("Library/Application Support"))
}

pub fn first_instance(_: bool, _: UnboundedSender<Event>) -> io::Result<bool> {
    let dir = local_data()?.join(ID);
    fs::create_dir_all(&dir)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("instance.lock"))?;
    match lock.try_lock() {
        Ok(()) => {
            // Hold the lock for the process lifetime, including time in the menu bar.
            std::mem::forget(lock);
            Ok(true)
        }
        Err(fs::TryLockError::WouldBlock) => Ok(false),
        Err(fs::TryLockError::Error(err)) => Err(err),
    }
}

pub fn startup_error() {
    let _ = Command::new("/usr/bin/osascript").args(["-e",r#"display alert "Ferry could not start" message "Check access to Application Support and Keychain.""#]).status();
}

pub fn visible(window: &gpui_kit::Window, show: bool, cx: &mut gpui_kit::App) {
    if show {
        cx.activate(true);
        window.activate_window();
    } else {
        cx.hide();
    }
}

pub fn startup(enabled: Option<bool>) -> Result<bool, ()> {
    let dir = home().map_err(|_| ())?.join("Library/LaunchAgents");
    let path = dir.join(format!("{ID}.plist"));
    let exe = std::env::current_exe().map_err(|_| ())?;
    startup_plist(&path, &exe, enabled)
}

fn is_own_launch_agent(value: &serde_json::Value, exe: &std::path::Path) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    if map.len() != 3
        || map.get("Label").and_then(serde_json::Value::as_str) != Some(ID)
        || map.get("RunAtLoad").and_then(serde_json::Value::as_bool) != Some(true)
    {
        return false;
    }
    let Some(args) = map
        .get("ProgramArguments")
        .and_then(serde_json::Value::as_array)
    else {
        return false;
    };
    let [program, flag] = args.as_slice() else {
        return false;
    };
    let (Some(program), Some("--tray")) = (program.as_str(), flag.as_str()) else {
        return false;
    };
    !program.is_empty() && std::path::Path::new(program).file_name() == exe.file_name()
}

fn startup_plist(
    path: &std::path::Path,
    exe: &std::path::Path,
    enabled: Option<bool>,
) -> Result<bool, ()> {
    let config = serde_json::json!({"Label": ID, "ProgramArguments": [exe.to_str().ok_or(())?, "--tray"], "RunAtLoad": true});
    let exists = path.try_exists().map_err(|_| ())?;
    let matches = if exists {
        let current: serde_json::Value = plist::from_file(path).map_err(|_| ())?;
        if current != config && !is_own_launch_agent(&current, exe) {
            return Err(());
        }
        current == config
    } else {
        false
    };
    match enabled {
        Some(true) if !matches => {
            let dir = path.parent().ok_or(())?;
            fs::create_dir_all(dir).map_err(|_| ())?;
            let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| ())?;
            plist::to_writer_xml(&mut file, &config).map_err(|_| ())?;
            if exists {
                file.persist(path).map_err(|_| ())?;
            } else {
                file.persist_noclobber(path).map_err(|_| ())?;
            }
        }
        Some(false) if exists => fs::remove_file(path).map_err(|_| ())?,
        _ => {}
    }
    Ok(enabled.unwrap_or(matches))
}

#[test]
fn launch_agent_updates_after_app_move_and_rejects_foreign_plist() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("{ID}.plist"));
    let old = PathBuf::from("/Users/test/Downloads/Ferry.app/Contents/MacOS/Ferry");
    let moved = PathBuf::from("/Applications/Ferry.app/Contents/MacOS/Ferry");
    assert_eq!(startup_plist(&path, &old, None), Ok(false));
    assert_eq!(startup_plist(&path, &old, Some(true)), Ok(true));
    assert_eq!(startup_plist(&path, &old, None), Ok(true));
    // Moving the app shows startup as off for the new location and allows updating or removing it.
    assert_eq!(startup_plist(&path, &moved, None), Ok(false));
    assert_eq!(startup_plist(&path, &moved, Some(true)), Ok(true));
    assert_eq!(startup_plist(&path, &moved, None), Ok(true));
    assert_eq!(startup_plist(&path, &old, Some(false)), Ok(false));
    assert!(!path.exists());
    assert_eq!(startup_plist(&path, &moved, Some(true)), Ok(true));
    assert_eq!(startup_plist(&path, &moved, Some(false)), Ok(false));
    assert!(!path.exists());
    // A foreign plist with extra keys or another program is never overwritten or removed.
    let foreign = serde_json::json!({"Label": ID, "ProgramArguments": ["/bin/echo", "--tray"], "RunAtLoad": true});
    plist::to_file_xml(&path, &foreign).unwrap();
    assert_eq!(startup_plist(&path, &moved, None), Err(()));
    assert_eq!(startup_plist(&path, &moved, Some(true)), Err(()));
    assert_eq!(startup_plist(&path, &moved, Some(false)), Err(()));
    assert_eq!(
        plist::from_file::<_, serde_json::Value>(&path).unwrap(),
        foreign
    );
}

pub(super) fn notify(text: &str) -> bool {
    Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            r#"display notification (item 1 of argv) with title "Ferry""#,
            "-e",
            "end run",
            text,
        ])
        .status()
        .is_ok_and(|s| s.success())
}
