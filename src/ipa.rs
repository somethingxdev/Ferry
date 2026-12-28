use isideload::sideload::application::Application;
use rootcause::option_ext::OptionExt;
use rootcause::prelude::*;
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::os::windows::{ffi::OsStrExt, fs::OpenOptionsExt};
use std::{
    fs::{self, File},
    io::{self, Read, Seek},
    path::{Path, PathBuf},
};

macro_rules! ensure {
    ($condition:expr,$message:literal) => {
        if !$condition {
            bail!($message)
        }
    };
}

pub struct Package {
    _temp: tempfile::TempDir,
    pub path: PathBuf,
    pub id: String,
    pub name: String,
    pub digest: String,
    pub version: Option<String>,
    pub build: Option<String>,
    pub has_extensions: bool,
}

pub fn versions(info: &plist::Dictionary) -> (Option<String>, Option<String>) {
    let field = |key: &str| {
        info.get(key)?
            .as_string()
            .filter(|s| !s.is_empty() && s.len() <= 64)
            .map(str::to_owned)
    };
    (
        field("CFBundleShortVersionString"),
        field("CFBundleVersion"),
    )
}

fn safe(path: &str) -> bool {
    !path.contains(['\\', ':', '\0'])
        && path.trim_end_matches('/').split('/').all(|part| {
            let base = part.split('.').next().unwrap_or("").trim().to_uppercase();
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !matches!(base.as_str(), "CON" | "AUX" | "PRN" | "NUL")
                && !base
                    .strip_prefix("LPT")
                    .or_else(|| base.strip_prefix("COM"))
                    .is_some_and(|s| {
                        matches!(s, "¹" | "²" | "³")
                            || (s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
                    })
        })
}

#[cfg(target_os = "macos")]
pub fn local_ipa(source: &Path) -> bool {
    source.is_absolute()
        && !source.as_os_str().as_encoded_bytes().starts_with(b"//")
        && source
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("ipa"))
        && !source.components().any(|c| {
            matches!(
                c.as_os_str().to_str(),
                Some("Mobile Documents" | "CloudStorage")
            )
        })
}

#[cfg(windows)]
pub fn local_ipa(source: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = source.components().next() else {
        return false;
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return false;
    };
    if !source.is_absolute()
        || !source
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("ipa"))
    {
        return false;
    }
    let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
    // SAFETY: root is a null-terminated drive root. Accept removable, fixed and RAM disks.
    matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6)
        && !source
            .as_os_str()
            .encode_wide()
            .skip(2)
            .any(|c| c == b':' as u16)
}

pub fn unpack(source: &Path, expected: Option<&str>) -> Result<Package, Report> {
    #[cfg(windows)]
    use std::os::windows::fs::MetadataExt;
    #[cfg(windows)]
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    ensure!(local_ipa(source), "local IPA required");
    // A drive-local path can still point to a network share or cloud placeholder.
    let mut part = PathBuf::new();
    for component in source.components() {
        part.push(component);
        if matches!(component, std::path::Component::Normal(_)) {
            #[cfg(target_os = "macos")]
            ensure!(
                !fs::symlink_metadata(&part)?.is_symlink(),
                "local file without redirects required"
            );
            #[cfg(windows)]
            ensure!(
                fs::symlink_metadata(&part)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "local file without redirects required"
            );
        }
    }
    let mut options = File::options();
    #[cfg(windows)]
    options.share_mode(1);
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = options.read(true).open(source)?;
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let mut stat = std::mem::MaybeUninit::uninit();
        // SAFETY: The file stays open and fstatfs initializes stat on success.
        unsafe {
            ensure!(
                libc::fstatfs(file.as_raw_fd(), stat.as_mut_ptr()) == 0
                    && stat.assume_init().f_flags & libc::MNT_LOCAL as u32 != 0,
                "local volume required"
            );
        }
    }
    ensure!(file.metadata()?.is_file(), "regular file required");
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    let digest = format!("{:x}", hash.finalize());
    ensure!(expected.is_none_or(|s| s == digest), "file changed");
    file.rewind()?;
    let mut zip = zip::ZipArchive::new(file)?;
    ensure!(zip.len() <= 150_000, "too many archive entries");
    let temp = tempfile::tempdir()?;
    let mut remaining = 12_u64 << 30;
    for i in 0..zip.len() {
        let item = zip.by_index(i)?;
        let name = item.name()?;
        ensure!(safe(&name) && !item.is_symlink(), "unsafe entry");
        if !name.starts_with("Payload/") || item.is_dir() {
            continue;
        }
        ensure!(item.size() <= remaining, "archive too big");
        let dest = temp.path().join(item.enclosed_name().ok_or_report()?);
        let plist = dest
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("Info.plist"));
        ensure!(!plist || item.size() < 8 << 20, "plist too big");
        fs::create_dir_all(dest.parent().ok_or_report()?)?;
        let size = item.size();
        ensure!(
            io::copy(&mut item.take(size + 1), &mut File::create_new(&dest)?)? == size,
            "size mismatch"
        );
        if plist {
            let info = plist::Value::from_file(&dest)?;
            if let Some(exe) = info
                .as_dictionary()
                .and_then(|d| d.get("CFBundleExecutable"))
                .and_then(|v| v.as_string())
            {
                ensure!(safe(exe) && !exe.contains('/'), "bad executable");
            }
        }
        remaining -= size;
    }
    let mut apps = fs::read_dir(temp.path().join("Payload"))?.collect::<io::Result<Vec<_>>>()?;
    apps.retain(|d| d.path().extension().is_some_and(|s| s == "app"));
    ensure!(apps.len() == 1, "one app required");
    // isideload treats regular files as a second archive outside our extraction limits.
    ensure!(apps[0].file_type()?.is_dir(), "app directory required");
    let path = apps[0].path();
    let app = Application::new(path.clone())?;
    ensure!(app.get_special_app().is_none(), "special app");
    let id = app.main_bundle_id()?;
    ensure!(
        !id.is_empty()
            && id.len() <= 255
            && id.split('.').all(|part| !part.is_empty()
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')),
        "invalid bundle identifier"
    );
    let name = app.main_app_name()?.to_string();
    let (version, build) = versions(&app.bundle.app_info);
    Ok(Package {
        _temp: temp,
        path,
        id,
        name,
        digest,
        version,
        build,
        has_extensions: !app.bundle.app_extensions().is_empty(),
    })
}
#[test]
fn rejects_windows_escape() {
    for p in [
        "Payload/../file",
        "Payload/CON.dll",
        "Payload/COM¹.txt",
        "C:/file",
        "/tmp/x",
        "Payload/a:b",
        r"Payload\a",
    ] {
        assert!(!safe(p))
    }
    assert!(safe("Payload/Мой проект.app/Info.plist"));
    for path in [
        r"\\server\share\file.ipa",
        "//host/share/file.ipa",
        r"C:file.ipa",
        r"C:\a:stream.ipa",
        "app.ipa",
    ] {
        assert!(!local_ipa(Path::new(path)));
    }
}

#[test]
fn rejects_app_file_before_parsing() -> Result<(), Report> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Demo.ipa");
    #[cfg(target_os = "macos")]
    let path = dir.path().canonicalize()?.join("Demo.ipa");
    let mut zip = zip::ZipWriter::new(File::create(&path)?);
    zip.start_file("Payload/Demo.app", zip::write::SimpleFileOptions::default())?;
    drop(zip.finish()?);
    let Err(error) = unpack(&path, None) else {
        panic!("accepted a file as an app")
    };
    assert!(error.to_string().contains("app directory required"));
    Ok(())
}

#[test]
fn unpack_and_verify_local_ipa() -> Result<(), Report> {
    use std::io::Write;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("Demo.ipa");
    #[cfg(target_os = "macos")]
    let path = dir.path().canonicalize()?.join("Demo.ipa");
    let mut zip = zip::ZipWriter::new(File::create(&path)?);
    zip.start_file(
        "Payload/Demo.app/Info.plist",
        zip::write::SimpleFileOptions::default(),
    )?;
    zip.write_all(
        br#"<?xml version="1.0"?><plist version="1.0"><dict>
      <key>CFBundleName</key><string>Demo</string>
      <key>CFBundleIdentifier</key><string>local.demo</string>
      <key>CFBundleExecutable</key><string>Demo</string>
    </dict></plist>"#,
    )?;
    zip.start_file(
        "Payload/Demo.app/Demo",
        zip::write::SimpleFileOptions::default(),
    )?;
    zip.write_all(b"fixture")?;
    drop(zip.finish()?);
    let package = unpack(&path, None)?;
    assert_eq!(package.id, "local.demo");
    assert!(unpack(&path, Some("changed")).is_err());
    assert!(package.path.join("Demo").exists());
    let linked = path.with_file_name("linked.ipa");
    #[cfg(target_os = "macos")]
    use std::os::unix::fs::symlink as symlink_file;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_file;
    if symlink_file(&path, &linked).is_ok() {
        assert!(unpack(&linked, None).is_err());
    }
    Ok(())
}
