use std::{collections::HashMap, sync::LazyLock};

static ENGLISH: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("english.json")).expect("embedded English dictionary")
});

pub fn translate(message: &str, ru: bool) -> String {
    if ru {
        return message.into();
    }
    if let Some(percent) = message.strip_prefix("Установка на iPhone · ") {
        return format!("Installing on iPhone · {percent}");
    }
    let Some((code, text)) = message.split_once(" · ") else {
        return ENGLISH.get(message).copied().unwrap_or(message).into();
    };
    let Some(&label) = ENGLISH.get(code) else {
        return message.into();
    };
    let number = text
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .find(|s| s.parse::<i64>().is_ok() && !matches!(code, "A12" | "A14"));
    let suffix = match number {
        Some(n) if !label.contains(n) && text.contains("HTTP ") => format!(" (HTTP {n})"),
        Some(n) if !label.contains(n) => format!(" ({n})"),
        _ => String::new(),
    };
    let hint = if number == Some("-22411") {
        " Check notifications on account.apple.com."
    } else {
        ""
    };
    format!("{code}{suffix} · {label}{hint}")
}

pub fn expiry(expires: Option<u64>, now: u64, ru: bool) -> String {
    let Some(end) = expires else {
        return if ru {
            "Срок неизвестен"
        } else {
            "Expiry unknown"
        }
        .into();
    };
    let seconds = end.saturating_sub(now);
    if seconds == 0 {
        return if ru { "Срок истёк" } else { "Expired" }.into();
    }
    let (n, unit, forms) = if seconds > 86400 {
        (seconds.div_ceil(86400), "day", ["день", "дня", "дней"])
    } else if seconds > 3600 {
        (seconds.div_ceil(3600), "hour", ["час", "часа", "часов"])
    } else {
        (
            seconds.div_ceil(60),
            "minute",
            ["минуту", "минуты", "минут"],
        )
    };
    if ru {
        let form = match (n % 100, n % 10) {
            (11..=14, _) => 2,
            (_, 1) => 0,
            (_, 2..=4) => 1,
            _ => 2,
        };
        format!("Истекает через {n} {}", forms[form])
    } else {
        format!("Expires in {n} {unit}{}", if n == 1 { "" } else { "s" })
    }
}

#[test]
fn localized_codes_and_expiry() {
    assert!(translate("T03 · Apple (-22411).", false).contains("(-22411)"));
    assert!(translate("A03 · Ошибка (HTTP 401).", false).contains("HTTP 401"));
    assert!(translate(crate::DEVICE, false).is_ascii());
    assert!(!translate(crate::LOCAL, false).contains("(-26)"));
    assert_eq!(expiry(Some(60), 0, true), "Истекает через 1 минуту");
    assert_eq!(expiry(Some(13 * 3600), 0, true), "Истекает через 13 часов");
    assert_eq!(expiry(Some(3), 3, false), "Expired");
}

#[test]
fn english_dictionary_covers_all_codes_and_core_messages() {
    let has_cyrillic = |s: &str| s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c));
    for (&key, &val) in ENGLISH.iter() {
        assert!(!key.is_empty() && !val.is_empty(), "empty entry: {key:?}");
        assert!(!has_cyrillic(val), "English value contains Cyrillic: {val}");
    }
    for msg in [
        crate::SAVE,
        crate::LOCAL,
        crate::DEVICE,
        crate::LOGIN,
        crate::BUSY,
        crate::TEAM,
        crate::NOT_EXTENDED,
        crate::IPA,
        crate::inventory::UNAVAILABLE,
        crate::inventory::ABSENT,
        crate::inventory::DIFFERENT,
        crate::inventory::CHANGED,
    ] {
        let translated = translate(msg, false);
        assert!(
            !has_cyrillic(&translated),
            "Missing English translation for: {msg}"
        );
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut seen = std::collections::HashSet::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for (i, _) in text.match_indices(" · ") {
            if let Some(code) = i.checked_sub(3).and_then(|start| text.get(start..i)) {
                let b = code.as_bytes();
                if b[0].is_ascii_uppercase() && b[1].is_ascii_digit() && b[2].is_ascii_digit() {
                    assert!(
                        ENGLISH.contains_key(code),
                        "Missing English entry for error code {code} in {}",
                        path.display()
                    );
                    seen.insert(code.to_owned());
                }
            }
        }
    }
    for &key in ENGLISH.keys() {
        let b = key.as_bytes();
        if b.len() == 3
            && b[0].is_ascii_uppercase()
            && b[1].is_ascii_digit()
            && b[2].is_ascii_digit()
        {
            assert!(
                seen.contains(key),
                "Unused error code in english.json: {key}"
            );
        }
    }
}
