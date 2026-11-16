//! Verified TLS for the clients that open their own connections,
//! Postgres and Redis: rustls on `aws-lc-rs`, against the operating
//! system's trust store or only the authority a setting names.

use std::sync::Arc;

/// A client configuration that verifies the server: the system's roots,
/// or only the certificates in the PEM file `root`, read through the
/// file gate. `setting` names where `root` came from (`sslrootcert`,
/// `rootCertificate`), for the messages.
pub(crate) fn config(root: Option<&str>, setting: &str) -> Result<rustls::ClientConfig, String> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;
    let config = match root {
        Some(path) => {
            let pem = crate::files::read(path).map_err(|e| format!("`{setting}`'s file {e}"))?;
            let mut roots = rustls::RootCertStore::empty();
            for cert in rustls::pki_types::pem::PemObject::pem_slice_iter(&pem) {
                let cert: rustls::pki_types::CertificateDer =
                    cert.map_err(|e| format!("`{setting}` `{path}` isn't PEM: {e}"))?;
                roots
                    .add(cert)
                    .map_err(|e| format!("`{setting}` `{path}`: {e}"))?;
            }
            builder.with_root_certificates(roots).with_no_client_auth()
        }
        None => {
            use rustls_platform_verifier::BuilderVerifierExt;
            builder
                .with_platform_verifier()
                .map_err(|e| e.to_string())?
                .with_no_client_auth()
        }
    };
    Ok(config)
}
