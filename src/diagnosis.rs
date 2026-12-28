use rootcause::prelude::*;

pub(super) fn token_error(error: &Report) -> String {
    for err in error.iter_downcast_context::<isideload::SideloadError>() {
        if let isideload::SideloadError::AuthWithMessage(code, _) = err {
            return match code {
                -80046 => "T03 · Apple отклонила запрос токена Xcode (-80046). Не повторяйте вход подряд.".into(),
                -22411 => "T03 · Apple отклонила запрос токена (-22411). Проверьте уведомления на account.apple.com.".into(),
                _ => format!("T03 · Apple отклонила запрос токена (код {code})."),
            };
        }
    }
    if let Some(status) = error
        .iter_downcast_context::<reqwest::Error>()
        .find_map(reqwest::Error::status)
    {
        return format!(
            "T04 · При запросе токена получен HTTP {}. Не повторяйте вход сейчас.",
            status.as_u16()
        );
    }
    for frame in error.iter_reports() {
        let label = frame.format_current_context().to_string();
        if let Some(code) = label
            .strip_prefix("App token request failed with status code ")
            .and_then(|s| s.parse::<i64>().ok())
        {
            return format!("T05 · Apple вернула статус токена {code}.");
        }
        let message = match label.as_str() {
            "SPD data not available, cannot get app token" | "Failed to get app token" => {
                "T07 · Данных сессии Apple недостаточно для запроса токена."
            }
            "Failed to get encrypted token" => {
                "T08 · В ответе Apple отсутствует зашифрованный токен."
            }
            "Failed to decrypt app token" => "T09 · Не удалось расшифровать токен Apple.",
            "Failed to parse decrypted app token plist" => {
                "T10 · Не удалось прочитать формат токена Apple."
            }
            "Failed to get status code from app token"
            | "Failed to get token dictionary from app token"
            | "Failed to get app token string"
            | "Failed to get app token duration"
            | "Failed to get app token expiry" => {
                "T11 · В токене Apple отсутствуют обязательные поля."
            }
            "SPD not available, cannot get adsid" | "Plist missing string for key 'adsid'" => {
                "T12 · В сессии Apple отсутствует идентификатор аккаунта."
            }
            _ => continue,
        };
        return message.into();
    }
    reason(
        error,
        "T06 · Не удалось создать сессию разработчика после входа.",
    )
    .into()
}

pub(super) fn session_expired(error: &Report) -> bool {
    error
        .iter_downcast_context::<isideload::SideloadError>()
        .any(|err| matches!(err, isideload::SideloadError::DeveloperError(1100, _)))
}

pub(super) fn sign_error(error: &Report, fallback: &'static str) -> String {
    for err in error.iter_downcast_context::<isideload::SideloadError>() {
        match err {
            isideload::SideloadError::DeveloperError(code, _) => {
                return match code {
                    7460 => {
                        "S05 · Достигнут лимит сертификатов Apple (код 7460). Автоотзыв выключен."
                            .into()
                    }
                    7450 | 9401 => {
                        format!("S06 · Достигнут лимит App ID в аккаунте Apple (код {code}).")
                    }
                    1100 => "S07 · Сессия разработчика истекла (код 1100). Войдите заново.".into(),
                    35 => "S08 · Достигнут лимит устройств в аккаунте Apple (код 35).".into(),
                    _ => format!("S03 · Apple вернула ошибку разработчика (код {code})."),
                };
            }
            isideload::SideloadError::InvalidBundle(_) => {
                return "S04 · Повреждённая или неподдерживаемая структура IPA.".into();
            }
            _ => {}
        }
    }
    reason(error, fallback).into()
}

pub(super) fn install_error(error: &Report) -> String {
    let detail = error
        .iter_reports()
        .map(|r| r.format_current_context().to_string().to_lowercase())
        .collect::<Vec<_>>()
        .join("\n");
    if [
        "connection reset",
        "connection refused",
        "device refused connection",
        "disconnect",
        "broken pipe",
        "timed out",
        "connection aborted",
        "unexpected eof",
        "os error 10054",
        "os error 10053",
        "os error 10060",
        "early eof",
    ]
    .iter()
    .any(|s| detail.contains(s))
    {
        return "I06 · Связь с iPhone прервалась во время установки.".into();
    }
    for (needle, label) in [
        (
            "maximum",
            "I01 · На iPhone достигнут лимит бесплатных приложений.",
        ),
        (
            "free app",
            "I01 · На iPhone достигнут лимит бесплатных приложений.",
        ),
        ("no space", "I02 · На iPhone недостаточно свободного места."),
        (
            "insufficient",
            "I02 · На iPhone недостаточно свободного места.",
        ),
        (
            "os version",
            "I03 · Приложение требует более новую версию iOS.",
        ),
        (
            "minimumosversion",
            "I03 · Приложение требует более новую версию iOS.",
        ),
        (
            "verification",
            "I04 · iPhone отклонил подпись или профиль приложения.",
        ),
        (
            "signature",
            "I04 · iPhone отклонил подпись или профиль приложения.",
        ),
        (
            "entitlement",
            "I04 · iPhone отклонил подпись или профиль приложения.",
        ),
        (
            "locked",
            "I05 · Разблокируйте iPhone и подтвердите доверие этому компьютеру.",
        ),
        (
            "passcode",
            "I05 · Разблокируйте iPhone и подтвердите доверие этому компьютеру.",
        ),
    ] {
        if detail.contains(needle) {
            return label.into();
        }
    }
    "I00 · iPhone не подтвердил установку. Проверьте подключение, свободное место и лимит приложений."
        .into()
}

// Only known labels and typed Apple errors may leave the backend.
pub fn reason(error: &Report, fallback: &'static str) -> &'static str {
    for err in error.iter_downcast_context::<isideload::SideloadError>() {
        match err {
            isideload::SideloadError::AuthWithMessage(-80045, _) => {
                return "L04 · Apple отклонила данные Anisette (-80045). Не повторяйте вход.";
            }
            isideload::SideloadError::AuthWithMessage(-20970, _) => {
                return "L05 · Apple отклонила запрос входа (-20970).";
            }
            isideload::SideloadError::AuthWithMessage(-29004, _) => {
                return "L06 · Apple не приняла параметры среды входа (-29004).";
            }
            _ => {}
        }
    }
    let detail = error
        .iter_reports()
        .map(|r| r.format_current_context().to_string().to_lowercase())
        .collect::<Vec<_>>()
        .join("\n");
    #[cfg(target_os = "macos")]
    if detail.contains("aoskit") {
        return crate::LOCAL;
    }
    for http in error.iter_downcast_context::<reqwest::Error>() {
        #[cfg(test)]
        println!("HTTP status={:?}", http.status());
        if http.is_timeout() {
            return "N03 · Сервис не ответил вовремя. Проверьте сеть.";
        }
        if detail.contains("end provisioning request") {
            return match http.status().map(|s| s.as_u16()) {
                Some(401) => {
                    "A03 · Apple отклонила подготовку Anisette (HTTP 401). Пароль не проверялся."
                }
                Some(503) => {
                    "A03 · Apple вернула HTTP 503 во время подготовки Anisette. Пароль не проверялся."
                }
                Some(403) => {
                    "A03 · Apple отклонила подготовку Anisette (HTTP 403). Пароль не проверялся."
                }
                _ => "A03 · Ошибка завершения подготовки Anisette. Пароль не проверялся.",
            };
        }
    }
    for (needle, label) in [
        (
            "resync",
            "A10 · Apple запросила повторную синхронизацию Anisette. Она пока не поддерживается.",
        ),
        (
            "certificate",
            "N01 · Ошибка сертификата TLS. Проверьте дату и время системы, VPN и сетевые фильтры.",
        ),
        (
            "dns",
            "N02 · Не удалось определить адрес сервиса. Проверьте DNS и сеть.",
        ),
        (
            "timed out",
            "N03 · Сервис не ответил вовремя. Проверьте сеть.",
        ),
        (
            "503 service",
            "N04 · Сервис Apple вернул HTTP 503. Не повторяйте вход сейчас.",
        ),
        (
            "failed to parse grandslam",
            "N08 · Неожиданный формат ответа Apple.",
        ),
        (
            "missing 'response'",
            "N09 · Ответ Apple не содержит ожидаемых данных.",
        ),
        (
            "failed to send grandslam",
            "N10 · Не удалось отправить запрос Apple.",
        ),
        (
            "received error response",
            "N11 · Сервер Apple вернул ошибку HTTP.",
        ),
        (
            "429 too many",
            "N05 · Apple ограничила частоту запросов. Не повторяйте вход сейчас.",
        ),
        (
            "failed to fetch url bag",
            "N06 · Не удалось связаться с gsa.apple.com. Пароль ещё не проверялся.",
        ),
        (
            "url bag",
            "N07 · Не удалось прочитать список сервисов Apple. Пароль ещё не проверялся.",
        ),
        (
            "failed to connect to provisioning socket",
            "A01 · Нет связи с локальным процессом Anisette.",
        ),
        (
            "start provisioning request",
            "A02 · Сбой начального запроса Anisette к Apple.",
        ),
        (
            "end provisioning request",
            "A03 · Apple не завершила подготовку Anisette.",
        ),
        (
            "missing spim",
            "A04 · Apple не вернула начальные данные Anisette.",
        ),
        (
            "missing ptm",
            "A05 · Apple не вернула данные подтверждения Anisette.",
        ),
        (
            "missing tk",
            "A06 · Apple не вернула данные завершения Anisette.",
        ),
        (
            "socket closed",
            "A07 · Локальный Anisette прервал подготовку данных.",
        ),
        (
            "failed to provision",
            "A08 · Не удалось подготовить локальный Anisette.",
        ),
        (
            "anisette data",
            "A09 · Не удалось получить локальные заголовки Anisette.",
        ),
        (
            "trusted device 2fa",
            "F01 · Не удалось подтвердить вход через доверенное устройство.",
        ),
        ("sms 2fa", "F02 · Сбой подтверждения входа по SMS."),
        ("initial login", "L01 · Apple не начала авторизацию."),
        ("proof login", "L02 · Apple не подтвердила данные входа."),
    ] {
        if detail.contains(needle) {
            return label;
        }
    }
    fallback
}
#[test]
fn token_errors_distinguish_rejection_from_incomplete_response() {
    let e = report!(isideload::SideloadError::AuthWithMessage(
        -22411,
        "private".into()
    ))
    .context("GrandSlam error during app token request")
    .context("Failed to get xcode token from Apple account")
    .into_dynamic();
    let message = token_error(&e);
    assert!(message.contains("-22411") && !message.contains("private"));
    let e = report!("private")
        .context("Failed to get encrypted token")
        .into_dynamic();
    assert!(token_error(&e).starts_with("T08"));
    let e = report!("App token request failed with status code 403");
    assert_eq!(token_error(&e), "T05 · Apple вернула статус токена 403.");
    assert!(
        !token_error(&report!(
            "App token request failed with status code 401 private"
        ))
        .contains("private")
    );
}
#[test]
fn only_reports_known_messages() {
    let e = report!("private email and token").context("Failed to fetch URL Bag");
    assert!(reason(&e.into_dynamic(), "other").starts_with("N06"));
    let e = report!(isideload::SideloadError::AuthWithMessage(
        -20970,
        "secret".to_string()
    ));
    assert!(reason(&e.into_dynamic(), "other").starts_with("L05"));
    assert_eq!(reason(&report!("sensitive"), "other"), "other");
}
#[test]
fn sign_and_install_errors_redact_private_details() {
    let e = report!(isideload::SideloadError::DeveloperError(
        7460,
        "private cert".into()
    ))
    .into_dynamic();
    assert!(sign_error(&e, "S00").starts_with("S05") && !sign_error(&e, "S00").contains("private"));
    let e = report!(isideload::SideloadError::DeveloperError(
        9999,
        "secret".into()
    ))
    .into_dynamic();
    assert_eq!(
        sign_error(&e, "S00"),
        "S03 · Apple вернула ошибку разработчика (код 9999)."
    );
    let e = report!("ApplicationVerificationFailed for secret.app").into_dynamic();
    assert!(install_error(&e).starts_with("I04") && !install_error(&e).contains("secret"));
    let e = report!("unexpected private path").into_dynamic();
    assert!(install_error(&e).starts_with("I00") && !install_error(&e).contains("private"));
    let expired = report!(isideload::SideloadError::DeveloperError(
        1100,
        "expired".into()
    ))
    .into_dynamic();
    assert!(session_expired(&expired));
    let other = report!(isideload::SideloadError::DeveloperError(
        7460,
        "certs".into()
    ))
    .into_dynamic();
    assert!(!session_expired(&other));
}

#[cfg(all(test, windows))]
#[tokio::test]
#[ignore = "Contacts Apple's provisioning service without Apple ID or iPhone data"]
async fn apple_preflight() -> Result<(), &'static str> {
    use super::*;
    let (_worker, url) = local_helper(None).await?;
    let temp = tempfile::tempdir().map_err(|_| SAVE)?;
    let vault = Vault(temp.path().join("adi-macos"));
    let provider = local_provider(&url, vault.clone())?;
    let mut account = AppleAccount::builder("")
        .anisette_provider(provider)
        .build()
        .await
        .map_err(|e| reason(&e, "lookup failed"))?;
    println!("Apple lookup OK");
    let headers = timeout(
        Duration::from_secs(50),
        account
            .anisette_generator
            .get_anisette_data(account.grandslam_client),
    )
    .await
    .map_err(|_| "provision timeout")?
    .map_err(|e| reason(&e, "header generation failed"))?;
    println!("Anisette ready");
    let mut restored = AppleAccount::builder("")
        .anisette_provider(local_provider(&url, vault)?)
        .build()
        .await
        .map_err(|_| "restore lookup failed")?;
    let next = timeout(
        Duration::from_secs(50),
        restored
            .anisette_generator
            .get_anisette_data(restored.grandslam_client),
    )
    .await
    .map_err(|_| "restore timeout")?
    .map_err(|e| reason(&e, "restore failed"))?;
    let first = headers
        .get_header_map()
        .map_err(|_| "initial headers missing")?;
    let second = next
        .get_header_map()
        .map_err(|_| "restored headers missing")?;
    let machine = first.get("X-Apple-I-MD-M").ok_or("missing machine ID")?;
    if Some(machine) != second.get("X-Apple-I-MD-M") {
        return Err("machine identity changed after restore");
    }
    println!("Anisette restore OK");
    Ok(())
}
