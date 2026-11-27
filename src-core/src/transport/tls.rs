//! TLS identity and trust for LAN links: a self-signed certificate per
//! device, pinned by its SHA-256 fingerprint. All cryptography is rustls and
//! ring; this file only compares fingerprints and formats the pairing code.

use std::fmt;
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, ring, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig,
    SignatureScheme,
};

/// Our verifiers ignore the name; rustls still needs one to send.
pub(crate) const SERVER_NAME: &str = "pastevia";

/// A device's certificate and key, generated in memory (PV-09 stores it).
pub struct Identity {
    pub(crate) cert: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
}

impl Identity {
    pub fn generate() -> Self {
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .expect("ring generates P-256 keys");
        let cert = rcgen::CertificateParams::new(vec![SERVER_NAME.to_owned()])
            .expect("fixed name is valid")
            .self_signed(&key)
            .expect("self-signing a fresh key succeeds");
        Self {
            cert: cert.der().clone(),
            key: PrivatePkcs8KeyDer::from(key.serialize_der()),
        }
    }

    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of(&self.cert)
    }

    pub(crate) fn key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(self.key.clone_key())
    }
}

/// SHA-256 of a certificate's DER. Debug hides the bytes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    pub fn of(cert_der: &[u8]) -> Self {
        let d = ::ring::digest::digest(&::ring::digest::SHA256, cert_der);
        Self(d.as_ref().try_into().expect("SHA-256 is 32 bytes"))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fingerprint(..)")
    }
}

/// Which peer certificates a link accepts. Pairing accepts any certificate
/// (with proof of its key) so the users can compare the pairing code.
/// Crate-private: outside code can build pinned configs only (`Tls::pinned`);
/// pairing mode is reachable only through the pairing types in `ws.rs`.
#[derive(Clone, Debug)]
pub(crate) enum Trust {
    Pinned(Vec<Fingerprint>),
    Pairing,
}

/// Client and server configs for one identity and trust rule.
pub struct Tls {
    client: Arc<ClientConfig>,
    server: Arc<ServerConfig>,
}

impl Tls {
    /// Configs that accept only the listed peer certificates.
    pub fn pinned(identity: &Identity, peers: Vec<Fingerprint>) -> Self {
        Self::new(identity, Trust::Pinned(peers))
    }

    pub(crate) fn new(identity: &Identity, trust: Trust) -> Self {
        let verifier = Arc::new(Verifier::new(trust));
        let provider = Arc::new(ring::default_provider());
        let client = ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("ring supports TLS 1.3")
            .dangerous()
            .with_custom_certificate_verifier(verifier.clone())
            .with_client_auth_cert(vec![identity.cert.clone()], identity.key())
            .expect("generated key matches its certificate");
        let mut server = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("ring supports TLS 1.3")
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![identity.cert.clone()], identity.key())
            .expect("generated key matches its certificate");
        server.max_early_data_size = 0;
        Self {
            client: Arc::new(client),
            server: Arc::new(server),
        }
    }

    pub(crate) fn client(&self) -> Arc<ClientConfig> {
        self.client.clone()
    }

    pub(crate) fn server(&self) -> Arc<ServerConfig> {
        self.server.clone()
    }
}

/// The fingerprint of the peer's end-entity certificate, if it sent one.
pub(crate) fn peer_fingerprint(certs: Option<&[CertificateDer<'_>]>) -> Option<Fingerprint> {
    certs?.first().map(|c| Fingerprint::of(c))
}

/// Checks the certificate against `Trust`; the TLS 1.3 signature check that
/// proves the peer holds the key is rustls' own.
#[derive(Debug)]
pub(crate) struct Verifier {
    trust: Trust,
    algs: WebPkiSupportedAlgorithms,
}

impl Verifier {
    pub(crate) fn new(trust: Trust) -> Self {
        Self {
            trust,
            algs: ring::default_provider().signature_verification_algorithms,
        }
    }

    fn check(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
    ) -> Result<(), Error> {
        let ok = intermediates.is_empty()
            && match &self.trust {
                Trust::Pinned(pins) => pins.contains(&Fingerprint::of(end_entity)),
                Trust::Pairing => true,
            };
        if ok {
            Ok(())
        } else {
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
        }
    }

    fn tls12() -> Result<HandshakeSignatureValid, Error> {
        // Unreachable: both configs offer TLS 1.3 only.
        Err(Error::General("TLS 1.2 is not supported".into()))
    }

    fn tls13(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        self.check(end_entity, intermediates)
            .map(|()| ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Self::tls12()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.tls13(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}

impl ClientCertVerifier for Verifier {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        self.check(end_entity, intermediates)
            .map(|()| ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Self::tls12()
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.tls13(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::UnixTime;

    #[test]
    fn fingerprint_is_stable_and_differs() {
        let (a, b) = (Identity::generate(), Identity::generate());
        assert_eq!(a.fingerprint(), a.fingerprint());
        assert_ne!(a.fingerprint(), b.fingerprint());
        assert_eq!(a.fingerprint(), Fingerprint::of(&a.cert));
        assert_eq!(format!("{:?}", a.fingerprint()), "Fingerprint(..)");
    }

    #[test]
    fn pinned_verifier_accepts_only_listed() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let pinned = Verifier::new(Trust::Pinned(vec![a.fingerprint()]));
        let now = UnixTime::now();
        assert!(pinned.verify_client_cert(&a.cert, &[], now).is_ok());
        assert!(pinned.verify_client_cert(&b.cert, &[], now).is_err());
        let name = ServerName::try_from(SERVER_NAME).unwrap();
        assert!(
            pinned
                .verify_server_cert(&a.cert, &[], &name, &[], now)
                .is_ok()
        );
        assert!(
            pinned
                .verify_server_cert(&b.cert, &[], &name, &[], now)
                .is_err()
        );
        let pairing = Verifier::new(Trust::Pairing);
        assert!(pairing.verify_client_cert(&b.cert, &[], now).is_ok());
    }

    #[test]
    fn verifier_refuses_intermediates() {
        let a = Identity::generate();
        let v = Verifier::new(Trust::Pairing);
        let chain = [a.cert.clone()];
        assert!(
            v.verify_client_cert(&a.cert, &chain, UnixTime::now())
                .is_err()
        );
    }

    #[test]
    fn configs_are_tls13_only_without_early_data() {
        let t = Tls::pinned(&Identity::generate(), vec![]);
        assert_eq!(t.server().max_early_data_size, 0);
        assert!(!t.client().enable_early_data);
        let v = Verifier::new(Trust::Pairing);
        assert!(ClientCertVerifier::client_auth_mandatory(&v));
    }
}
