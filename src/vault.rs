use isideload::util::storage::SideloadingStorage;
use rootcause::prelude::*;
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::ptr::null_mut;
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};
#[cfg(windows)]
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

#[derive(Clone)]
pub struct Vault(pub PathBuf);

#[cfg(windows)]
impl Vault {
    fn protect(&self, _key: &str, input: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
        let data = CRYPT_INTEGER_BLOB {
            cbData: input
                .len()
                .try_into()
                .map_err(|_| io::ErrorKind::InvalidInput)?,
            pbData: input.as_ptr().cast_mut(),
        };
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };
        // SAFETY: DPAPI reads data during the call, allocating its own result for LocalFree.
        unsafe {
            let ok = if encrypt {
                CryptProtectData(
                    &data,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            } else {
                CryptUnprotectData(
                    &data,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            };
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let result = if out.cbData == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec()
            };
            LocalFree(out.pbData.cast());
            Ok(result)
        }
    }
}

#[cfg(target_os = "macos")]
static KEYS: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, zeroize::Zeroizing<Vec<u8>>>>,
> = std::sync::LazyLock::new(Default::default);

#[cfg(target_os = "macos")]
impl Vault {
    fn server(&self) -> String {
        let root = if self.0.ends_with("adi-macos") {
            self.0.parent().unwrap_or(&self.0)
        } else {
            &self.0
        };
        format!(
            "{}.{}.invalid",
            crate::ID,
            format_args!("{:x}", Sha256::digest(root.as_os_str().as_encoded_bytes()))
        )
    }

    pub fn remove_key(&self) -> io::Result<()> {
        use gpui_platform_apple::keychain;
        let server = self.server();
        let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
        keys.remove(&server);
        if keychain::read_credentials(&server)
            .map_err(io::Error::other)?
            .is_some()
        {
            keychain::delete_credentials(&server).map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn secret(&self, create: bool) -> io::Result<zeroize::Zeroizing<Vec<u8>>> {
        use gpui_platform_apple::keychain;
        use ring::rand::{SecureRandom, SystemRandom};
        use zeroize::Zeroizing;
        let server = self.server();
        let mut keys = KEYS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(secret) = keys.get(&server).cloned() {
            return Ok(secret);
        }
        let invalid = |_| io::Error::from(io::ErrorKind::InvalidData);
        let read = || keychain::read_credentials(&server).map_err(io::Error::other);
        let mut item = read()?;
        if item.is_none() && create {
            let mut secret = Zeroizing::new([0u8; 32]);
            SystemRandom::new().fill(&mut *secret).map_err(invalid)?;
            keychain::write_credentials_if_not_exists(&server, "Ferry", &*secret)
                .map_err(io::Error::other)?;
            item = read()?;
        }
        let (account, secret) = item.ok_or(io::ErrorKind::NotFound)?;
        let secret = Zeroizing::new(secret);
        if account != "Ferry" {
            return Err(io::ErrorKind::InvalidData.into());
        }
        keys.insert(server, secret.clone());
        Ok(secret)
    }

    fn protect(&self, key: &str, input: &[u8], encrypt: bool) -> io::Result<Vec<u8>> {
        use ring::{
            aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
            rand::{SecureRandom, SystemRandom},
        };
        let invalid = |_| io::Error::from(io::ErrorKind::InvalidData);
        let secret = self.secret(encrypt)?;
        let cipher = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, &secret).map_err(invalid)?);
        let file = self.file(key);
        let aad = Aad::from(file.as_os_str().as_encoded_bytes());
        if encrypt {
            let mut nonce = [0; 12];
            SystemRandom::new().fill(&mut nonce).map_err(invalid)?;
            let mut data = input.to_vec();
            cipher
                .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), aad, &mut data)
                .map_err(invalid)?;
            Ok([nonce.as_slice(), &data].concat())
        } else {
            let (nonce, data) = input
                .split_at_checked(12)
                .ok_or(io::ErrorKind::InvalidData)?;
            let mut data = data.to_vec();
            let plain = cipher
                .open_in_place(
                    Nonce::try_assume_unique_for_key(nonce).map_err(invalid)?,
                    aad,
                    &mut data,
                )
                .map_err(invalid)?;
            Ok(plain.to_vec())
        }
    }
}
impl Vault {
    fn file(&self, key: &str) -> PathBuf {
        self.0.join(format!("{:x}.bin", Sha256::digest(key)))
    }
}
impl SideloadingStorage for Vault {
    fn store(&self, key: &str, value: &str) -> Result<(), Report> {
        fs::create_dir_all(&self.0)?;
        let mut f = tempfile::NamedTempFile::new_in(&self.0)?;
        f.write_all(&self.protect(key, value.as_bytes(), true)?)?;
        f.as_file().sync_all()?;
        f.persist(self.file(key))?;
        Ok(())
    }
    fn retrieve(&self, key: &str) -> Result<Option<String>, Report> {
        match fs::read(self.file(key)) {
            Ok(data) => Ok(Some(String::from_utf8(self.protect(key, &data, false)?)?)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    fn delete(&self, key: &str) -> Result<bool, Report> {
        match fs::remove_file(self.file(key)) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
}
#[test]
fn protected_roundtrip() -> Result<(), Report> {
    let dir = tempfile::tempdir()?;
    let v = Vault(dir.path().to_owned());
    v.store("test", "private-test-value")?;
    assert!(
        !fs::read(v.file("test"))?
            .windows(18)
            .any(|w| w == b"private-test-value")
    );
    assert_eq!(v.retrieve("test")?.as_deref(), Some("private-test-value"));
    v.delete("test")?;
    assert!(v.retrieve("test")?.is_none());
    #[cfg(target_os = "macos")]
    v.remove_key()?;
    Ok(())
}
