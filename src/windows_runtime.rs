use crate::{Event, ResultUi, coreadi};
use std::{
    io,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

const HELPER: &[u8] = include_bytes!("../../anisette-server.exe");
const LICENSES: &str = concat!(
    "Ferry\n",
    include_str!("../LICENSE"),
    "\nidevice\n",
    include_str!("../vendor/idevice-0.1.69/LICENSE.txt"),
    "\nAnisette (separate executable, modified for local V3 only)\n",
    "Source and dependency notices: https://github.com/somethingxdev/Ferry/releases\n",
    include_str!("../licenses/anisette/LICENSE"),
    "\n",
    include_str!("../licenses/anisette/THIRD_PARTY_NOTICES.md"),
    "\n",
    include_str!("../licenses/anisette/LICENSE-MIT-Anisette.py"),
);
const COMPONENT: &str = "CoreADI-26.x86_64";
const DOWNLOAD: &str =
    "A15 · Не удалось скачать CoreADI с sharebin.eu. Проверьте соединение и повторите попытку.";
const INVALID: &str = "A16 · CoreADI не прошёл проверку. Нужен компонент из macOS 26.7.1 (25G241).";
const STORAGE: &str =
    "A17 · Не удалось подготовить файлы Ferry. Проверьте свободное место и доступ к LocalAppData.";
const MISSING: &str = "A18 · Для входа нужен CoreADI. Запустите установку или продление вручную и подтвердите загрузку.";

fn file_error(error: io::Error) -> &'static str {
    if error.kind() == io::ErrorKind::InvalidData {
        INVALID
    } else {
        STORAGE
    }
}

fn unpack(cache: &Path) -> io::Result<PathBuf> {
    let dir = cache.join(env!("HELPER_SHA256"));
    let exe = dir.join("anisette-server.exe");
    let notices = dir.join("LICENSES.txt");
    if !notices.try_exists()? {
        coreadi::write_new(LICENSES.as_bytes(), &notices)?;
    }
    if !exe.try_exists()? {
        coreadi::write_new(HELPER, &exe)?;
    }
    Ok(exe)
}

pub(super) async fn prepare(
    app_dir: &Path,
    cache: &Path,
    events: Option<&mpsc::UnboundedSender<Event>>,
) -> ResultUi<(PathBuf, PathBuf)> {
    let adi = cache.join(COMPONENT);
    let target = adi.clone();
    let source = app_dir.to_owned();
    let cache = cache.to_owned();
    let exe = tokio::task::spawn_blocking(move || {
        if !target.try_exists()? {
            for path in [source.join(COMPONENT), source.join("adid")] {
                if path.try_exists()? {
                    coreadi::import(&path, &target)?;
                    break;
                }
            }
        }
        unpack(&cache)
    })
    .await
    .map_err(|_| STORAGE)?
    .map_err(file_error)?;
    if !tokio::fs::try_exists(&adi).await.map_err(file_error)? {
        let events = events.ok_or(MISSING)?;
        let (send, approval) = oneshot::channel();
        events
            .send(Event::DownloadCoreAdi(send))
            .map_err(|_| MISSING)?;
        approval.await.map_err(|_| MISSING)?;
        let _ = events.send(Event::Stage("Загрузка CoreADI с sharebin.eu…".into()));
        let bytes = download().await?;
        let target = adi.clone();
        tokio::task::spawn_blocking(move || coreadi::save(&bytes, &target))
            .await
            .map_err(|_| STORAGE)?
            .map_err(file_error)?;
    }
    Ok((exe, adi))
}

// Use an isolated client: no Apple headers, session cookies or redirects.
async fn download() -> ResultUi<Vec<u8>> {
    let mut response = reqwest::Client::builder()
        .tls_backend_native()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .no_gzip()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(90))
        .build()
        .map_err(|_| DOWNLOAD)?
        .post("https://sharebin.eu/files/CoreADI.x86_64")
        .body("")
        .send()
        .await
        .map_err(|_| DOWNLOAD)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(DOWNLOAD);
    }
    let mut bytes = Vec::with_capacity(coreadi::SIZE);
    while let Some(chunk) = response.chunk().await.map_err(|_| DOWNLOAD)? {
        if chunk.len() > coreadi::SIZE - bytes.len() {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[tokio::test]
    async fn clean_folder_requires_permission_and_blocks_modified_files() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (result, ()) = tokio::join!(prepare(temp.path(), &cache, Some(&tx)), async {
            let Some(Event::DownloadCoreAdi(cancel)) =
                tokio::time::timeout(Duration::from_secs(10), rx.recv())
                    .await
                    .unwrap()
            else {
                panic!()
            };
            drop(cancel);
        });
        assert_eq!(result, Err(MISSING));
        assert!(rx.try_recv().is_err());
        assert!(!cache.join(COMPONENT).exists());
        let exe = unpack(&cache).unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(std::fs::read(&exe).unwrap())),
            env!("HELPER_SHA256")
        );
        let adi = cache.join(COMPONENT);
        assert!(coreadi::save(&vec![0; coreadi::SIZE], &adi).is_err());
        assert!(!adi.exists());
        std::fs::write(&adi, "invalid").unwrap();
        assert!(
            crate::start_helper(&exe, &adi)
                .await
                .unwrap_err()
                .starts_with("A14")
        );
        std::fs::write(&exe, "invalid").unwrap();
        assert!(
            crate::start_helper(&unpack(&cache).unwrap(), &adi)
                .await
                .unwrap_err()
                .starts_with("A13")
        );
    }

    #[tokio::test]
    #[ignore = "Downloads the pinned component from sharebin.eu without signing in"]
    async fn first_download_then_offline_restart() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let (tx, mut rx) = mpsc::unbounded_channel();
        let (result, ()) = tokio::join!(prepare(temp.path(), &cache, Some(&tx)), async {
            let Some(Event::DownloadCoreAdi(approve)) =
                tokio::time::timeout(Duration::from_secs(10), rx.recv())
                    .await
                    .unwrap()
            else {
                panic!()
            };
            approve.send(()).unwrap();
        });
        let files = result.unwrap();
        assert_eq!(prepare(temp.path(), &cache, None).await.unwrap(), files);
        let (mut child, url) = crate::start_helper(&files.0, &files.1).await.unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        assert_eq!(
            client
                .get(format!("{url}/v3/client_info"))
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        child.kill().await.unwrap();
    }
}
