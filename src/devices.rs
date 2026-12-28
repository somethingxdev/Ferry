use crate::{DEVICE, Event, ResultUi};
use futures_util::StreamExt;
use idevice::{
    IdeviceService,
    afc::AfcClient,
    installation_proxy::InstallationProxyClient,
    provider::{IdeviceProvider, UsbmuxdProvider},
    usbmuxd::{Connection, UsbmuxdAddr, UsbmuxdConnection, UsbmuxdDevice},
};
use isideload::util::device::IdeviceInfo;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{Notify, mpsc::UnboundedSender},
    task::JoinSet,
    time::{sleep, timeout},
};

#[cfg(windows)]
const SERVICE: &str = "Запустите Apple Mobile Device Service или установите Apple Devices.";
#[cfg(target_os = "macos")]
const SERVICE: &str =
    "Служба подключения iPhone недоступна. Переподключите iPhone или перезагрузите Mac.";
type Link = (UsbmuxdProvider, IdeviceInfo, bool);
pub type Device = (String, String, bool, String);

// Listen uses its own socket. Resolve the current routes again after every change:
// unplugging a cable can leave the same iPhone available over Wi-Fi.
pub async fn watch(events: UnboundedSender<Event>, connected: Arc<Notify>) {
    while !events.is_closed() {
        if let Ok(Ok(mux)) =
            timeout(Duration::from_secs(3), UsbmuxdAddr::default().connect(1)).await
        {
            tokio::select! {
                _ = events.closed() => return,
                _ = listen(mux, &events, &connected) => {}
            }
        }
        // The Windows service can restart or reject Listen. Keep polling in that case.
        if events.send(Event::DevicesChanged).is_err() {
            return;
        }
        sleep(Duration::from_secs(10)).await;
    }
}

async fn listen(mut mux: UsbmuxdConnection, events: &UnboundedSender<Event>, connected: &Notify) {
    let Ok(Ok(mut stream)) = timeout(Duration::from_secs(3), mux.listen()).await else {
        return;
    };
    while let Some(Ok(change)) = stream.next().await {
        if matches!(change, idevice::usbmuxd::UsbmuxdListenEvent::Connected(_)) {
            connected.notify_one();
        }
        if events.send(Event::DevicesChanged).is_err() {
            return;
        }
    }
}

fn routes(mut devices: Vec<UsbmuxdDevice>, wifi_only: bool) -> Vec<UsbmuxdDevice> {
    devices.retain(|d| {
        !d.udid.is_empty()
            && (matches!(d.connection_type, Connection::Network(_))
                || (!wifi_only && d.connection_type == Connection::Usb))
    });
    devices.sort_by_key(|d| d.connection_type != Connection::Usb);
    let mut seen = std::collections::HashSet::new();
    devices.retain(|d| seen.insert(d.udid.clone()));
    devices
}

pub async fn available(wifi_only: bool) -> ResultUi<Vec<UsbmuxdDevice>> {
    timeout(Duration::from_secs(3), async {
        let mut mux = UsbmuxdAddr::default()
            .connect(1)
            .await
            .map_err(|_| SERVICE)?;
        let devices = mux.get_devices().await.map_err(|_| SERVICE)?;
        Ok(routes(devices, wifi_only))
    })
    .await
    .map_err(|_| SERVICE)?
}

async fn connect(d: UsbmuxdDevice) -> ResultUi<Link> {
    let provider = d.to_provider(UsbmuxdAddr::default(), "MyLoader");
    let info = timeout(Duration::from_secs(6), async {
        if provider.require_service_tls() {
            provider.get_pairing_file().await.map_err(|_| DEVICE)?;
        }
        IdeviceInfo::from_device(&provider)
            .await
            .map_err(|_| DEVICE)
    })
    .await
    .map_err(|_| DEVICE)??;
    if info.udid != d.udid {
        return Err("Устройство сменилось. Проверьте подключение.");
    }
    Ok((provider, info, d.connection_type == Connection::Usb))
}

pub async fn phone(id: &str) -> ResultUi<Link> {
    let d = available(false)
        .await?
        .into_iter()
        .find(|d| d.udid == id)
        .ok_or(DEVICE)?;
    connect(d).await
}

pub async fn devices() -> ResultUi<Vec<Device>> {
    let mut scans = JoinSet::new();
    for d in available(false).await? {
        scans.spawn(connect(d));
    }
    let mut phones = Vec::new();
    while let Some(scan) = scans.join_next().await {
        if let Ok(Ok((_, d, usb))) = scan {
            phones.push((d.name, d.version, usb, d.udid));
        }
    }
    phones.sort_by(|a, b| a.0.cmp(&b.0).then(a.3.cmp(&b.3)));
    if phones.is_empty() {
        return Err(DEVICE);
    }
    Ok(phones)
}

pub async fn check_wifi(device: Option<String>) -> ResultUi<()> {
    let mut network = available(true).await?;
    network.retain(|d| device.as_ref().is_none_or(|id| id == &d.udid));
    if network.len() > 1 {
        return Err("Выберите iPhone для проверки Wi-Fi.");
    }
    let d = network
        .pop()
        .ok_or("Служба Apple не видит iPhone по Wi-Fi.")?;
    let (provider, _, _) = connect(d).await.map_err(
        |_| "iPhone виден по Wi-Fi. Разблокируйте его и проверьте доверие к этому компьютеру.",
    )?;
    // Test the same two services as install_app without uploading or installing anything.
    timeout(Duration::from_secs(12), async {
        AfcClient::connect(&provider).await?;
        InstallationProxyClient::connect(&provider).await
    }).await.ok().and_then(Result::ok).map(drop)
        .ok_or("iPhone подключён по Wi-Fi, но службы установки недоступны. Разблокируйте его и повторите проверку.")
}

#[test]
fn wifi_check_never_uses_usb_and_normal_scans_prefer_usb_per_phone() {
    let entry = |id: &str, connection_type, device_id| UsbmuxdDevice {
        udid: id.into(),
        connection_type,
        device_id,
    };
    let wifi = Connection::Network([192, 168, 1, 5].into());
    let list = vec![
        entry("a", wifi.clone(), 1),
        entry("b", wifi.clone(), 2),
        entry("a", Connection::Usb, 3),
        entry("c", Connection::Unknown("other".into()), 4),
        entry("b", wifi, 5),
        entry("", Connection::Usb, 6),
    ];
    let ids = |only| {
        routes(list.clone(), only)
            .into_iter()
            .map(|d| d.device_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(false), [3, 2]);
    assert_eq!(ids(true), [1, 2]);
    let providers = routes(list, false)
        .into_iter()
        .map(|d| {
            d.to_provider(UsbmuxdAddr::default(), "test")
                .require_service_tls()
        })
        .collect::<Vec<_>>();
    assert_eq!(providers, [false, true]);
}

#[tokio::test]
#[ignore = "Requires one trusted USB iPhone. Reads service metadata without making changes."]
async fn usb_services_read_only() -> ResultUi<()> {
    use idevice::{misagent::MisagentClient, usbmuxd::UsbmuxdListenEvent};

    timeout(Duration::from_secs(30), async {
        let list = available(false).await?;
        let [device] = list.as_slice() else {
            return Err("Connect one iPhone");
        };
        assert!(device.connection_type == Connection::Usb);
        let mut mux = UsbmuxdAddr::default()
            .connect(1)
            .await
            .map_err(|_| SERVICE)?;
        let mut events = mux.listen().await.map_err(|_| SERVICE)?;
        loop {
            let Some(Ok(UsbmuxdListenEvent::Connected(d))) = events.next().await else {
                return Err("Missing attach event");
            };
            if d.device_id == device.device_id && d.udid == device.udid {
                println!("USB attach event matched");
                break;
            }
        }
        let (provider, _, usb) = phone(&device.udid).await?;
        assert!(usb);
        let mut afc = AfcClient::connect(&provider)
            .await
            .map_err(|_| "AFC connection")?;
        afc.get_device_info().await.map_err(|_| "AFC read")?;
        let mut client = MisagentClient::connect(&provider)
            .await
            .map_err(|_| "Profile service")?;
        assert!(client.idevice.udid() == Some(device.udid.as_str()));
        client.copy_all().await.map_err(|_| "Profile list")?;
        let mut proxy = InstallationProxyClient::connect(&provider)
            .await
            .map_err(|_| "App lookup")?;
        let id = "com.apple.Preferences";
        let apps = proxy
            .get_apps(Some("System"), Some(vec![id.into()]))
            .await
            .map_err(|_| "App metadata")?;
        assert!(apps.contains_key(id));
        Ok(())
    })
    .await
    .map_err(|_| "USB check timed out")?
}

#[tokio::test]
async fn both_attach_and_detach_request_a_fresh_scan() {
    use tokio::io::AsyncWriteExt;
    let (client, mut server) = tokio::io::duplex(8192);
    for msg in [
        serde_json::json!({"MessageType":"Result","Number":0}),
        serde_json::json!({"MessageType":"Attached","DeviceID":1,
            "Properties":{"ConnectionType":"USB","SerialNumber":"test-phone"}}),
        serde_json::json!({"MessageType":"Detached","DeviceID":1}),
    ] {
        let mut bytes = vec![0; 16];
        plist::to_writer_xml(&mut bytes, &msg).unwrap();
        let size = bytes.len() as u32;
        bytes[..4].copy_from_slice(&size.to_le_bytes());
        server.write_all(&bytes).await.unwrap();
    }
    server.shutdown().await.unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let connected = Notify::new();
    listen(UsbmuxdConnection::new(Box::new(client), 1), &tx, &connected).await;
    timeout(Duration::from_secs(1), connected.notified())
        .await
        .unwrap();
    assert!(matches!(rx.try_recv(), Ok(Event::DevicesChanged)));
    assert!(matches!(rx.try_recv(), Ok(Event::DevicesChanged)));
    assert!(rx.is_empty());
}

#[tokio::test]
async fn windows_mux_network_record_is_routable_without_usb() {
    use tokio::io::AsyncWriteExt;
    let (client, mut server) = tokio::io::duplex(8192);
    let mut mux = UsbmuxdConnection::new(Box::new(client), 1);
    let mut properties = plist::Dictionary::new();
    properties.insert("ConnectionType".into(), "Network".into());
    properties.insert("SerialNumber".into(), "test-phone".into());
    properties.insert(
        "NetworkAddress".into(),
        plist::Value::Data(vec![2, 0, 0, 0, 192, 168, 1, 7, 0, 0, 0, 0, 0, 0, 0, 0]),
    );
    let mut entry = plist::Dictionary::new();
    entry.insert("DeviceID".into(), 5u32.into());
    entry.insert("Properties".into(), properties.into());
    let mut reply = plist::Dictionary::new();
    reply.insert("DeviceList".into(), plist::Value::Array(vec![entry.into()]));
    let mut bytes = vec![0; 16];
    plist::to_writer_xml(&mut bytes, &reply).unwrap();
    let size = u32::try_from(bytes.len()).unwrap();
    bytes[..4].copy_from_slice(&size.to_le_bytes());
    server.write_all(&bytes).await.unwrap();
    let list = routes(mux.get_devices().await.unwrap(), true);
    assert_eq!(list.len(), 1);
    let provider = list[0].to_provider(UsbmuxdAddr::default(), "test");
    assert_eq!(provider.udid, "test-phone");
    assert_eq!(provider.network, Some([192, 168, 1, 7].into()));
}
