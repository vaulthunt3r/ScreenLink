use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

pub struct Identity {
    pub certificate: CertificateDer<'static>,
    pub private_key: PrivatePkcs8KeyDer<'static>,
}

impl Identity {
    pub fn generate(name: &str) -> Result<Self, String> {
        let generated = rcgen::generate_simple_self_signed(vec![name.to_owned()])
            .map_err(|e| format!("Certificate generation: {e}"))?;
        Ok(Self {
            certificate: generated.cert.der().clone(),
            private_key: PrivatePkcs8KeyDer::from(generated.key_pair.serialize_der()),
        })
    }

    pub fn fingerprint(&self) -> String {
        ring::digest::digest(&ring::digest::SHA256, self.certificate.as_ref())
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
}

/// Bootstrap certificates are not trusted identities until users compare the
/// TLS exporter code on BOTH computers. Standard rustls certificate/signature
/// verification stays enabled, including proof of possession of both keys.
pub fn lan_configs(
    local: &Identity,
    peer: rustls::pki_types::CertificateDer<'static>,
) -> Result<
    (
        std::sync::Arc<rustls::ServerConfig>,
        std::sync::Arc<rustls::ClientConfig>,
    ),
    String,
> {
    use rustls::{ClientConfig, RootCertStore, ServerConfig};
    use std::sync::Arc;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut roots = RootCertStore::empty();
    roots.add(peer).map_err(|e| e.to_string())?;
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots.clone()),
        provider.clone(),
    )
    .build()
    .map_err(|e| e.to_string())?;
    let mut server = ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![local.certificate.clone()],
            local.private_key.clone_key().into(),
        )
        .map_err(|e| e.to_string())?;
    server.alpn_protocols = vec![b"kvm-lan/4".to_vec()];
    server.send_tls13_tickets = 0;
    server.max_early_data_size = 0;
    let mut client = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_client_auth_cert(
            vec![local.certificate.clone()],
            local.private_key.clone_key().into(),
        )
        .map_err(|e| e.to_string())?;
    client.alpn_protocols = vec![b"kvm-lan/4".to_vec()];
    client.enable_early_data = false;
    client.resumption = rustls::client::Resumption::disabled();
    Ok((Arc::new(server), Arc::new(client)))
}

pub fn fingerprint(certificate: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, certificate)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
