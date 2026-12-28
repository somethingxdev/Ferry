#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(any(test, target_os = "macos"))]
mod anisette;
#[cfg(windows)]
mod coreadi;
mod desktop;
mod devices;
mod diagnosis;
mod inventory;
mod ipa;
mod messages;
mod profile;
#[cfg(windows)]
mod runtime;
mod ui;
mod vault;
#[cfg(windows)]
use isideload::anisette::remote_v3::RemoteV3AnisetteProvider;
use isideload::{
    anisette::AnisetteProvider,
    auth::apple_account::{
        AppToken, AppleAccount, TwoFactorCallbackParams, TwoFactorCallbackResponse,
    },
    dev::{
        developer_session::DeveloperSession,
        devices::DevicesApi,
        teams::{DeveloperTeam, TeamsApi},
    },
    sideload::{
        SideloaderBuilder,
        builder::{ExtensionsBehavior, ExtensionsBehaviorSelection, MaxCertsBehavior},
    },
    util::{
        callbacks::{ExtensionsBehaviorCallbackBox, MaxCertsCallbackBox},
        storage::SideloadingStorage,
    },
};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, mpsc, oneshot},
    time::timeout,
};
use ui::Event;
use vault::Vault;
#[cfg(not(feature = "sandbox"))]
const ID: &str = "local.myloader.desktop";
#[cfg(feature = "sandbox")]
const ID: &str = "local.ferry.bench060";
type ResultUi<T> = Result<T, &'static str>;
type Session = (String, AppToken, String);
const SAVE: &str = "Не удалось прочитать или обновить защищённые данные.";
#[cfg(windows)]
const LOCAL: &str =
    "A12 · Не удалось запустить Anisette. Проверьте разрешения Windows на запуск приложения.";
#[cfg(target_os = "macos")]
const LOCAL: &str =
    "A19 · macOS не предоставила данные Anisette через AOSKit. Вход на этом Mac недоступен.";
#[cfg(windows)]
const DEVICE: &str =
    "Подключите iPhone, разблокируйте его и подтвердите доверие в Apple Devices или iTunes.";
#[cfg(target_os = "macos")]
const DEVICE: &str = "Подключите iPhone, разблокируйте его и подтвердите доверие в Finder.";
const LOGIN: &str = "Введите Apple ID и пароль.";
const BUSY: &str = "Установка уже выполняется.";
const TEAM: &str =
    "S01 · Не удалось выбрать личную команду. Проверьте сессию и соглашение Apple Developer.";
const NOT_EXTENDED: &str = "Apple не продлила срок профиля. Установка отменена.";
const RENEWAL_HOURS: [u64; 3] = [24, 48, 72];
const DEFAULT_HOURS: u64 = 48;
const IPA: &str = "Проверьте IPA: нужно одно приложение в локальном файле вне облачной папки. Ссылки и пакеты с передачей ключа не поддерживаются.";

#[derive(Serialize, Deserialize)]
struct Job {
    name: String,
    id: String,
    path: PathBuf,
    digest: String,
    device: String,
    expires: Option<u64>,
    session: Option<Session>,
    signed_id: Option<String>,
    version: Option<String>,
    #[serde(default)]
    missing: bool,
}
impl Job {
    fn matches(&self, device: &str, id: &str) -> bool {
        self.device == device && self.id == id
    }
}
fn remove_job(jobs: &mut Vec<Job>, device: &str, id: &str) {
    jobs.retain(|j| !j.matches(device, id));
}
#[test]
fn removing_or_replacing_an_app_preserves_other_phones_and_apps() {
    let job = |device: &str, id: &str| Job {
        name: "App".into(),
        id: id.into(),
        device: device.into(),
        path: "app.ipa".into(),
        digest: String::new(),
        expires: None,
        session: None,
        signed_id: None,
        version: None,
        missing: false,
    };
    let mut jobs = vec![job("a", "demo"), job("b", "demo"), job("b", "other")];
    let prior = jobs.iter().find(|j| j.matches("b", "demo")).unwrap();
    assert_eq!(prior.device, "b");
    remove_job(&mut jobs, "b", "demo");
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].device, "a");
    assert_eq!(jobs[1].id, "other");
}
struct App {
    vault: Vault,
    lock: Mutex<()>,
    events: mpsc::UnboundedSender<Event>,
}
impl App {
    fn renewal_hours(&self) -> ResultUi<u64> {
        let Some(value) = self.vault.retrieve("renewal_hours").map_err(|_| SAVE)? else {
            return Ok(DEFAULT_HOURS);
        };
        value
            .parse()
            .ok()
            .filter(|h| RENEWAL_HOURS.contains(h))
            .ok_or(SAVE)
    }

    fn set_renewal_hours(&self, hours: u64) -> ResultUi<()> {
        if !RENEWAL_HOURS.contains(&hours) {
            return Err(SAVE);
        }
        let _guard = self.lock.try_lock().map_err(|_| BUSY)?;
        self.vault
            .store("renewal_hours", &hours.to_string())
            .map_err(|_| SAVE)
    }

    fn jobs(&self) -> ResultUi<Vec<Job>> {
        let json = self.vault.retrieve("jobs").map_err(|_| SAVE)?;
        serde_json::from_str(json.as_deref().unwrap_or("[]")).map_err(|_| SAVE)
    }
    fn save(&self, jobs: &[Job]) -> ResultUi<()> {
        self.vault
            .store("jobs", &serde_json::to_string(jobs).map_err(|_| SAVE)?)
            .map_err(|_| SAVE)
    }
}
#[test]
fn renewal_setting_is_protected_validated_and_reset_with_the_vault() {
    let temp = tempfile::tempdir().unwrap();
    let app = App {
        vault: Vault(temp.path().join("vault")),
        lock: Mutex::new(()),
        events: mpsc::unbounded_channel().0,
    };
    assert_eq!(app.renewal_hours(), Ok(48));
    for hours in [48, 24, 72] {
        app.set_renewal_hours(hours).unwrap();
        assert_eq!(app.renewal_hours(), Ok(hours));
    }
    assert_eq!(app.set_renewal_hours(96), Err(SAVE));
    assert_eq!(app.renewal_hours(), Ok(72));
    app.vault.store("renewal_hours", "0").unwrap();
    assert_eq!(app.renewal_hours(), Err(SAVE));
    forget(&app, None, None).unwrap();
    assert_eq!(app.renewal_hours(), Ok(48));
}
fn language(state: &App, value: Option<String>) -> ResultUi<String> {
    if let Some(locale) = value {
        let _guard = state.lock.try_lock().map_err(|_| BUSY)?;
        if !matches!(locale.as_str(), "en" | "ru") {
            return Err(SAVE);
        }
        state.vault.store("language", &locale).map_err(|_| SAVE)?;
        return Ok(locale);
    }
    Ok(state
        .vault
        .retrieve("language")
        .map_err(|_| SAVE)?
        .unwrap_or_else(|| "en".into()))
}
fn forget(state: &App, id: Option<String>, device: Option<String>) -> ResultUi<()> {
    let _guard = state.lock.try_lock().map_err(|_| BUSY)?;
    if let Some(id) = id {
        let mut jobs = state.jobs()?;
        remove_job(&mut jobs, &device.ok_or(DEVICE)?, &id);
        state.save(&jobs)
    } else if device.is_some() {
        Err("Запись удалена.")
    } else {
        if state.vault.0.exists() {
            #[cfg(target_os = "macos")]
            state.vault.remove_key().map_err(|_| SAVE)?;
            std::fs::remove_dir_all(&state.vault.0).map_err(|_| SAVE)?
        }
        Ok(())
    }
}
async fn browse() -> Option<PathBuf> {
    rfd::AsyncFileDialog::new()
        .add_filter("IPA", &["ipa"])
        .pick_file()
        .await
        .map(|p| p.path().to_owned())
}
#[cfg(windows)]
async fn local_helper(app: Option<&App>) -> ResultUi<(tokio::process::Child, String)> {
    let data = desktop::local_data().map_err(|_| LOCAL)?;
    let cache = data.join(ID).join("runtime");
    let (exe, adi) = runtime::prepare(&runtime_dir()?, &cache, app.map(|a| &a.events)).await?;
    start_helper(&exe, &adi).await
}

#[cfg(windows)]
fn runtime_dir() -> ResultUi<PathBuf> {
    #[cfg(any(debug_assertions, test))]
    return Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".."));
    #[cfg(not(any(debug_assertions, test)))]
    std::env::current_exe()
        .map_err(|_| LOCAL)?
        .parent()
        .map(PathBuf::from)
        .ok_or(LOCAL)
}

#[cfg(windows)]
async fn start_helper(
    exe: &std::path::Path,
    adi: &std::path::Path,
) -> ResultUi<(tokio::process::Child, String)> {
    use sha2::{Digest, Sha256};
    use std::{os::windows::fs::OpenOptionsExt, process::Stdio};
    use tokio::io::{AsyncBufReadExt, BufReader};
    let verify = |path: &std::path::Path,
                  expected: &str,
                  changed: &'static str|
     -> ResultUi<std::fs::File> {
        let mut options = std::fs::File::options();
        options.share_mode(1);
        let mut file = options.read(true).open(path).map_err(|_| LOCAL)?;
        let mut hash = Sha256::new();
        std::io::copy(&mut file, &mut hash).map_err(|_| LOCAL)?;
        if format!("{:x}", hash.finalize()) != expected {
            return Err(changed);
        }
        Ok(file)
    };
    let _exe_lock = verify(
        exe,
        env!("HELPER_SHA256"),
        "A13 · Изменился файл Anisette. Запуск отменён.",
    )?;
    let _adi_lock = verify(
        adi,
        env!("COREADI_SHA256"),
        "A14 · Изменился файл CoreADI-26.x86_64. Запуск отменён.",
    )?;
    let mut command = tokio::process::Command::new(exe);
    command.creation_flags(0x08000000);
    let mut child = command
        .args([
            "--v3-only",
            "--backend",
            "macos",
            "--listen",
            "127.0.0.1:0",
            "--binary",
        ])
        .arg(adi)
        .current_dir(exe.parent().ok_or(LOCAL)?)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| LOCAL)?;
    let mut lines = BufReader::new(child.stderr.take().ok_or(LOCAL)?).lines();
    let line = timeout(Duration::from_secs(15), lines.next_line())
        .await
        .map_err(|_| LOCAL)?
        .map_err(|_| LOCAL)?
        .ok_or(LOCAL)?;
    let port = line
        .strip_prefix("Listening on 127.0.0.1:")
        .and_then(|line| line.split_once(';'))
        .and_then(|(port, _)| port.parse::<std::num::NonZeroU16>().ok())
        .ok_or(LOCAL)?;
    // Drain stderr without logging session data.
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    Ok((child, format!("http://127.0.0.1:{port}")))
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Needs local Apple CoreADI"]
async fn helper_listens_locally_without_login() {
    let (mut child, url) = local_helper(None).await.expect("verified helper starts");
    assert!(url.starts_with("http://127.0.0.1:"));
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    assert_eq!(client.get(&url).send().await.unwrap().status(), 404);
    assert_eq!(
        client
            .get(format!("{url}/v3/client_info"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    child.kill().await.expect("stop helper");
}

#[cfg(windows)]
fn local_provider(
    url: &str,
    storage: impl SideloadingStorage + 'static,
) -> ResultUi<RemoteV3AnisetteProvider> {
    // Use the profile reported by the local ADI component.
    Ok(
        RemoteV3AnisetteProvider::new(url, Box::new(storage), "0".into())
            .map_err(|_| LOCAL)?
            .set_client_info_override(None),
    )
}
#[derive(Default)]
struct Request {
    interactive: bool,
    path: Option<PathBuf>,
    device: String,
    email: Option<String>,
    password: Option<zeroize::Zeroizing<String>>,
    auto: Option<bool>,
    renew: Option<String>,
}
#[test]
fn reads_profile_expiration() {
    let info = plist::from_bytes(br#"<?xml version="1.0"?><plist version="1.0"><dict><key>ExpirationDate</key><date>2027-01-01T00:00:00Z</date></dict></plist>"#).unwrap();
    assert_eq!(profile::expiry(&info), Some(1798761600));
}
async fn install(state: &App, request: Request) -> Result<String, String> {
    let _guard = state.lock.try_lock().map_err(|_| BUSY)?;
    let renewal = request.renew.is_some();
    let result = run(state, request, None).await;
    if renewal {
        desktop::alert(
            state,
            if result.is_err() {
                desktop::Alert::Failed
            } else {
                desktop::Alert::Renewed
            },
        );
    }
    result
}

#[derive(Default)]
struct Batch {
    manual: Option<Session>,
    refreshed: HashMap<String, Session>,
}

impl Batch {
    fn select(&self, stored: Option<&Session>) -> Option<Session> {
        match stored {
            Some(session) => self
                .refreshed
                .get(&session.0.trim().to_lowercase())
                .or(Some(session))
                .cloned(),
            None => self.manual.clone(),
        }
    }

    fn remember(&mut self, manual: bool, session: Session) {
        let key = session.0.trim().to_lowercase();
        if manual {
            self.manual = Some(session.clone());
        }
        self.refreshed.insert(key, session);
    }
}

#[test]
fn batch_reuses_refreshed_sessions_per_apple_id_without_mixing_accounts() {
    let tok = |email: &str, value: &str| -> Session {
        (
            email.into(),
            serde_json::from_value(serde_json::json!({
                "token": value,
                "duration": 0,
                "expiry": 0
            }))
            .unwrap(),
            "adsid".into(),
        )
    };
    let mut batch = Batch::default();
    let alice_old = tok("Alice@iCloud.com", "old-a");
    let bob_old = tok("bob@icloud.com", "old-b");
    assert_eq!(batch.select(Some(&alice_old)).unwrap().1.token, "old-a");
    assert!(batch.select(None).is_none());

    batch.remember(false, tok("alice@icloud.com", "fresh-a"));
    assert_eq!(batch.select(Some(&alice_old)).unwrap().1.token, "fresh-a");
    assert_eq!(batch.select(Some(&bob_old)).unwrap().1.token, "old-b");
    assert!(batch.select(None).is_none());

    batch.remember(true, tok("bob@icloud.com", "fresh-b"));
    assert_eq!(batch.select(Some(&bob_old)).unwrap().1.token, "fresh-b");
    assert_eq!(batch.select(None).unwrap().1.token, "fresh-b");
}

async fn connect_account(
    state: &App,
    email: &str,
    anisette: impl AnisetteProvider + Send + Sync + 'static,
) -> Result<AppleAccount, String> {
    let status = |s: &str| {
        let _ = state.events.send(Event::Stage(s.to_owned()));
    };
    status("Подключение к Apple…");
    let mut account = AppleAccount::builder(email)
        .anisette_provider(anisette)
        .err_429_retries(None)
        .build()
        .await
        .map_err(|e| {
            diagnosis::reason(&e, "N00 · Ошибка соединения с Apple до проверки пароля.")
        })?;
    status("Подготовка локального Anisette…");
    timeout(
        Duration::from_secs(60),
        account
            .anisette_generator
            .get_anisette_data(account.grandslam_client.clone()),
    )
    .await
    .map_err(|_| "A00 · Время подготовки Anisette истекло.")?
    .map_err(|e| diagnosis::reason(&e, "A11 · Anisette не вернул данные. Пароль не проверялся."))?;
    Ok(account)
}

async fn authenticate(
    state: &App,
    account: &mut AppleAccount,
    pass: &str,
) -> Result<DeveloperSession, String> {
    let status = |s: &str| {
        let _ = state.events.send(Event::Stage(s.to_owned()));
    };
    let events = state.events.clone();
    let ask_code = move |_: TwoFactorCallbackParams| {
        let events = events.clone();
        async move {
            let (send, recv) = oneshot::channel();
            events
                .send(Event::Verify(send))
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
            let code = timeout(Duration::from_secs(150), recv).await??;
            Ok(if code.is_empty() {
                TwoFactorCallbackResponse::Abort
            } else {
                TwoFactorCallbackResponse::SubmitCode(code)
            })
        }
    };
    status("Вход в Apple ID…");
    account
        .login(pass, ask_code)
        .await
        .map_err(|e| diagnosis::reason(&e, "L03 · Не удалось завершить вход в Apple ID."))?;
    status("Запрос токена разработчика у Apple…");
    timeout(
        Duration::from_secs(60),
        DeveloperSession::from_account(account),
    )
    .await
    .map_err(|_| "T02 · Запрос токена не завершился за минуту.")?
    .map_err(|e| diagnosis::token_error(&e))
}

async fn renew_all(
    state: &App,
    device: String,
    ids: Vec<String>,
    email: Option<String>,
    mut password: Option<zeroize::Zeroizing<String>>,
) -> Result<(), String> {
    let _guard = state.lock.try_lock().map_err(|_| BUSY)?;
    if ids.is_empty() {
        return Err("Запись удалена.".into());
    }
    let jobs = state.jobs()?;
    let mut batch = Batch::default();
    for (index, id) in ids.into_iter().enumerate() {
        let job = jobs
            .iter()
            .find(|j| j.matches(&device, &id))
            .ok_or("Запись удалена.")?;
        let _ = state.events.send(Event::Batch(index, job.name.clone()));
        let mut req = Request {
            interactive: true,
            device: device.clone(),
            renew: Some(id),
            ..Default::default()
        };
        if job.session.is_none() && batch.manual.is_none() {
            req.email = email.clone();
            req.password = password.take();
        }
        let result = run(state, req, Some(&mut batch)).await;
        if let Err(e) = result {
            desktop::alert(state, desktop::Alert::Failed);
            return Err(e);
        }
    }
    desktop::alert(state, desktop::Alert::Renewed);
    Ok(())
}

fn select_team(teams: Vec<DeveloperTeam>, signed: Option<&str>) -> ResultUi<DeveloperTeam> {
    let single = teams.len() == 1;
    let mut candidates = teams.into_iter().filter(|team| {
        single || matches!(team.r#type.as_deref(), Some("Personal Team" | "Individual"))
    });
    if let Some(id) = signed {
        let (_, expected) = id.rsplit_once('.').ok_or(inventory::DIFFERENT)?;
        return candidates
            .find(|t| t.team_id == expected)
            .ok_or(inventory::DIFFERENT);
    }
    let only = candidates.next().ok_or(TEAM)?;
    if candidates.next().is_some() {
        return Err(TEAM);
    }
    Ok(only)
}

#[test]
fn renewals_stay_with_the_installed_team() {
    let team = |id: &str, kind: &str| DeveloperTeam {
        team_id: id.into(),
        r#type: Some(kind.into()),
        name: None,
        status: None,
    };
    let mut teams = vec![team("ORG", "Company/Organization"), team("A", "Individual")];
    assert_eq!(select_team(teams.clone(), None).unwrap().team_id, "A");
    teams.push(team("B", "Personal Team"));
    assert!(matches!(select_team(teams.clone(), None), Err(TEAM)));
    assert_eq!(
        select_team(teams.clone(), Some("demo.B")).unwrap().team_id,
        "B"
    );
    assert!(matches!(
        select_team(teams, Some("demo.C")),
        Err(inventory::DIFFERENT)
    ));
}

async fn run(state: &App, req: Request, batch: Option<&mut Batch>) -> Result<String, String> {
    let password = req.password;
    let status = |s: &str| {
        let _ = state.events.send(Event::Stage(s.to_owned()));
    };
    let (provider, d, _) = devices::phone(&req.device).await?;
    let mut jobs = state.jobs()?;
    let prior = match req.renew {
        Some(ref id) => Some(
            jobs.iter()
                .find(|j| j.matches(&d.udid, id))
                .ok_or("Запись удалена.")?,
        ),
        None => None,
    };
    let installed = match prior {
        Some(job) => Some(inventory::verify(&provider, job).await?),
        None => None,
    };
    let path = prior.map(|j| j.path.clone()).or(req.path).ok_or(IPA)?;
    status("Проверка и распаковка IPA…");
    let expected = prior.map(|j| j.digest.clone());
    let source = path.clone();
    let pkg = tokio::task::spawn_blocking(move || ipa::unpack(&source, expected.as_deref()))
        .await
        .map_err(|_| IPA)?
        .map_err(|_| {
            if prior.is_some() {
                "Исходный IPA перемещён или изменился. Выберите его заново."
            } else {
                IPA
            }
        })?;
    if prior.is_some_and(|job| job.id != pkg.id) {
        return Err(inventory::DIFFERENT.into());
    }
    if let Some(app) = &installed
        && (app.version != pkg.version || app.build != pkg.build)
    {
        return Err(inventory::CHANGED.into());
    }
    let stored = prior.and_then(|j| j.session.as_ref());
    let was_auto = stored.is_some();
    let saved = match batch.as_deref() {
        Some(cache) => cache.select(stored),
        None => stored.cloned(),
    };
    let email = saved
        .as_ref()
        .map(|s| s.0.clone())
        .or(req.email)
        .ok_or(LOGIN)?
        .trim()
        .to_lowercase();
    if email.is_empty() {
        return Err(LOGIN.into());
    }
    status("Запуск локального Anisette…");
    #[cfg(windows)]
    let (_worker, url) = local_helper(req.interactive.then_some(state)).await?;
    #[cfg(windows)]
    let provider = || local_provider(&url, Vault(state.vault.0.join("adi-macos")));
    #[cfg(target_os = "macos")]
    let provider = || -> ResultUi<_> { Ok(anisette::Native) };
    let mut account = connect_account(state, &email, provider()?).await?;
    let used_saved = saved.is_some();
    let mut reauthed = false;
    let mut session = if let Some((_, token, adsid)) = saved {
        DeveloperSession::new(
            token,
            adsid,
            account.grandslam_client,
            account.anisette_generator,
        )
    } else {
        let pass = password.ok_or(LOGIN)?;
        let session = authenticate(state, &mut account, &pass).await?;
        drop(pass);
        session
    };
    status("Проверка команды Apple Developer…");
    let teams = match timeout(Duration::from_secs(60), session.list_teams()).await {
        Ok(Ok(teams)) => teams,
        Ok(Err(e)) if used_saved && req.interactive && diagnosis::session_expired(&e) => {
            let (send, recv) = oneshot::channel();
            state
                .events
                .send(Event::Reauth(email.clone(), send))
                .map_err(|_| diagnosis::sign_error(&e, TEAM))?;
            let Some(pass) = timeout(Duration::from_secs(150), recv)
                .await
                .ok()
                .and_then(Result::ok)
                .flatten()
            else {
                return Err(diagnosis::sign_error(&e, TEAM));
            };
            let mut fresh = connect_account(state, &email, provider()?).await?;
            session = authenticate(state, &mut fresh, &pass).await?;
            drop(pass);
            reauthed = true;
            status("Проверка команды Apple Developer…");
            timeout(Duration::from_secs(60), session.list_teams())
                .await
                .map_err(|_| TEAM)?
                .map_err(|e| diagnosis::sign_error(&e, TEAM))?
        }
        Ok(Err(e)) => return Err(diagnosis::sign_error(&e, TEAM)),
        Err(_) => return Err(TEAM.into()),
    };
    let token = || (email.clone(), session.token.clone(), session.adsid.clone());
    if (!used_saved || reauthed)
        && let Some(cache) = batch
    {
        cache.remember(!was_auto, token());
    }
    let keep = req.auto.unwrap_or(was_auto).then(token);
    let team = select_team(teams, installed.as_ref().map(|app| app.id.as_str()))?;
    let signed_id = format!("{}.{}", pkg.id, team.team_id);
    if installed.as_ref().is_some_and(|app| app.id != signed_id) {
        return Err(inventory::DIFFERENT.into());
    }
    if let (Some(job), Some(app)) = (prior, &installed)
        && !pkg.has_extensions
        && app.build.is_some()
    {
        status("Обновление профиля без переустановки…");
        if let Some(end) = profile::renew(&mut session, &team, job, app).await? {
            let record = jobs
                .iter_mut()
                .find(|j| j.matches(&d.udid, &pkg.id))
                .ok_or(inventory::DIFFERENT)?;
            record.expires = Some(end);
            record.signed_id = Some(signed_id);
            record.version = pkg.version.or(pkg.build);
            record.session = keep;
            state
                .save(&jobs)
                .map_err(|_| "Профиль обновлён, но новый срок не сохранён.")?;
            return Ok(pkg.name);
        }
    }
    status("Регистрация устройства у Apple…");
    session
        .ensure_device_registered(&team, &d.name, &d.udid, None)
        .await
        .map_err(|e| {
            diagnosis::sign_error(
                &e,
                "S02 · Apple не зарегистрировала устройство. Проверьте лимиты аккаунта.",
            )
        })?;
    status("Подпись на этом компьютере…");
    let mut signer = SideloaderBuilder::<MaxCertsCallbackBox, ExtensionsBehaviorCallbackBox>::new(
        session, email,
    )
    .machine_name("MyLoader".into())
    .storage(Box::new(state.vault.clone()))
    .extensions_behavior(ExtensionsBehaviorSelection::Fixed(
        ExtensionsBehavior::ReuseMain,
    ))
    .max_certs_behavior(MaxCertsBehavior::Error)
    .build();
    let signed_app = signer
        .sign_app(
            pkg.path,
            Some(team),
            None::<fn(f32) -> std::future::Ready<()>>,
            None,
            Some(&d.udid),
        )
        .await;
    let (signed, special) = signed_app.map_err(|e| {
        diagnosis::sign_error(
            &e,
            "S00 · Не удалось подписать IPA. Проверьте лимит App ID, сертификаты и расширения. Автоотзыв выключен.",
        )
    })?;
    if special.is_some() {
        return Err(IPA.into());
    }
    let expires = std::fs::read(signed.join("embedded.mobileprovision"))
        .ok()
        .and_then(|bytes| apple_codesign_quick::ProvisioningProfile::parse(&bytes).ok())
        .and_then(|profile| profile::expiry(profile.plist()));
    if let Some(job) = prior {
        profile::extended(
            expires,
            job.expires,
            chrono::Utc::now().timestamp().max(0) as u64,
        )?;
    }
    let version = pkg.version.or(pkg.build);
    // Signing can outlast the Wi-Fi connection. Re-resolve the exact phone before transfer.
    let (provider, _, _) = devices::phone(&req.device).await?;
    if let (Some(job), Some(app)) = (prior, installed) {
        app.recheck(&provider, job).await?;
    }
    status("Передача на iPhone…");
    // Limit stalls without imposing a size-dependent deadline on a slow Wi-Fi transfer.
    let activity = tokio::sync::Notify::new();
    let progress = |p| {
        activity.notify_one();
        status(&format!("Установка на iPhone · {p}%"));
    };
    let transfer = isideload::sideload::install::install_app(&provider, &signed, progress);
    tokio::pin!(transfer);
    loop {
        tokio::select! {
            result = &mut transfer => break result.map_err(|e| diagnosis::install_error(&e))?,
            _ = activity.notified() => continue,
            _ = tokio::time::sleep(Duration::from_secs(300)) =>
                return Err("I06 · Связь с iPhone прервалась во время установки.".into()),
        }
    }
    remove_job(&mut jobs, &d.udid, &pkg.id);
    jobs.push(Job {
        name: pkg.name.clone(),
        id: pkg.id,
        path,
        digest: pkg.digest,
        device: d.udid,
        expires,
        session: keep,
        signed_id: Some(signed_id),
        version,
        missing: false,
    });
    state
        .save(&jobs)
        .map_err(|_| "Установлено, но запись для продления не сохранилась.")?;
    Ok(pkg.name)
}
fn main() {
    // SAFETY: Startup runs before any worker threads or network clients.
    unsafe { std::env::set_var("NO_PROXY", "127.0.0.1,localhost,::1") }
    if start().is_err() {
        desktop::startup_error();
    }
}

fn start() -> Result<(), Box<dyn std::error::Error>> {
    let hidden = std::env::args_os().any(|arg| arg == "--tray");
    let (events, rx) = mpsc::unbounded_channel();
    if !desktop::first_instance(hidden, events.clone())? {
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let _entered = runtime.enter();
    let state = Arc::new(App {
        vault: Vault(desktop::local_data()?.join(ID).join("vault")),
        lock: Mutex::new(()),
        events,
    });
    ui::launch(state, rx, hidden);
    Ok(())
}
