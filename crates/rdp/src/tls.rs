//! A pre-supplied SHA-256 authenticates the exact leaf for one connection.
//! Only a name-matching leaf with an unknown issuer can trigger a prompt.
//! TLS still verifies possession of the private key before any RDP login.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio_rustls::{TlsConnector, client::TlsStream};
use x509_cert::Certificate;
use x509_cert::der::Decode;
use x509_cert::der::oid::db::rfc5280::ID_KP_SERVER_AUTH;
use x509_cert::ext::pkix::{BasicConstraints, ExtendedKeyUsage, SubjectAltName};

use crate::{Failure, Socket};

#[derive(Debug)]
struct Verifier {
    system: rustls_platform_verifier::Verifier,
    expected: Option<[u8; 32]>,
    needs_prompt: AtomicBool,
}

// A standalone Windows RDP listener can generate a self-issued server
// certificate with no SAN. The independently obtained pin is its identity.
// Never use CN as a DNS name or turn a conflicting SAN into a match.
fn standalone_listener(leaf: &Certificate, intermediates: &[CertificateDer<'_>]) -> bool {
    let cert = &leaf.tbs_certificate;
    intermediates.is_empty()
        && cert.issuer == cert.subject
        && matches!(cert.get::<SubjectAltName>(), Ok(None))
        && matches!(
            cert.get::<BasicConstraints>(),
            Ok(None) | Ok(Some((_, BasicConstraints { ca: false, .. })))
        )
        && matches!(cert.get::<ExtendedKeyUsage>(), Ok(Some((_, usage))) if usage.0.contains(&ID_KP_SERVER_AUTH))
}

fn check_leaf(leaf: &Certificate, now: UnixTime) -> Result<(), Error> {
    let cert = &leaf.tbs_certificate;
    if let Some((_, purposes)) = cert
        .get::<ExtendedKeyUsage>()
        .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?
        && !purposes.0.contains(&ID_KP_SERVER_AUTH)
    {
        return Err(Error::InvalidCertificate(CertificateError::InvalidPurpose));
    }
    let validity = cert.validity;
    if now.as_secs() < validity.not_before.to_unix_duration().as_secs() {
        return Err(Error::InvalidCertificate(CertificateError::NotValidYet));
    }
    if now.as_secs() > validity.not_after.to_unix_duration().as_secs() {
        return Err(Error::InvalidCertificate(CertificateError::Expired));
    }
    Ok(())
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if let Some(expected) = self.expected {
            let actual: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
            if actual != expected {
                return Err(Error::InvalidCertificate(
                    CertificateError::ApplicationVerificationFailure,
                ));
            }
        }
        let result = self.system.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        );
        match &result {
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer)) => {}
            Err(Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) if self.expected.is_some() => {}
            _ => return result,
        }
        let parsed = rustls::server::ParsedCertificate::try_from(end_entity)?;
        let leaf = decode(end_entity)?;
        check_leaf(&leaf, now)?;
        if self.expected.is_some() && standalone_listener(&leaf, intermediates) {
            return Ok(ServerCertVerified::assertion());
        }
        if !matches!(
            result,
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
        ) {
            return result;
        }
        rustls::client::verify_server_name(&parsed, server_name)?;
        self.needs_prompt
            .store(self.expected.is_none(), Ordering::Release);
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.system.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.system.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.system.supported_verify_schemes()
    }
}

fn decode(der: &CertificateDer<'_>) -> Result<Certificate, Error> {
    Certificate::from_der(der.as_ref())
        .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))
}

pub(super) struct Transport {
    pub stream: TlsStream<Socket>,
    pub public_key: Vec<u8>,
    pub prompt: Option<String>,
}

// tokio-rustls wraps rustls errors in io::Error. Only expose categories:
// never display peer-supplied names, certificate contents or raw OS errors.
fn handshake_failure(error: std::io::Error) -> Failure {
    use CertificateError as Cert;
    use std::io::ErrorKind;
    match error.get_ref().and_then(|e| e.downcast_ref::<Error>()) {
        Some(Error::InvalidCertificate(reason)) => match reason {
            Cert::NotValidForName | Cert::NotValidForNameContext { .. } => Failure::CertificateName,
            Cert::Expired
            | Cert::ExpiredContext { .. }
            | Cert::NotValidYet
            | Cert::NotValidYetContext { .. } => Failure::CertificateTime,
            Cert::InvalidPurpose | Cert::InvalidPurposeContext { .. } => {
                Failure::CertificatePurpose
            }
            Cert::Revoked => Failure::CertificateRevoked,
            Cert::ApplicationVerificationFailure => Failure::CertificatePinMismatch,
            _ => Failure::Certificate,
        },
        Some(Error::NoCertificatesPresented) => Failure::Certificate,
        Some(_) => Failure::TlsHandshake,
        None => match error.kind() {
            ErrorKind::TimedOut => Failure::Timeout,
            ErrorKind::InvalidData => Failure::TlsHandshake,
            _ => Failure::Network,
        },
    }
}

pub(super) async fn upgrade(
    tcp: Socket,
    host: &str,
    expected: Option<[u8; 32]>,
) -> Result<Transport, Failure> {
    #[allow(
        deprecated,
        reason = "use the project's ring provider, as in sync (D4)"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(Verifier {
        system: rustls_platform_verifier::Verifier::new(provider.clone())
            .map_err(|_| Failure::Unavailable)?,
        expected,
        needs_prompt: AtomicBool::new(false),
    });
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| Failure::Unavailable)?
        .dangerous()
        .with_custom_certificate_verifier(verifier.clone())
        .with_no_client_auth();
    let name = ServerName::try_from(host.to_owned()).map_err(|_| Failure::InvalidAddress)?;
    let stream = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(handshake_failure)?;
    let cert = stream
        .get_ref()
        .1
        .peer_certificates()
        .and_then(|chain| chain.first())
        .ok_or(Failure::Certificate)?;
    let public_key = decode(cert)
        .map_err(|_| Failure::Certificate)?
        .tbs_certificate
        .subject_public_key_info
        .subject_public_key
        .as_bytes()
        .ok_or(Failure::Certificate)?
        .to_owned();
    let prompt = verifier.needs_prompt.load(Ordering::Acquire).then(|| {
        Sha256::digest(cert.as_ref())
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":")
    });
    Ok(Transport {
        stream,
        public_key,
        prompt,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Error as IoError, ErrorKind};

    #[test]
    fn handshake_errors_keep_network_tls_and_certificate_rejections_distinct() {
        let classify =
            |error: Error| handshake_failure(IoError::new(ErrorKind::InvalidData, error));
        assert_eq!(
            handshake_failure(ErrorKind::UnexpectedEof.into()),
            Failure::Network
        );
        assert_eq!(
            handshake_failure(ErrorKind::TimedOut.into()),
            Failure::Timeout
        );
        assert_eq!(
            classify(Error::General("negotiation".into())),
            Failure::TlsHandshake
        );
        assert_eq!(
            classify(Error::NoCertificatesPresented),
            Failure::Certificate
        );
        for (error, expected) in [
            (CertificateError::Revoked, Failure::CertificateRevoked),
            (CertificateError::NotValidForName, Failure::CertificateName),
            (CertificateError::Expired, Failure::CertificateTime),
            (CertificateError::NotValidYet, Failure::CertificateTime),
            (
                CertificateError::InvalidPurpose,
                Failure::CertificatePurpose,
            ),
            (CertificateError::BadEncoding, Failure::Certificate),
        ] {
            assert_eq!(classify(Error::InvalidCertificate(error)), expected);
        }
    }
}
