//! Verified TLS for the clients that open their own connections,
//! Postgres and Redis: rustls on `aws-lc-rs`, against the operating
//! system's trust store or only the authority a setting names, and
//! why a handshake failed, in plain words.

use std::error::Error;
use std::sync::Arc;

use rustls::CertificateError;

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

/// The `rustls::Error` behind `error`, wherever in its chain it is: a
/// driver wraps it in its own error, and `std::io::Error` holds it
/// without giving it as a source.
fn tls_error<'e>(error: &'e (dyn Error + 'static)) -> Option<&'e rustls::Error> {
    let mut at = Some(error);
    while let Some(error) = at {
        if let Some(tls) = error.downcast_ref::<rustls::Error>() {
            return Some(tls);
        }
        if let Some(io) = error.downcast_ref::<std::io::Error>()
            && let Some(inner) = io.get_ref()
            && let Some(tls) = inner.downcast_ref::<rustls::Error>()
        {
            return Some(tls);
        }
        at = error.source();
    }
    None
}

/// Why a TLS handshake with `host` failed, for a person, when `error`
/// is rustls's: what's wrong with the server's certificate, in plain
/// words, and what to do. `root` is the authority's file `setting`
/// named (`rootCertificate`, `sslrootcert`), if one did. `None` when
/// rustls didn't give the error.
pub(crate) fn refusal(
    error: &(dyn Error + 'static),
    host: &str,
    root: Option<&str>,
    setting: &str,
) -> Option<String> {
    let host = host.trim_matches(['[', ']']);
    Some(match tls_error(error)? {
        rustls::Error::InvalidCertificate(certificate) => {
            refused_certificate(certificate, host, root, setting)
        }
        rustls::Error::InvalidMessage(_) => {
            "the server didn't answer in TLS: check that the port is one where it speaks TLS"
                .to_string()
        }
        rustls::Error::AlertReceived(alert) => format!(
            "the server ended the TLS handshake, saying `{alert:?}`: its log should say why"
        ),
        rustls::Error::PeerIncompatible(why) => format!(
            "the server and Skate have no TLS version or cipher in common ({why:?}): Skate speaks TLS 1.2 and 1.3, so check the server's TLS settings"
        ),
        other => format!("the TLS handshake failed: {other}"),
    })
}

/// What `certificate` says is wrong with the server's certificate.
fn refused_certificate(
    certificate: &CertificateError,
    host: &str,
    root: Option<&str>,
    setting: &str,
) -> String {
    let untrusted = || match root {
        None => format!(
            "the server's certificate isn't signed by an authority this machine trusts: if your own authority signed it, name that authority's certificate with `{setting}`"
        ),
        Some(path) => format!(
            "the server's certificate isn't signed by the authority in `{setting}` (`{path}`): name the certificate of the authority that signed the server's"
        ),
    };
    let elsewhere = format!(
        "connect to it by a name the certificate holds, or give the server a certificate for `{host}`"
    );
    let expired = "the server's certificate has expired: the server needs a new one, unless this machine's clock is wrong";
    let early = "the server's certificate isn't valid yet: check this machine's clock, or wait for the date the certificate starts";
    match certificate {
        CertificateError::UnknownIssuer => untrusted(),
        CertificateError::NotValidForNameContext { presented, .. } => {
            let names: Vec<String> = presented
                .iter()
                .filter_map(|name| host_name(name))
                .map(|name| format!("`{name}`"))
                .collect();
            if names.is_empty() {
                format!(
                    "the server's certificate names no host, so it isn't for `{host}`: {elsewhere}"
                )
            } else {
                format!(
                    "the server's certificate is for {}, not `{host}`: {elsewhere}",
                    listed(&names)
                )
            }
        }
        CertificateError::NotValidForName => {
            format!("the server's certificate isn't for `{host}`: {elsewhere}")
        }
        CertificateError::ExpiredContext { not_after, .. } => {
            match crate::timestamp::iso(seconds(not_after.as_secs())) {
                Ok(when) => format!(
                    "the server's certificate expired at {when}: the server needs a new one, unless this machine's clock is wrong"
                ),
                Err(_) => expired.to_string(),
            }
        }
        CertificateError::Expired => expired.to_string(),
        CertificateError::NotValidYetContext { not_before, .. } => {
            match crate::timestamp::iso(seconds(not_before.as_secs())) {
                Ok(when) => format!(
                    "the server's certificate isn't valid until {when}: check this machine's clock, or wait until then"
                ),
                Err(_) => early.to_string(),
            }
        }
        CertificateError::NotValidYet => early.to_string(),
        CertificateError::Revoked => {
            "the server's certificate has been revoked by the authority that signed it: the server needs a new one".to_string()
        }
        CertificateError::BadSignature => {
            "the server's certificate isn't signed by the key of the authority it names: the server's certificate chain is broken".to_string()
        }
        CertificateError::InvalidPurpose | CertificateError::InvalidPurposeContext { .. } => {
            "the server's certificate isn't one for a TLS server: give the server a certificate made for serving TLS".to_string()
        }
        // The platform's verifier on macOS gives most of its refusals as
        // text ending in the Security framework's code.
        CertificateError::Other(other) => {
            let text = other.to_string();
            match text.rsplit(": ").next().unwrap_or_default().trim() {
                // errSecNotTrusted, CSSMERR_TP_NOT_TRUSTED.
                "-67843" | "-2147409622" => untrusted(),
                // errSecCertificateExpired.
                "-67818" => expired.to_string(),
                // errSecCertificateNotValidYet.
                "-67819" => early.to_string(),
                _ => format!("the server's certificate was refused: {text}"),
            }
        }
        other => format!("the server's certificate was refused: {other:?}"),
    }
}

/// A host a certificate names, from the form webpki gives it in
/// (`DnsName("cache.example.com")`, `IpAddress(10.0.0.5)`); `None` for
/// a name that isn't a host, such as a URI.
fn host_name(presented: &str) -> Option<&str> {
    if let Some(name) = presented.strip_prefix("DnsName(\"") {
        return name.strip_suffix("\")");
    }
    presented.strip_prefix("IpAddress(")?.strip_suffix(')')
}

/// Whole seconds since 1970 as a `Timestamp`'s microseconds.
fn seconds(seconds: u64) -> i64 {
    i64::try_from(seconds)
        .unwrap_or(i64::MAX)
        .saturating_mul(1_000_000)
}

/// "`a`", "`a` and `b`", "`a`, `b` and `c`".
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::{ServerName, UnixTime};
    use std::time::Duration;

    /// What a client is told when rustls refuses `certificate`, wrapped
    /// as a socket's read gives it.
    fn told(certificate: CertificateError, root: Option<&str>) -> String {
        let error = std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            rustls::Error::InvalidCertificate(certificate),
        );
        refusal(&error, "127.0.0.1", root, "rootCertificate").expect("rustls's error")
    }

    /// An authority the trust store doesn't know reads the same from
    /// webpki and from macOS's verifier, whose code is in its text; with
    /// `rootCertificate` given, the message names that file instead.
    #[test]
    fn an_unknown_authority_says_to_name_one() {
        let untrusted = "the server's certificate isn't signed by an authority this machine trusts: if your own authority signed it, name that authority's certificate with `rootCertificate`";
        assert_eq!(told(CertificateError::UnknownIssuer, None), untrusted);
        let apple = CertificateError::Other(rustls::OtherError(Arc::new(std::io::Error::other(
            "“localhost” certificate is not trusted: -67843",
        ))));
        assert_eq!(told(apple, None), untrusted);
        assert_eq!(
            told(CertificateError::UnknownIssuer, Some("certs/ca.pem")),
            "the server's certificate isn't signed by the authority in `rootCertificate` (`certs/ca.pem`): name the certificate of the authority that signed the server's"
        );
    }

    /// The names the certificate holds, as hosts, against the one
    /// connected to; a name that isn't a host is left out.
    #[test]
    fn a_certificate_for_another_name_says_which_names_it_holds() {
        let names = |presented: &[&str]| CertificateError::NotValidForNameContext {
            expected: ServerName::try_from("127.0.0.1").expect("a name"),
            presented: presented.iter().map(|name| name.to_string()).collect(),
        };
        let elsewhere = "connect to it by a name the certificate holds, or give the server a certificate for `127.0.0.1`";
        assert_eq!(
            told(names(&["DnsName(\"localhost\")"]), None),
            format!("the server's certificate is for `localhost`, not `127.0.0.1`: {elsewhere}")
        );
        assert_eq!(
            told(
                names(&[
                    "DnsName(\"cache.example.com\")",
                    "UniformResourceIdentifier(\"spiffe://cache\")",
                    "IpAddress(10.0.0.5)",
                    "DnsName(\"*.cache.example.com\")",
                ]),
                None
            ),
            format!(
                "the server's certificate is for `cache.example.com`, `10.0.0.5` and `*.cache.example.com`, not `127.0.0.1`: {elsewhere}"
            )
        );
        assert_eq!(
            told(names(&[]), None),
            format!(
                "the server's certificate names no host, so it isn't for `127.0.0.1`: {elsewhere}"
            )
        );
        assert_eq!(
            told(CertificateError::NotValidForName, None),
            format!("the server's certificate isn't for `127.0.0.1`: {elsewhere}")
        );
    }

    /// A certificate out of its dates says which, and when.
    #[test]
    fn a_certificate_out_of_its_dates_says_when() {
        let at = |seconds| UnixTime::since_unix_epoch(Duration::from_secs(seconds));
        assert_eq!(
            told(
                CertificateError::ExpiredContext {
                    time: at(1_767_225_601),
                    not_after: at(1_767_225_600),
                },
                None
            ),
            "the server's certificate expired at 2026-01-01T00:00:00Z: the server needs a new one, unless this machine's clock is wrong"
        );
        assert_eq!(
            told(
                CertificateError::NotValidYetContext {
                    time: at(1_767_225_600),
                    not_before: at(1_767_312_000),
                },
                None
            ),
            "the server's certificate isn't valid until 2026-01-02T00:00:00Z: check this machine's clock, or wait until then"
        );
        assert_eq!(
            told(CertificateError::Revoked, None),
            "the server's certificate has been revoked by the authority that signed it: the server needs a new one"
        );
    }

    /// A server that answers with something other than TLS, as a plain
    /// server's error reply is, says to check the port.
    #[test]
    fn an_answer_that_isnt_tls_says_to_check_the_port() {
        let error = std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            rustls::Error::InvalidMessage(rustls::InvalidMessage::InvalidContentType),
        );
        assert_eq!(
            refusal(&error, "cache.example.com", None, "rootCertificate").as_deref(),
            Some("the server didn't answer in TLS: check that the port is one where it speaks TLS")
        );
    }

    /// The error is found however deep a driver wraps it, and one that
    /// isn't rustls's is left to the caller.
    #[test]
    fn the_refusal_is_found_inside_a_drivers_error() {
        #[derive(Debug)]
        struct Driver(std::io::Error);
        impl std::fmt::Display for Driver {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("error performing TLS handshake")
            }
        }
        impl Error for Driver {
            fn source(&self) -> Option<&(dyn Error + 'static)> {
                Some(&self.0)
            }
        }
        let wrapped = Driver(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer),
        ));
        assert_eq!(
            refusal(&wrapped, "db.example.com", None, "sslrootcert").as_deref(),
            Some(
                "the server's certificate isn't signed by an authority this machine trusts: if your own authority signed it, name that authority's certificate with `sslrootcert`"
            )
        );
        let plain = std::io::Error::other("connection reset");
        assert_eq!(refusal(&plain, "db.example.com", None, "sslrootcert"), None);
    }
}
