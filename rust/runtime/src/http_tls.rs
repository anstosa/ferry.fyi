//! Optional authenticated HTTP TLS for the isolated loopback transport.

use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    sync::Arc,
};
use tokio_rustls::TlsAcceptor;

const MAX_PEM_BYTES: u64 = 64 * 1024;

/// Select the listener configuration once; don't expose certificate or key paths in errors.
pub(super) fn acceptor(cert: Option<&Path>, key: Option<&Path>) -> io::Result<Option<TlsAcceptor>> {
    match (cert, key) {
        (None, None) => Ok(None),
        (Some(cert), Some(key)) => {
            let chain: Vec<_> = CertificateDer::pem_slice_iter(&pem(cert)?)
                .collect::<Result<_, _>>()
                .map_err(|_| invalid())?;
            let key = PrivateKeyDer::from_pem_slice(&pem(key)?).map_err(|_| invalid())?;
            let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .map_err(|_| invalid())?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(|_| invalid())?;
            // Hyper only runs HTTP/1 on this listener.
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            Ok(Some(TlsAcceptor::from(Arc::new(config))))
        }
        _ => Err(invalid()),
    }
}

/// Refuse nonregular or oversized credential inputs before parsing.
fn pem(path: &Path) -> io::Result<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).map_err(|_| invalid())?;
    if !metadata.is_file() || metadata.len() > MAX_PEM_BYTES {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|_| invalid())?
        .take(MAX_PEM_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid())?;
    if bytes.is_empty() || bytes.len() as u64 > MAX_PEM_BYTES {
        return Err(invalid());
    }
    Ok(bytes)
}

/// Keep observable startup failures independent of credential locations.
fn invalid() -> io::Error {
    io::Error::other("invalid local HTTPS certificate or key configuration")
}
