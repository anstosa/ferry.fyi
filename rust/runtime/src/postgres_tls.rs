//! PostgreSQL TLS selection for local fixtures and authenticated production connections.

use rustls::{
    ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{WebPkiSupportedAlgorithms, ring, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject},
};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    sync::Arc,
};
use tokio_postgres::config::SslMode;
use tokio_postgres_rustls::MakeRustlsConnect;

const MAX_CA_BYTES: u64 = 64 * 1024;
const MAX_PRODUCTION_CA_BYTES: u64 = 256 * 1024;

#[derive(Debug)]
struct NodeCompatible(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for NodeCompatible {
    /// Mirror the Node compatibility fixture's disabled certificate chain verification.
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Ok(ServerCertVerified::assertion())
    }

    /// Require proof that the TLS peer holds the offered TLS 1.2 key.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, signature, &self.0)
    }

    /// Keep TLS 1.3's signature verification despite the compatibility trust mode.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, signature, &self.0)
    }

    /// Advertise only algorithms the selected crypto provider can verify.
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

/// Reject fallback TLS or incompatible environment options before any socket work.
pub(super) fn configure(
    mode: SslMode,
    verified_ca: Option<&Path>,
    node_compatible: bool,
) -> io::Result<Option<MakeRustlsConnect>> {
    match (mode, verified_ca, node_compatible) {
        (SslMode::Disable, None, false) => Ok(None),
        (SslMode::Require, Some(path), false) => {
            let roots = load_roots(path)?;
            Ok(Some(verified_connector(roots).map_err(|_| tls_error())?))
        }
        (SslMode::Require, None, true) => {
            // only the loopback-vetted caller can select this existing Node behavior
            let provider = ring::default_provider();
            let signatures = provider.signature_verification_algorithms;
            let config = ClientConfig::builder_with_provider(Arc::new(provider))
                .with_safe_default_protocol_versions()
                .map_err(|_| tls_error())?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(NodeCompatible(signatures)))
                .with_no_client_auth();
            Ok(Some(MakeRustlsConnect::new(config)))
        }
        _ => Err(tls_error()),
    }
}

/// Build production TLS from only the explicitly supplied RDS trust bundle.
pub(super) fn configure_production(path: &Path) -> io::Result<MakeRustlsConnect> {
    let roots =
        load_roots_bounded(path, MAX_PRODUCTION_CA_BYTES).map_err(|_| production_tls_error())?;
    verified_connector(roots).map_err(|_| production_tls_error())
}

/// Retain the standard WebPKI verifier so both trust and DNS identity are mandatory.
fn verified_connector(roots: RootCertStore) -> Result<MakeRustlsConnect, ()> {
    let config = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|_| ())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(MakeRustlsConnect::new(config))
}

/// Read a bounded explicitly supplied CA bundle, without ever printing its path or contents.
pub(super) fn load_roots(path: &Path) -> io::Result<RootCertStore> {
    load_roots_bounded(path, MAX_CA_BYTES)
}

/// Read one regular bounded bundle and reject malformed or empty trust material.
fn load_roots_bounded(path: &Path, max_bytes: u64) -> io::Result<RootCertStore> {
    let metadata = fs::symlink_metadata(path).map_err(|_| tls_error())?;
    // refuse special files, symlinks, and trust bundles outside the selected bound
    if !metadata.is_file() || metadata.len() > max_bytes {
        return Err(tls_error());
    }
    let mut pem = Vec::new();
    fs::File::open(path)
        .map_err(|_| tls_error())?
        .take(max_bytes + 1)
        .read_to_end(&mut pem)
        .map_err(|_| tls_error())?;
    // defend against a file growing after the metadata check
    if pem.len() as u64 > max_bytes {
        return Err(tls_error());
    }
    let mut roots = RootCertStore::empty();
    // accept every certificate in the bounded AWS bundle
    for cert in CertificateDer::pem_slice_iter(&pem) {
        roots
            .add(cert.map_err(|_| tls_error())?)
            .map_err(|_| tls_error())?;
    }
    // an empty PEM file must never produce an empty effective trust policy
    if roots.is_empty() {
        return Err(tls_error());
    }
    Ok(roots)
}

/// Leave connection configuration data out of observable startup errors.
fn tls_error() -> io::Error {
    io::Error::other("invalid local PostgreSQL TLS configuration")
}

/// Keep production trust configuration and filesystem details out of diagnostics.
fn production_tls_error() -> io::Error {
    io::Error::other("invalid production PostgreSQL TLS configuration")
}
