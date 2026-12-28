use crate::{
    Job, ResultUi, devices, diagnosis,
    inventory::{self, Installed},
};
use apple_codesign_quick::ProvisioningProfile;
use idevice::{IdeviceError, IdeviceService, misagent::MisagentClient, provider::UsbmuxdProvider};
use isideload::dev::{
    app_ids::AppIdsApi, developer_session::DeveloperSession, teams::DeveloperTeam,
};
use plist::{Dictionary, Value};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::timeout;
use x509_cert::{
    Certificate,
    der::{Decode, oid::db::rfc4519::COMMON_NAME},
};

const UNCERTAIN: &str =
    "P01 · Не удалось подтвердить обновление профиля. Проверьте подключение и повторите продление.";
const INVALID: &str = "P02 · Профиль Apple не соответствует приложению или устройству.";
const DOWNLOAD: &str = "P03 · Не удалось получить профиль у Apple.";
const CHANGED: &str = "P04 · Профиль на iPhone изменился. Продление остановлено.";
const WAIT: Duration = Duration::from_secs(15);

pub fn expiry(info: &Dictionary) -> Option<u64> {
    let date: SystemTime = info.get("ExpirationDate")?.as_date()?.into();
    Some(date.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

pub fn extended(end: Option<u64>, previous: Option<u64>, now: u64) -> ResultUi<u64> {
    end.filter(|&t| t > previous.unwrap_or_default().max(now))
        .ok_or(crate::NOT_EXTENDED)
}

pub fn matches_app(rights: &Dictionary, team: &str, id: &str) -> bool {
    rights
        .get("application-identifier")
        .and_then(Value::as_string)
        == Some(format!("{team}.{id}").as_str())
        && rights
            .get("com.apple.developer.team-identifier")
            .and_then(Value::as_string)
            == Some(team)
}

fn matches(info: &Dictionary, team: &str, id: &str, device: &str) -> bool {
    let Some(rights) = info.get("Entitlements").and_then(Value::as_dictionary) else {
        return false;
    };
    info.get("TeamIdentifier")
        .and_then(Value::as_array)
        .is_some_and(|ids| ids.len() == 1 && ids[0].as_string() == Some(team))
        && matches_app(rights, team, id)
        && info
            .get("ProvisionedDevices")
            .and_then(Value::as_array)
            .is_some_and(|devices| {
                devices.iter().any(|d| {
                    d.as_string()
                        .is_some_and(|s| s.eq_ignore_ascii_case(device))
                })
            })
}

// Several certificates can have the same common name. Every possible original
// signer must still be authorized, byte for byte, for the new profile's lifetime.
fn compatible(old: &Dictionary, new: &Dictionary, signer: &str, now: u64, end: u64) -> bool {
    let Some(before) = old.get("DeveloperCertificates").and_then(Value::as_array) else {
        return false;
    };
    let Some(after) = new.get("DeveloperCertificates").and_then(Value::as_array) else {
        return false;
    };
    if old.get("Entitlements") != new.get("Entitlements") {
        return false;
    }
    let mut found = false;
    for data in before {
        let Some(cert) = data.as_data().and_then(|b| Certificate::from_der(b).ok()) else {
            return false;
        };
        let cert = cert.tbs_certificate;
        if cert
            .subject
            .0
            .iter()
            .flat_map(|rdn| rdn.0.iter())
            .any(|attr| attr.oid == COMMON_NAME && attr.value.value() == signer.as_bytes())
        {
            if !after.contains(data)
                || cert.validity.not_before.to_unix_duration().as_secs() > now
                || cert.validity.not_after.to_unix_duration().as_secs() < end
            {
                return false;
            }
            found = true;
        }
    }
    found
}

async fn profiles(provider: &UsbmuxdProvider) -> ResultUi<Vec<Vec<u8>>> {
    let result = timeout(WAIT, async {
        let mut client = MisagentClient::connect(provider).await?;
        if client.idevice.udid() != Some(provider.udid.as_str()) {
            return Err(IdeviceError::UnexpectedResponse(
                "profile service device changed".into(),
            ));
        }
        client.copy_all().await
    })
    .await;
    match result {
        Ok(Ok(list)) => Ok(list),
        // A missing service can use the normal installation path. Never downgrade TLS.
        Ok(Err(IdeviceError::UnknownErrorType(s))) if s == "InvalidService" => Ok(vec![]),
        Ok(Err(IdeviceError::UnexpectedResponse(s))) if s == "Wi-Fi service requires TLS" => {
            Ok(vec![])
        }
        _ => Err(inventory::UNAVAILABLE),
    }
}

// An interrupted write may have succeeded. Never reinstall on an ambiguous reply.
async fn submit(client: &mut MisagentClient, data: &[u8]) -> ResultUi<bool> {
    match timeout(WAIT, client.install(data.to_vec())).await {
        Ok(Ok(())) => Ok(true),
        Ok(Err(IdeviceError::MisagentFailure)) => Ok(false),
        _ => Err(UNCERTAIN),
    }
}

fn current(
    list: Vec<Vec<u8>>,
    team: &str,
    id: &str,
    device: &str,
    previous: u64,
) -> ResultUi<Option<(Vec<u8>, ProvisioningProfile)>> {
    let mut old = None;
    for data in list {
        let Ok(profile) = ProvisioningProfile::parse(&data) else {
            continue;
        };
        if !matches(profile.plist(), team, id, device) {
            continue;
        }
        let end = expiry(profile.plist()).ok_or(INVALID)?;
        if end > previous {
            return Err(CHANGED);
        }
        if end == previous {
            if old.is_some() {
                return Err(CHANGED);
            }
            old = Some((data, profile));
        }
    }
    Ok(old)
}

// None means normal signing is required. Only the profile fetched from Apple's
// authenticated developer session is sent to the phone.
pub async fn renew(
    session: &mut DeveloperSession,
    team: &DeveloperTeam,
    job: &Job,
    installed: &Installed,
) -> Result<Option<u64>, String> {
    let (Some(signer), Some(previous)) = (&installed.signer, job.expires) else {
        return Ok(None);
    };
    let (provider, _, _) = devices::phone(&job.device).await?;
    let find = |list| current(list, &team.team_id, &installed.id, &job.device, previous);
    let Some((original, old)) = find(profiles(&provider).await?)? else {
        return Ok(None);
    };
    let failure = |e| diagnosis::sign_error(&e, DOWNLOAD);
    let ids = timeout(Duration::from_secs(60), session.list_app_ids(team, None))
        .await
        .map_err(|_| DOWNLOAD)?
        .map_err(failure)?;
    let Some(id) = ids
        .app_ids
        .iter()
        .find(|app| app.identifier == installed.id)
    else {
        return Ok(None);
    };
    let response = timeout(
        Duration::from_secs(60),
        session.download_team_provisioning_profile(team, id, None),
    )
    .await
    .map_err(|_| DOWNLOAD)?
    .map_err(failure)?;
    let data = response.encoded_profile.as_ref();
    let new = ProvisioningProfile::parse(data).map_err(|_| INVALID)?;
    if response.app_id_id != id.app_id_id
        || !matches(new.plist(), &team.team_id, &installed.id, &job.device)
    {
        return Err(INVALID.into());
    }
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    let end = extended(expiry(new.plist()), job.expires, now)?;
    if !compatible(old.plist(), new.plist(), signer, now, end) {
        return Ok(None);
    }

    let (provider, _, _) = devices::phone(&job.device).await?;
    installed.recheck(&provider, job).await?;
    if find(profiles(&provider).await?)?.is_none_or(|(bytes, _)| bytes != original) {
        return Err(CHANGED.into());
    }
    let mut client = timeout(WAIT, MisagentClient::connect(&provider))
        .await
        .ok()
        .and_then(Result::ok)
        .ok_or(inventory::UNAVAILABLE)?;
    if client.idevice.udid() != Some(job.device.as_str()) {
        return Err(inventory::UNAVAILABLE.into());
    }
    // A lost reply can still be resolved by reading the exact profile back.
    if submit(&mut client, data).await == Ok(false) {
        return Ok(None);
    }
    drop(client);
    let (provider, _, _) = devices::phone(&job.device).await.map_err(|_| UNCERTAIN)?;
    let saved = profiles(&provider).await.map_err(|_| UNCERTAIN)?;
    if !saved.iter().any(|p| p == data) {
        return Err(UNCERTAIN.into());
    }
    installed.recheck(&provider, job).await?;
    Ok(Some(end))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn profile() -> Dictionary {
        plist::from_value(
            &plist::to_value(&serde_json::json!({
                "TeamIdentifier": ["TEAM"],
                "ProvisionedDevices": ["abc-123"],
                "Entitlements": {
                    "application-identifier": "TEAM.demo.TEAM",
                    "com.apple.developer.team-identifier": "TEAM"
                }
            }))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn renewal_needs_a_later_unexpired_date() {
        for end in [None, Some(99), Some(100)] {
            assert_eq!(extended(end, Some(100), 80), Err(crate::NOT_EXTENDED));
            assert_eq!(extended(end, Some(80), 100), Err(crate::NOT_EXTENDED));
        }
        assert_eq!(extended(Some(101), Some(100), 80), Ok(101));
    }

    #[test]
    fn profiles_are_specific_to_team_signed_app_and_phone() {
        let info = profile();
        assert!(matches(&info, "TEAM", "demo.TEAM", "ABC-123"));
        assert!(!matches(&info, "TEAM", "demo.TEAM", "other"));
        assert!(!matches(&info, "TEAM", "demo", "abc-123"));
        assert!(!matches(&info, "OTHER", "demo.TEAM", "abc-123"));
    }

    #[test]
    fn same_name_does_not_make_two_certificates_interchangeable() {
        let cert = || {
            Value::Data(
                rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
                    .unwrap()
                    .cert
                    .der()
                    .to_vec(),
            )
        };
        let mut old = profile();
        let first = cert();
        old.insert(
            "DeveloperCertificates".into(),
            Value::Array(vec![first.clone(), cert()]),
        );
        let check = |new| {
            compatible(
                &old,
                new,
                "rcgen self signed cert",
                1_800_000_000,
                1_800_604_800,
            )
        };
        assert!(check(&old));
        assert!(!compatible(
            &old,
            &old,
            "someone else",
            1_800_000_000,
            1_800_604_800
        ));
        assert!(!compatible(
            &old,
            &old,
            "rcgen self signed cert",
            1_800_000_000,
            u64::MAX
        ));
        let mut new = old.clone();
        new.remove("Entitlements");
        assert!(!check(&new));
        let mut new = old.clone();
        new.insert("DeveloperCertificates".into(), Value::Array(vec![first]));
        assert!(!check(&new));
    }

    #[tokio::test]
    async fn failed_profile_lookup_is_not_an_empty_list() {
        let (socket, mut phone) = tokio::io::duplex(2048);
        let mut client = MisagentClient::new(idevice::Idevice::new(Box::new(socket), "test"));
        let mut bytes = vec![];
        let response = serde_json::json!({"Status": -1, "Payload": []});
        plist::to_writer_xml(&mut bytes, &response).unwrap();
        phone.write_u32(bytes.len() as u32).await.unwrap();
        phone.write_all(&bytes).await.unwrap();
        assert!(matches!(
            client.copy_all().await,
            Err(IdeviceError::MisagentFailure)
        ));
    }

    #[tokio::test]
    async fn only_an_explicit_profile_rejection_allows_reinstall() {
        for (code, expected) in [
            (Some(0), Ok(true)),
            (Some(-1), Ok(false)),
            (Some(7), Ok(false)),
            (None, Err(UNCERTAIN)),
        ] {
            let (socket, mut phone) = tokio::io::duplex(2048);
            let mut client = MisagentClient::new(idevice::Idevice::new(Box::new(socket), "test"));
            let reply = async move {
                let mut packet = vec![0; phone.read_u32().await.unwrap() as usize];
                phone.read_exact(&mut packet).await.unwrap();
                let request: Dictionary = plist::from_bytes(&packet).unwrap();
                assert_eq!(request["MessageType"].as_string(), Some("Install"));
                assert_eq!(request["ProfileType"].as_string(), Some("Provisioning"));
                assert_eq!(request["Profile"].as_data(), Some(b"fixture".as_slice()));
                if let Some(code) = code {
                    let mut response = Dictionary::new();
                    response.insert("Status".into(), code.into());
                    let mut bytes = vec![];
                    plist::to_writer_xml(&mut bytes, &response).unwrap();
                    phone.write_u32(bytes.len() as u32).await.unwrap();
                    phone.write_all(&bytes).await.unwrap();
                }
            };
            let (outcome, ()) = tokio::join!(submit(&mut client, b"fixture"), reply);
            assert_eq!(outcome, expected);
        }
    }
}
