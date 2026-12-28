use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

pub(super) const SIZE: usize = 3_677_696;

// Accept a thin executable or the x86_64 entry of a universal Mach-O.
fn intel_slice(bytes: &[u8]) -> Option<&[u8]> {
    let word = |data: &[u8]| Some(u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize);
    if word(bytes)? != 0xcafe_babe {
        return Some(bytes);
    }
    let count = word(&bytes[4..])?;
    let table = bytes.get(8..8usize.checked_add(count.checked_mul(20)?)?)?;
    for entry in table.as_chunks::<20>().0 {
        if word(entry)? == 0x0100_0007 {
            let start = word(&entry[8..])?;
            let len = word(&entry[12..])?;
            return bytes.get(start..start.checked_add(len)?);
        }
    }
    None
}

#[cfg(any(test, target_os = "macos"))]
pub(super) fn prepare(dest: &Path, system: &Path) -> io::Result<()> {
    if dest.try_exists()? {
        return Ok(());
    }
    let source = dest.with_file_name("adid");
    if source.try_exists()? {
        return import(&source, dest);
    }
    // Other macOS builds may have a different or ARM-only system component.
    match import(system, dest) {
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            Ok(())
        }
        result => result,
    }
}

pub(super) fn import(source: &Path, dest: &Path) -> io::Result<()> {
    let invalid = io::ErrorKind::InvalidData;
    let meta = fs::symlink_metadata(source)?;
    if !meta.is_file() || meta.len() > 32 * 1024 * 1024 {
        return Err(invalid.into());
    }
    let mut bytes = Vec::new();
    File::open(source)?
        .take(meta.len())
        .read_to_end(&mut bytes)?;
    let slice = intel_slice(&bytes).ok_or(invalid)?;
    save(slice, dest)
}

pub(super) fn save(slice: &[u8], dest: &Path) -> io::Result<()> {
    if slice.len() != SIZE || format!("{:x}", Sha256::digest(slice)) != env!("COREADI_SHA256") {
        return Err(io::ErrorKind::InvalidData.into());
    }
    write_new(slice, dest)
}

pub(super) fn write_new(bytes: &[u8], dest: &Path) -> io::Result<()> {
    let parent = dest.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.persist_noclobber(dest)?;
    Ok(())
}

#[test]
#[cfg(windows)]
#[ignore = "Needs local Apple CoreADI"]
fn imports_pinned_component_from_a_universal_file() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("adid");
    let dest = dir.path().join("CoreADI-26.x86_64");
    let pinned = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../CoreADI-26.x86_64"))?;
    let mut fat: Vec<u8> = [
        0xcafe_babe_u32,
        1,
        0x0100_0007,
        3,
        28,
        pinned.len() as u32,
        0,
    ]
    .into_iter()
    .flat_map(u32::to_be_bytes)
    .collect();
    fat.extend_from_slice(&pinned);
    fs::write(&source, fat)?;
    prepare(&dest, &source)?;
    assert_eq!(fs::read(dest)?, pinned);
    Ok(())
}

#[test]
fn import_checks_bounds_and_hash_before_writing() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = dir.path().join("adid");
    let dest = dir.path().join("CoreADI-26.x86_64");
    let mut fat: Vec<u8> = [0xcafe_babe_u32, 1, 0x0100_0007, 3, 28, 4, 0]
        .into_iter()
        .flat_map(u32::to_be_bytes)
        .collect();
    assert!(intel_slice(&fat).is_none());
    fat.extend_from_slice(b"test");
    assert_eq!(intel_slice(&fat), Some(&b"test"[..]));
    let system = dir.path().join("system");
    prepare(&dest, &system)?;
    fs::write(&system, &fat)?;
    prepare(&dest, &system)?;
    assert!(!dest.exists());
    fs::write(&source, fat)?;
    assert_eq!(
        prepare(&dest, &system).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    assert!(!dest.exists());
    fs::write(&dest, b"existing")?;
    prepare(&dest, &system)?;
    assert_eq!(fs::read(dest)?, b"existing");
    Ok(())
}
