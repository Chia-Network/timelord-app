use super::*;
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use std::fs;
use tokio::net::TcpListener;
pub(super) struct TlsFixture {
    pub(super) _temp: crate::test_dirs::TempDir,
    pub(super) config: Config,
    pub(super) listener: TcpListener,
    pub(super) server_tls: rustls::ServerConfig,
    pub(super) network_id: &'static str,
}
pub(super) async fn tls_fixture(server_name: &str, custom: bool) -> Result<TlsFixture> {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let mut parameters = CertificateParams::new(vec!["fixture-ca".into()])?;
    parameters.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_key = KeyPair::generate()?;
    let ca = parameters.self_signed(&ca_key)?;
    let issuer = Issuer::from_params(&parameters, &ca_key);
    let server_key = KeyPair::generate()?;
    let server =
        CertificateParams::new(vec!["chia.net".into()])?.signed_by(&server_key, &issuer)?;
    let client_key = KeyPair::generate()?;
    let client =
        CertificateParams::new(vec!["timelord-fixture".into()])?.signed_by(&client_key, &issuer)?;
    let temp = crate::test_dirs::TempDir::new(&format!("timelord-tls-fixture-{server_name}"));
    let directory = temp.path().to_path_buf();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))?;
    fs::write(directory.join("client.crt"), client.pem())?;
    fs::write(directory.join("client.key"), client_key.serialize_pem())?;
    fs::set_permissions(
        directory.join("client.key"),
        fs::Permissions::from_mode(0o600),
    )?;
    fs::write(directory.join("ca.crt"), ca.pem())?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.der().clone())?;
    let verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots)).build()?;
    let server_tls = rustls::ServerConfig::builder()
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![server.der().clone()],
            rustls::pki_types::PrivateKeyDer::try_from(server_key.serialize_der())
                .map_err(anyhow::Error::msg)?,
        )?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let mut config = Config::default();
    config.node_mut().host = "127.0.0.1".into();
    config.node_mut().port = listener.local_addr()?.port();
    config.node_mut().server_name = Some(server_name.into());
    let network_id = if custom {
        "ephemeral-fixture"
    } else {
        "testnet11"
    };
    if custom {
        config.node_mut().network = crate::network::tests::node().network;
        config.node_mut().network_definition = crate::network::tests::node().network_definition;
    } else {
        config.node_mut().network = timelord_core::Network::Testnet11;
    }
    config.node_mut().certificate = Some(directory.join("client.crt"));
    config.node_mut().private_key = Some(directory.join("client.key"));
    config.node_mut().ca_certificate = Some(directory.join("ca.crt"));
    Ok(TlsFixture {
        _temp: temp,
        config,
        listener,
        server_tls,
        network_id,
    })
}
pub(super) type NodeSocket =
    tokio_tungstenite::WebSocketStream<tokio_rustls::server::TlsStream<tokio::net::TcpStream>>;
pub(super) async fn accept_node(
    listener: TcpListener,
    server_tls: rustls::ServerConfig,
    network_id: &str,
) -> Result<NodeSocket> {
    let (tcp, _) = listener.accept().await?;
    let tls = tokio_rustls::TlsAcceptor::from(Arc::new(server_tls))
        .accept(tcp)
        .await?;
    let mut socket = tokio_tungstenite::accept_async(tls).await?;
    let incoming = socket.next().await.context("handshake missing")??;
    let Message::Binary(bytes) = incoming else {
        bail!("bad frame");
    };
    let message: ChiaMessage = decode_exact(&bytes)?;
    let greeting: Handshake = decode_exact(message.data.as_slice())?;
    assert_eq!(greeting.node_type, NodeType::Timelord as u8);
    assert_eq!(greeting.network_id, network_id);
    socket
        .send(encode(
            ProtocolMessageTypes::Handshake,
            &handshake(network_id, NodeType::FullNode, 8444),
            None,
        )?)
        .await?;
    Ok(socket)
}
