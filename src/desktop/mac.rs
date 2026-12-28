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
    let config = serde_json::json!({"Label": ID, "ProgramArguments":[exe.to_str().ok_or(())?, "--tray"],"RunAtLoad":true});
    let exists = path.try_exists().map_err(|_| ())?;
    if exists && plist::from_file::<_, serde_json::Value>(&path).map_err(|_| ())? != config {
        return Err(());
    }
    match enabled {
        Some(true) if !exists => {
            fs::create_dir_all(&dir).map_err(|_| ())?;
            let mut file = tempfile::NamedTempFile::new_in(&dir).map_err(|_| ())?;
            plist::to_writer_xml(&mut file, &config).map_err(|_| ())?;
            file.persist_noclobber(path).map_err(|_| ())?;
        }
        Some(false) if exists => fs::remove_file(path).map_err(|_| ())?,
        _ => {}
    }
    Ok(enabled.unwrap_or(exists))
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
