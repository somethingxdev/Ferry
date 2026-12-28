use crate::{App, Job, ResultUi, devices::phone};
use idevice::{
    IdeviceService, installation_proxy::InstallationProxyClient, provider::UsbmuxdProvider,
};
use std::{collections::HashMap, time::Duration};
use tokio::time::timeout;

pub const UNAVAILABLE: &str =
    "Не удалось проверить приложения на iPhone. Разблокируйте его и обновите список.";
pub const ABSENT: &str = "Приложение не найдено на iPhone. Продление отменено.";
pub const DIFFERENT: &str =
    "Не удалось подтвердить подпись приложения. Проверьте Apple ID и исходный IPA.";
pub const CHANGED: &str =
    "Версия приложения на iPhone изменилась. Выберите актуальный IPA и установите его вручную.";

pub struct Row {
    pub name: String,
    pub id: String,
    pub device: String,
    pub expires: Option<u64>,
    pub auto: bool,
    pub installed: Option<bool>,
    pub version: Option<String>,
}

type Apps = HashMap<String, plist::Value>;

impl Row {
    pub fn can_renew(&self, job: &Job) -> bool {
        self.installed == Some(true) && job.matches(&self.device, &self.id)
    }
}

async fn lookup(provider: &UsbmuxdProvider, ids: Option<Vec<String>>) -> ResultUi<Apps> {
    timeout(Duration::from_secs(10), async {
        let mut client = InstallationProxyClient::connect(provider).await?;
        client.get_apps(Some("User"), ids).await
    })
    .await
    .map_err(|_| UNAVAILABLE)?
    .map_err(|_| UNAVAILABLE)
}

// Before 0.4 Ferry stored only the original ID. isideload appends ".TEAMID".
fn resolve<'a>(job: &Job, apps: &'a Apps) -> ResultUi<Option<&'a str>> {
    let id = if let Some(id) = &job.signed_id {
        id
    } else {
        let mut candidates = apps.keys().filter(|key| {
            key.rsplit_once('.').is_some_and(|(base, team)| {
                base == job.id
                    && team.len() == 10
                    && team
                        .bytes()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            })
        });
        let Some(id) = candidates.next() else {
            return Ok(None);
        };
        if candidates.next().is_some() {
            return Err(DIFFERENT);
        }
        id
    };
    let Some((key, value)) = apps.get_key_value(id) else {
        return Ok(None);
    };
    let info = value.as_dictionary().ok_or(UNAVAILABLE)?;
    if info.get("IsPlaceholder").and_then(plist::Value::as_boolean) == Some(true) {
        return Ok(None);
    }
    if info
        .get("CFBundleIdentifier")
        .and_then(plist::Value::as_string)
        != Some(key.as_str())
    {
        return Err(UNAVAILABLE);
    }
    Ok(Some(key))
}

#[derive(PartialEq)]
pub struct Installed {
    pub id: String,
    pub signer: Option<String>,
    pub version: Option<String>,
    pub build: Option<String>,
    path: Option<String>,
}

impl Installed {
    fn from_info(id: &str, info: &plist::Dictionary) -> ResultUi<Self> {
        let (version, build) = crate::ipa::versions(info);
        if version.is_none() && build.is_none() {
            return Err(UNAVAILABLE);
        }
        let mut signer = None;
        if let Some(rights) = info
            .get("Entitlements")
            .and_then(plist::Value::as_dictionary)
        {
            let team = id.rsplit_once('.').ok_or(DIFFERENT)?.1;
            if !crate::profile::matches_app(rights, team, id) {
                return Err(DIFFERENT);
            }
            if info
                .get("ProfileValidated")
                .and_then(plist::Value::as_boolean)
                == Some(true)
            {
                signer = info
                    .get("SignerIdentity")
                    .and_then(plist::Value::as_string)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
        }
        Ok(Self {
            id: id.into(),
            signer,
            version,
            build,
            path: info
                .get("Path")
                .and_then(plist::Value::as_string)
                .map(str::to_owned),
        })
    }

    pub async fn recheck(&self, provider: &UsbmuxdProvider, job: &Job) -> ResultUi<()> {
        if self != &verify(provider, job).await? {
            return Err(CHANGED);
        }
        Ok(())
    }
}

pub async fn verify(provider: &UsbmuxdProvider, job: &Job) -> ResultUi<Installed> {
    let apps = lookup(provider, job.signed_id.clone().map(|id| vec![id])).await?;
    let id = resolve(job, &apps)?.ok_or(ABSENT)?;
    Installed::from_info(id, apps[id].as_dictionary().ok_or(UNAVAILABLE)?)
}

fn update(job: &mut Job, apps: &Apps) -> ResultUi<bool> {
    let Some(id) = resolve(job, apps)? else {
        let changed = !job.missing;
        job.missing = true;
        return Ok(changed);
    };
    let info = apps[id].as_dictionary().ok_or(UNAVAILABLE)?;
    let (version, build) = crate::ipa::versions(info);
    let version = version.or(build);
    let changed =
        job.missing || job.signed_id.is_none() || (version.is_some() && version != job.version);
    job.missing = false;
    job.signed_id = Some(id.to_owned());
    if let Some(version) = version {
        job.version = Some(version);
    }
    Ok(changed)
}

pub async fn rows(state: &App, device: &str) -> ResultUi<Vec<Row>> {
    let selected: Vec<_> = state
        .jobs()?
        .into_iter()
        .filter(|job| job.device == device)
        .map(|job| (job.id, job.signed_id, job.digest, job.expires))
        .collect();
    if selected.is_empty() {
        return Ok(vec![]);
    }
    let ids = selected
        .iter()
        .map(|(_, id, ..)| id.clone())
        .collect::<Option<Vec<_>>>();
    let snapshot = timeout(Duration::from_secs(16), async {
        let (provider, _, _) = phone(device).await.ok()?;
        lookup(&provider, ids).await.ok()
    })
    .await
    .ok()
    .flatten();
    // Read again after the device lookup so a concurrent install or deletion wins.
    let guard = state.lock.try_lock().ok();
    let mut jobs = state.jobs()?;
    let mut rows = Vec::new();
    let mut changed = false;
    for j in jobs.iter_mut().filter(|j| j.device == device) {
        let installed = snapshot.as_ref().and_then(|apps| {
            if !selected.iter().any(|(id, signed, digest, expires)| {
                *id == j.id
                    && *signed == j.signed_id
                    && *digest == j.digest
                    && *expires == j.expires
            }) {
                return None;
            }
            changed |= update(j, apps).ok()?;
            Some(!j.missing)
        });
        rows.push(Row {
            name: j.name.clone(),
            id: j.id.clone(),
            device: j.device.clone(),
            expires: j.expires,
            auto: j.session.is_some(),
            installed,
            version: j.version.clone(),
        });
    }
    if changed && guard.is_some() {
        state.save(&jobs)?;
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_different_build_or_reinstall_invalidates_the_snapshot() {
        let id = "demo.TEAM";
        let mut info = plist::Dictionary::new();
        info.insert("CFBundleVersion".into(), "1".into());
        info.insert("Path".into(), "first".into());
        let initial = Installed::from_info(id, &info).unwrap();
        info.insert("Path".into(), "second".into());
        assert!(initial != Installed::from_info(id, &info).unwrap());
        info.insert("Path".into(), "first".into());
        info.insert("CFBundleVersion".into(), "2".into());
        assert!(initial != Installed::from_info(id, &info).unwrap());
        info.insert("Entitlements".into(), plist::Dictionary::new().into());
        assert!(matches!(Installed::from_info(id, &info), Err(DIFFERENT)));
    }

    #[test]
    fn legacy_ids_require_a_unique_team_and_never_switch_after_sync() {
        let mut job: Job = serde_json::from_str(r#"{"device":"a","id":"org.app","path":"app.ipa","name":"App","digest":"test","expires":null,"session":null}"#).unwrap();
        let app = |id: &str| {
            let mut info = plist::Dictionary::new();
            info.insert("CFBundleIdentifier".into(), id.into());
            info.insert("CFBundleShortVersionString".into(), "2.3".into());
            (id.to_owned(), plist::Value::Dictionary(info))
        };
        let mut apps = Apps::from([
            app("org.app"),
            app("org.app.ABC1234567"),
            app("org.app.ABC1234568"),
        ]);
        assert_eq!(update(&mut job, &apps), Err(DIFFERENT));
        assert!(!job.missing);
        apps.remove("org.app.ABC1234568");
        assert_eq!(update(&mut job, &apps), Ok(true));
        assert_eq!(job.version.as_deref(), Some("2.3"));
        assert_eq!(update(&mut job, &apps), Ok(false));
        let other = Apps::from([app("org.app.ABC1234568")]);
        assert_eq!(update(&mut job, &other), Ok(true));
        assert!(job.missing);
        assert_eq!(update(&mut job, &apps), Ok(true));
        assert!(!job.missing);
    }
}
