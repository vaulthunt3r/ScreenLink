//! Real TLS over loopback only. This probe never opens a LAN listener or captures input.
use crate::security::Identity;
use rustls::{ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection};
use serde::Serialize;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const IO_TIMEOUT: Duration = Duration::from_secs(3);
const PAYLOAD: &[u8; 32] = b"KVM compatibility TLS probe v001";

#[derive(Debug, Serialize)]
pub struct TlsReport {
    pub protocol: String,
    pub cipher: String,
    pub server_fingerprint_sha256: String,
    pub client_fingerprint_sha256: String,
    pub mutual_authentication: bool,
    pub round_trip: bool,
    pub untrusted_server_rejected: bool,
    pub untrusted_client_rejected: bool,
    pub elapsed_ms: u128,
}

#[derive(Debug)]
enum Failure {
    UntrustedCertificate(String),
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UntrustedCertificate(message) => f.write_str(message),
            Self::Other(message) => f.write_str(message),
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        if matches!(
            error
                .get_ref()
                .and_then(|e| e.downcast_ref::<rustls::Error>()),
            Some(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer | rustls::CertificateError::BadSignature
            ))
        ) {
            Self::UntrustedCertificate(error.to_string())
        } else {
            Self::Other(error.to_string())
        }
    }
}

type SideResult = Result<(String, String), Failure>;

fn configs(
    server: &Identity,
    client: &Identity,
    trusted_server: &Identity,
    trusted_client: &Identity,
) -> Result<(Arc<ServerConfig>, Arc<ClientConfig>), String> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut server_roots = RootCertStore::empty();
    server_roots
        .add(trusted_client.certificate.clone())
        .map_err(|e| e.to_string())?;
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(server_roots),
        provider.clone(),
    )
    .build()
    .map_err(|e| e.to_string())?;
    let mut server_config = ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![server.certificate.clone()],
            server.private_key.clone_key().into(),
        )
        .map_err(|e| e.to_string())?;
    server_config.alpn_protocols = vec![b"kvm-compat/1".to_vec()];
    server_config.max_early_data_size = 0;
    let mut client_roots = RootCertStore::empty();
    client_roots
        .add(trusted_server.certificate.clone())
        .map_err(|e| e.to_string())?;
    let mut client_config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_root_certificates(client_roots)
        .with_client_auth_cert(
            vec![client.certificate.clone()],
            client.private_key.clone_key().into(),
        )
        .map_err(|e| e.to_string())?;
    client_config.alpn_protocols = vec![b"kvm-compat/1".to_vec()];
    client_config.enable_early_data = false;
    Ok((Arc::new(server_config), Arc::new(client_config)))
}

fn tune(socket: &TcpStream) -> std::io::Result<()> {
    // Windows accepted sockets inherit the listener's nonblocking mode.
    socket.set_nonblocking(false)?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(IO_TIMEOUT))?;
    socket.set_write_timeout(Some(IO_TIMEOUT))
}

fn exchange(
    server: &Identity,
    client: &Identity,
    trusted_server: &Identity,
    trusted_client: &Identity,
) -> Result<(SideResult, SideResult), String> {
    let (server_config, client_config) = configs(server, client, trusted_server, trusted_client)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|e| e.to_string())?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let expected_client = trusted_client.certificate.clone();
    let expected_server = trusted_server.certificate.clone();
    let worker = thread::spawn(move || -> SideResult {
        let deadline = Instant::now() + IO_TIMEOUT;
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline =>
                {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(e.into()),
            }
        };
        tune(&socket)?;
        let mut connection =
            ServerConnection::new(server_config).map_err(|e| Failure::Other(e.to_string()))?;
        while connection.is_handshaking() {
            connection.complete_io(&mut socket)?;
        }
        if connection.peer_certificates().and_then(|c| c.first()) != Some(&expected_client)
            || connection.alpn_protocol() != Some(b"kvm-compat/1")
        {
            return Err(Failure::Other("Unexpected client identity or ALPN".into()));
        }
        let metadata = (
            format!("{:?}", connection.protocol_version().unwrap()),
            format!(
                "{:?}",
                connection.negotiated_cipher_suite().unwrap().suite()
            ),
        );
        let mut stream = rustls::Stream::new(&mut connection, &mut socket);
        let mut received = [0u8; PAYLOAD.len()];
        stream.read_exact(&mut received)?;
        if &received != PAYLOAD {
            return Err(Failure::Other("Probe payload mismatch".into()));
        }
        stream.write_all(&received)?;
        stream.flush()?;
        connection.send_close_notify();
        connection.complete_io(&mut socket)?;
        Ok(metadata)
    });
    let client_result = (|| -> SideResult {
        let mut socket = TcpStream::connect_timeout(&address, IO_TIMEOUT)?;
        tune(&socket)?;
        let name = "kvm-server.local"
            .try_into()
            .map_err(|e: rustls::pki_types::InvalidDnsNameError| Failure::Other(e.to_string()))?;
        let mut connection = ClientConnection::new(client_config, name)
            .map_err(|e| Failure::Other(e.to_string()))?;
        while connection.is_handshaking() {
            connection.complete_io(&mut socket)?;
        }
        if connection.peer_certificates().and_then(|c| c.first()) != Some(&expected_server)
            || connection.alpn_protocol() != Some(b"kvm-compat/1")
        {
            return Err(Failure::Other("Unexpected server identity or ALPN".into()));
        }
        let metadata = (
            format!("{:?}", connection.protocol_version().unwrap()),
            format!(
                "{:?}",
                connection.negotiated_cipher_suite().unwrap().suite()
            ),
        );
        let mut stream = rustls::Stream::new(&mut connection, &mut socket);
        stream.write_all(PAYLOAD)?;
        stream.flush()?;
        let mut received = [0u8; PAYLOAD.len()];
        stream.read_exact(&mut received)?;
        if &received != PAYLOAD {
            return Err(Failure::Other("Echo mismatch".into()));
        }
        Ok(metadata)
    })();
    let server_result = worker
        .join()
        .map_err(|_| "TLS worker panicked".to_owned())?;
    Ok((server_result, client_result))
}

pub fn probe() -> Result<TlsReport, String> {
    let started = Instant::now();
    let server = Identity::generate("kvm-server.local")?;
    let client = Identity::generate("kvm-client.local")?;
    let rogue_server = Identity::generate("kvm-server.local")?;
    let rogue_client = Identity::generate("kvm-client.local")?;
    let (s, c) = exchange(&server, &client, &server, &client)?;
    let s = s.map_err(|e| format!("Trusted server: {e}"))?;
    let c = c.map_err(|e| format!("Trusted client: {e}"))?;
    if s != c || c.0 != "TLSv1_3" {
        return Err("TLS version/cipher disagreement".into());
    }
    let (_, rejected_server) = exchange(&rogue_server, &client, &server, &client)?;
    if !matches!(rejected_server, Err(Failure::UntrustedCertificate(_))) {
        return Err(format!(
            "Untrusted server did not fail certificate authentication: {rejected_server:?}"
        ));
    }
    let (rejected_client, _) = exchange(&server, &rogue_client, &server, &client)?;
    if !matches!(rejected_client, Err(Failure::UntrustedCertificate(_))) {
        return Err(format!(
            "Untrusted client did not fail certificate authentication: {rejected_client:?}"
        ));
    }
    Ok(TlsReport {
        protocol: c.0,
        cipher: c.1,
        server_fingerprint_sha256: server.fingerprint(),
        client_fingerprint_sha256: client.fingerprint(),
        mutual_authentication: true,
        round_trip: true,
        untrusted_server_rejected: true,
        untrusted_client_rejected: true,
        elapsed_ms: started.elapsed().as_millis(),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn tls_round_trip_and_both_untrusted_peers_are_rejected() {
        let report = super::probe().expect("real loopback mTLS probe");
        assert!(
            report.mutual_authentication
                && report.untrusted_server_rejected
                && report.untrusted_client_rejected
        );
        assert_ne!(
            report.server_fingerprint_sha256,
            report.client_fingerprint_sha256
        );
    }
}
