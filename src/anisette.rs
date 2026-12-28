use isideload::{
    anisette::{AnisetteClientInfo, AnisetteData, AnisetteDataResponse, AnisetteProvider},
    auth::grandslam::GrandSlam,
};
use rootcause::prelude::*;
use serde::Deserialize;
use std::sync::Arc;

pub struct Native;

#[derive(Deserialize)]
struct Headers {
    machine: String,
    otp: String,
    device: String,
    routing: String,
}

impl Headers {
    fn into_data(self) -> Result<AnisetteData, Report> {
        if [&self.machine, &self.otp, &self.device]
            .iter()
            .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_graphic()))
            || self.routing.parse::<u64>().is_err()
        {
            bail!("AOSKit returned invalid headers");
        }
        Ok(AnisetteData::from_native(
            self.machine,
            self.otp,
            self.device,
            self.routing,
        ))
    }
}

#[cfg(target_os = "macos")]
fn fill(info: bool, buffer: &mut [u8]) -> usize {
    unsafe extern "C" {
        fn ferry_anisette(info: i32, out: *mut u8, capacity: usize) -> usize;
    }
    // SAFETY: The bridge copies at most capacity bytes synchronously and retains no pointer.
    unsafe { ferry_anisette(info.into(), buffer.as_mut_ptr(), buffer.len()) }
}

// Exercise the real provider and isideload conversion on Windows without Apple services.
#[cfg(all(test, windows))]
fn fill(info: bool, buffer: &mut [u8]) -> usize {
    let response = if info {
        r#"{"client_info":"test","user_agent":"test"}"#
    } else {
        r#"{"machine":"fixture","otp":"code","device":"device","routing":"0"}"#
    };
    buffer[..response.len()].copy_from_slice(response.as_bytes());
    response.len()
}

fn read<T: serde::de::DeserializeOwned>(info: bool) -> Result<T, Report> {
    let mut buffer = zeroize::Zeroizing::new(vec![0u8; 16384]);
    let size = fill(info, &mut buffer);
    buffer
        .get(..size)
        .and_then(|bytes| serde_json::from_slice(bytes).ok())
        .ok_or_else(|| report!("AOSKit unavailable").into_dynamic())
}

#[async_trait::async_trait]
impl AnisetteProvider for Native {
    async fn get_client_info(&self) -> Result<AnisetteClientInfo, Report> {
        tokio::task::spawn_blocking(|| read(true)).await?
    }

    async fn get_anisette_data(&self) -> Result<AnisetteDataResponse, Report> {
        let headers = tokio::task::spawn_blocking(|| read::<Headers>(false)).await??;
        Ok(AnisetteDataResponse::Data(headers.into_data()?))
    }

    async fn provision(&mut self, _: &Arc<GrandSlam>, _: bool) -> Result<(), Report> {
        bail!("AOSKit manages provisioning")
    }

    fn reset_anisette_state(&self) -> Result<bool, Report> {
        Ok(false)
    }
}

#[test]
fn incomplete_native_headers_are_rejected() {
    for otp in ["", "invalid\r\nheader"] {
        let headers = Headers {
            machine: "machine".into(),
            otp: otp.into(),
            device: "device".into(),
            routing: "0".into(),
        };
        assert!(headers.into_data().is_err());
    }
}

#[tokio::test]
async fn native_client_metadata() -> Result<(), Report> {
    let info = Native.get_client_info().await?;
    assert!(!info.client_info.is_empty() && !info.user_agent.is_empty());
    Ok(())
}

#[tokio::test]
#[cfg_attr(target_os = "macos", ignore = "Needs macOS with working AOSKit")]
async fn native_headers_without_login() -> Result<(), Report> {
    let AnisetteDataResponse::Data(data) = Native.get_anisette_data().await? else {
        panic!("Unexpected provisioning request")
    };
    let headers = data.get_header_map()?;
    for name in ["X-Apple-I-MD", "X-Apple-I-MD-M", "X-Mme-Device-Id"] {
        assert!(headers.contains_key(name));
    }
    assert!(!data.needs_refresh());
    Ok(())
}
