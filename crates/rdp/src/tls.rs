//! An unknown issuer or a standalone listener without a SAN requires
//! explicit fingerprint confirmation or a saved pin.
//! TLS still verifies possession of the private key before any RDP login.

use std::sync::{Arc, OnceLock};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio_rustls::{TlsConnector, client::TlsStream};
use x509_cert::Certificate;
use x509_cert::der::Decode;
use x509_cert::der::oid::db::rfc5280::ID_KP_SERVER_AUTH;
use x509_cert::ext::pkix::{BasicConstraints, ExtendedKeyUsage, SubjectAltName};

use crate::{CertificateReason, Failure, Socket};

#[cfg(target_os = "macos")]
mod apple;

#[derive(Debug)]
struct Verifier {
    system: rustls_platform_verifier::Verifier,
    expected: Option<[u8; 32]>,
    // Set on this handshake only, before any RDP credentials are supplied.
    prompt: OnceLock<CertificateReason>,
}

// A standalone Windows RDP listener can generate a self-issued server
// certificate with no SAN. The independently obtained pin is its identity.
// Never use CN as a DNS name or turn a conflicting SAN into a match.
fn self_issued_listener(leaf: &Certificate, intermediates: &[CertificateDer<'_>]) -> bool {
    let cert = &leaf.tbs_certificate;
    intermediates.is_empty()
        && cert.issuer == cert.subject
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

// A self-issued name is not proof of a self-signature. Check the original
// certificate as a TLS server against its own public key, with no other
// possible path. The caller has already checked the address and dates.
#[cfg(any(test, target_os = "macos"))]
fn verify_signed_listener(
    der: &CertificateDer<'_>,
    parsed: &rustls::server::ParsedCertificate<'_>,
    leaf: &Certificate,
    now: UnixTime,
) -> Result<(), Error> {
    use x509_cert::ext::pkix::KeyUsage;

    let cert = &leaf.tbs_certificate;
    let can_sign = match cert.get::<KeyUsage>() {
        Ok(None) => true,
        Ok(Some((_, usage))) => usage.digital_signature() && !usage.key_cert_sign(),
        Err(_) => false,
    };
    if !can_sign
        || cert.issuer != cert.subject
        || !matches!(cert.get::<SubjectAltName>(), Ok(Some(_)))
        || !matches!(
            cert.get::<BasicConstraints>(),
            Ok(None) | Ok(Some((_, BasicConstraints { ca: false, .. })))
        )
    {
        return Err(Error::InvalidCertificate(CertificateError::InvalidPurpose));
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.clone())?;
    #[allow(deprecated, reason = "use the same ring provider as the handshake")]
    let provider = rustls::crypto::ring::default_provider();
    rustls::client::verify_server_cert_signed_by_trust_anchor(
        parsed,
        &roots,
        &[],
        now,
        provider.signature_verification_algorithms.all,
    )
}

// On macOS rustls-platform-verifier reports a missing issuer as UnknownIssuer
// but a complete chain to an untrusted root as Other. Recover the exact
// OSStatus from Security.framework, never from a localized error string.
#[cfg(target_os = "macos")]
fn apple_untrusted_root(
    der: &CertificateDer<'_>,
    intermediates: &[CertificateDer<'_>],
    name: &ServerName<'_>,
    ocsp: &[u8],
    reason: CertificateReason,
) -> Option<CertificateReason> {
    use security_framework::{
        certificate::SecCertificate,
        policy::SecPolicy,
        secure_transport::SslProtocolSide,
        trust::{SecTrust, TrustOptions},
    };
    use security_framework_sys::base::errSecNotTrusted;

    let certificates = std::iter::once(der)
        .chain(intermediates)
        .map(|cert| SecCertificate::from_der(cert.as_ref()))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    let make_trust = |hostname: Option<&str>| {
        let policy = SecPolicy::create_ssl(SslProtocolSide::SERVER, hostname);
        let mut trust = SecTrust::create_with_certificates(&certificates, &[policy]).ok()?;
        trust.set_network_fetch_allowed(false).ok()?;
        if !ocsp.is_empty() {
            trust.set_trust_ocsp_response(std::iter::once(ocsp)).ok()?;
        }
        Some(trust)
    };
    let host = name.to_str();
    let mut trust = make_trust(Some(host.as_ref()))?;
    let error = trust.evaluate_with_error().err()?;
    let status = i32::try_from(error.code()).ok()?;
    // Security.framework's errSecCertificateValidityPeriodTooLong (SecBase.h).
    const VALIDITY_PERIOD_TOO_LONG: i32 = -67901;
    if status != errSecNotTrusted && status != VALIDITY_PERIOD_TOO_LONG {
        return None;
    }
    // The highest-priority OSStatus can hide a second reason. Limit the
    // extra pin path to exactly the two recoverable leaf failures.
    if reason == CertificateReason::UnknownIssuer
        && intermediates.is_empty()
        && ocsp.is_empty()
        && apple::only_untrusted_long_leaf(&trust)
    {
        return Some(CertificateReason::LongValidity);
    }
    if status != errSecNotTrusted {
        return None;
    }
    // errSecNotTrusted alone is ambiguous. Require SSL policy to pass
    // again on this trust object. The RDP decision covers only the leaf.
    if reason == CertificateReason::MissingSan {
        // Only the isolated, self-issued listener qualifies for this case.
        let [listener] = certificates.as_slice() else {
            return None;
        };
        trust = make_trust(None)?;
        trust
            .set_anchor_certificates(std::slice::from_ref(listener))
            .ok()?;
        trust.set_trust_anchor_certificates_only(true).ok()?;
    } else {
        // Keep hostname and chain checks. macOS can now use a properly
        // self-signed root without making arbitrary intermediates anchors.
        trust.set_options(TrustOptions::IMPLICIT_ANCHORS).ok()?;
    }
    trust.evaluate_with_error().ok()?;
    Some(reason)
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
        let Err(Error::InvalidCertificate(reason)) = &result else {
            return result;
        };
        match reason {
            CertificateError::UnknownIssuer
            | CertificateError::NotValidForName
            | CertificateError::NotValidForNameContext { .. } => {}
            #[cfg(target_os = "macos")]
            CertificateError::Other(_) => {}
            _ => return result,
        }
        let parsed = rustls::server::ParsedCertificate::try_from(end_entity)?;
        let leaf = decode(end_entity)?;
        check_leaf(&leaf, now)?;
        let standalone = self_issued_listener(&leaf, intermediates);
        let no_san = standalone && matches!(leaf.tbs_certificate.get::<SubjectAltName>(), Ok(None));
        if !no_san {
            if matches!(
                reason,
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. }
            ) {
                return result;
            }
            rustls::client::verify_server_name(&parsed, server_name)?;
        }
        let prompt = if no_san {
            CertificateReason::MissingSan
        } else {
            CertificateReason::UnknownIssuer
        };
        #[cfg(target_os = "macos")]
        let prompt = if matches!(reason, CertificateError::Other(_)) {
            let Some(prompt) = apple_untrusted_root(
                end_entity,
                intermediates,
                server_name,
                ocsp_response,
                prompt,
            ) else {
                return result;
            };
            if prompt == CertificateReason::LongValidity {
                verify_signed_listener(end_entity, &parsed, &leaf, now)?;
            }
            prompt
        } else {
            prompt
        };
        if self.expected.is_none() {
            self.prompt
                .set(prompt)
                .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?;
        }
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
    pub prompt: Option<([u8; 32], CertificateReason)>,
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
        prompt: OnceLock::new(),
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
    let prompt = verifier
        .prompt
        .get()
        .map(|&reason| (Sha256::digest(cert.as_ref()).into(), reason));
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
    fn long_listener_must_be_a_server_signed_with_its_own_key() {
        use rcgen::{CertificateParams, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose};

        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(vec!["listener.invalid".into()]).unwrap();
        params.insert_extended_key_usage(ExtendedKeyUsagePurpose::ServerAuth);
        let now = time::OffsetDateTime::now_utc();
        params.not_before = now - time::Duration::days(1);
        params.not_after = now + time::Duration::days(3650);
        let check = |der: &CertificateDer<'_>| {
            let parsed = rustls::server::ParsedCertificate::try_from(der).unwrap();
            verify_signed_listener(der, &parsed, &decode(der).unwrap(), UnixTime::now())
        };
        let valid = params.clone().self_signed(&key).unwrap();
        check(valid.der()).unwrap();

        let mut invalid = valid.der().to_vec();
        *invalid.last_mut().unwrap() ^= 1;
        assert!(check(&CertificateDer::from(invalid)).is_err());
        let mut ca = params.clone();
        ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        assert!(check(ca.self_signed(&key).unwrap().der()).is_err());
        params.key_usages = vec![KeyUsagePurpose::KeyEncipherment];
        assert!(check(params.self_signed(&key).unwrap().der()).is_err());
    }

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
