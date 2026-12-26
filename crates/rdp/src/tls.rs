//! Only an unknown issuer can trigger the one-connection trust prompt.
//! TLS verifies the signature before we offer the leaf fingerprint. No RDP
//! authentication or application traffic is allowed until consent.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, Error, SignatureScheme};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, client::TlsStream};
use x509_cert::Certificate;
use x509_cert::der::Decode;
use x509_cert::der::oid::db::rfc5280::ID_KP_SERVER_AUTH;
use x509_cert::ext::pkix::ExtendedKeyUsage;

use crate::Failure;

#[derive(Debug)]
struct Verifier {
    system: rustls_platform_verifier::Verifier,
    needs_prompt: AtomicBool,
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
        match self.system.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer)) => {
                let parsed = rustls::server::ParsedCertificate::try_from(end_entity)?;
                rustls::client::verify_server_name(&parsed, server_name)?;
                let leaf = decode(end_entity)?;
                // Some platforms stop checking at the first trust failure.
                // Never offer a certificate explicitly restricted to other uses.
                if let Some((_, purposes)) = leaf
                    .tbs_certificate
                    .get::<ExtendedKeyUsage>()
                    .map_err(|_| Error::InvalidCertificate(CertificateError::BadEncoding))?
                    && !purposes.0.contains(&ID_KP_SERVER_AUTH)
                {
                    return Err(Error::InvalidCertificate(CertificateError::InvalidPurpose));
                }
                let validity = leaf.tbs_certificate.validity;
                if now.as_secs() < validity.not_before.to_unix_duration().as_secs() {
                    return Err(Error::InvalidCertificate(CertificateError::NotValidYet));
                }
                if now.as_secs() > validity.not_after.to_unix_duration().as_secs() {
                    return Err(Error::InvalidCertificate(CertificateError::Expired));
                }
                self.needs_prompt.store(true, Ordering::Release);
                Ok(ServerCertVerified::assertion())
            }
            result => result,
        }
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
    pub stream: TlsStream<TcpStream>,
    pub public_key: Vec<u8>,
    pub prompt: Option<String>,
}

pub(super) async fn upgrade(tcp: TcpStream, host: &str) -> Result<Transport, Failure> {
    #[allow(
        deprecated,
        reason = "use the project's ring provider, as in sync (D4)"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(Verifier {
        system: rustls_platform_verifier::Verifier::new(provider.clone())
            .map_err(|_| Failure::Unavailable)?,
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
        .map_err(|_| Failure::Certificate)?;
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
