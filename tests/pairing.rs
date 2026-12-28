use idevice::{Idevice, pairing_file::PairingFile};
use rcgen::generate_simple_self_signed;
use tokio_rustls::{
    TlsAcceptor,
    rustls::{ServerConfig, crypto::ring, pki_types::PrivatePkcs8KeyDer},
};

#[tokio::test]
async fn only_the_paired_phone_can_complete_tls() {
    #[expect(deprecated, reason = "exercise the same ring backend as idevice")]
    let provider = std::sync::Arc::new(ring::default_provider());
    let host = generate_simple_self_signed(vec!["host.local".into()]).unwrap();
    let phone = generate_simple_self_signed(vec!["phone.local".into()]).unwrap();
    let pairing = PairingFile {
        host_id: "test".into(),
        system_buid: "test".into(),
        host_certificate: host.cert.der().clone(),
        host_private_key: host.signing_key.serialize_pem().into_bytes(),
        root_certificate: host.cert.der().clone(),
        root_private_key: vec![],
        device_certificate: phone.cert.der().clone(),
        escrow_bag: None,
        wifi_mac_address: None,
        udid: None,
    };
    let other = generate_simple_self_signed(vec!["phone.local".into()]).unwrap();
    for (peer, paired) in [(phone, true), (other, false)] {
        let server = ServerConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![peer.cert.der().clone()],
                PrivatePkcs8KeyDer::from(peer.signing_key.serialize_der()).into(),
            )
            .unwrap();
        let acceptor = TlsAcceptor::from(std::sync::Arc::new(server));
        let (client, remote) = tokio::io::duplex(16_384);
        let mut device = Idevice::new(Box::new(client), "test");
        let (result, _) = tokio::join!(
            device.start_session(&pairing, false),
            acceptor.accept(remote)
        );
        assert_eq!(result.is_ok(), paired, "{result:?}");
    }
}
