use std::fmt;
use std::sync::Arc;

use rustls::client::Resumption;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, ring, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::NoServerSessionStorage;
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::sign::CertifiedKey;

use crate::StoreError;
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, ServerConfig,
    SignatureScheme,
};

pub const SERVER_NAME: &str = "pastevia";

pub struct Identity {
    pub cert: CertificateDer<'static>,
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

    pub fn device_id(&self) -> String {
        self.fingerprint().device_id()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for part in [self.cert.as_ref(), self.key.secret_pkcs8_der()] {
            let len = u16::try_from(part.len()).expect("cert and key fit in u16");
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(part);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, StoreError> {
        fn take<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8], StoreError> {
            let (len, tail) = rest.split_at_checked(2).ok_or(StoreError::Corrupt)?;
            let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
            let (part, tail) = tail.split_at_checked(len).ok_or(StoreError::Corrupt)?;
            *rest = tail;
            Ok(part)
        }
        let mut rest = bytes;
        let cert = CertificateDer::from(take(&mut rest)?.to_vec());
        let key = PrivatePkcs8KeyDer::from(take(&mut rest)?.to_vec());
        if !rest.is_empty() {
            return Err(StoreError::Corrupt);
        }
        CertifiedKey::from_der(
            vec![cert.clone()],
            PrivateKeyDer::Pkcs8(key.clone_key()),
            &ring::default_provider(),
        )
        .map_err(|_| StoreError::Corrupt)?;
        Ok(Self { cert, key })
    }

    pub fn key(&self) -> PrivateKeyDer<'static> {
        PrivateKeyDer::Pkcs8(self.key.clone_key())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Fingerprint(pub [u8; 32]);

impl Fingerprint {
    pub fn of(cert_der: &[u8]) -> Self {
        let d = ::ring::digest::digest(&::ring::digest::SHA256, cert_der);
        Self(d.as_ref().try_into().expect("SHA-256 is 32 bytes"))
    }

    pub fn device_id(&self) -> String {
        self.0[..16].iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn from_hex(s: &str) -> Option<Self> {
        let digits = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
        if s.len() != 64 || !s.bytes().all(digits) {
            return None;
        }
        let mut out = [0; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Self(out))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fingerprint(..)")
    }
}

pub trait PinSet: Send + Sync + fmt::Debug + 'static {
    fn contains(&self, fp: &Fingerprint) -> bool;
}

pub type Pins = Arc<dyn PinSet>;

#[derive(Clone, Debug)]
pub enum Trust {
    Pinned(Pins),
    Pairing,
    Exact(Fingerprint),
}

pub struct Tls {
    client: Arc<ClientConfig>,
    server: Arc<ServerConfig>,
    peers: Option<Pins>,
}

impl Tls {
    pub fn pinned(identity: &Identity, peers: impl PinSet) -> Self {
        Self::new(identity, Trust::Pinned(Arc::new(peers)))
    }

    pub fn new(identity: &Identity, trust: Trust) -> Self {
        let peers = match &trust {
            Trust::Pinned(p) => Some(p.clone()),
            Trust::Pairing | Trust::Exact(_) => None,
        };
        let verifier = Arc::new(Verifier::new(trust));
        let provider = Arc::new(ring::default_provider());
        let mut client = ClientConfig::builder_with_provider(provider.clone())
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
        client.resumption = Resumption::disabled();
        server.session_storage = Arc::new(NoServerSessionStorage {});
        server.send_tls13_tickets = 0;
        Self {
            client: Arc::new(client),
            server: Arc::new(server),
            peers,
        }
    }

    pub fn peers(&self) -> Option<Pins> {
        self.peers.clone()
    }

    pub fn client(&self) -> Arc<ClientConfig> {
        self.client.clone()
    }

    pub fn server(&self) -> Arc<ServerConfig> {
        self.server.clone()
    }
}

pub fn relay_client(identity: &Identity, pin: Fingerprint, alpn: &[u8]) -> Arc<ClientConfig> {
    let mut client = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("ring supports TLS 1.3")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Verifier::new(Trust::Exact(pin))))
        .with_client_auth_cert(vec![identity.cert.clone()], identity.key())
        .expect("generated key matches its certificate");
    client.resumption = Resumption::disabled();
    client.alpn_protocols = vec![alpn.to_vec()];
    Arc::new(client)
}

pub fn peer_fingerprint(certs: Option<&[CertificateDer<'_>]>) -> Option<Fingerprint> {
    certs?.first().map(|c| Fingerprint::of(c))
}

#[derive(Debug)]
pub struct Verifier {
    trust: Trust,
    algs: WebPkiSupportedAlgorithms,
}

impl Verifier {
    pub fn new(trust: Trust) -> Self {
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
                Trust::Exact(pin) => *pin == Fingerprint::of(end_entity),
            };
        if ok {
            Ok(())
        } else {
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer))
        }
    }

    fn tls12() -> Result<HandshakeSignatureValid, Error> {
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

    #[derive(Debug)]
    struct Listed(Vec<Fingerprint>);

    impl PinSet for Listed {
        fn contains(&self, fp: &Fingerprint) -> bool {
            self.0.contains(fp)
        }
    }

    fn pins(fps: &[Fingerprint]) -> Listed {
        Listed(fps.to_vec())
    }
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
    fn device_id_is_32_hex_and_differs() {
        let (a, b) = (Identity::generate(), Identity::generate());
        assert!(crate::is_device_id(&a.device_id()));
        assert_ne!(a.device_id(), b.device_id());
        assert_eq!(a.device_id(), a.fingerprint().device_id());
    }

    #[test]
    fn pinned_verifier_accepts_only_listed() {
        let (a, b) = (Identity::generate(), Identity::generate());
        let pinned = Verifier::new(Trust::Pinned(Arc::new(pins(&[a.fingerprint()]))));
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
    fn pinned_tls_lends_its_pin_set() {
        let a = Identity::generate();
        let pinned = Tls::pinned(&a, pins(&[a.fingerprint()]));
        assert!(pinned.peers().unwrap().contains(&a.fingerprint()));
        assert!(Tls::new(&a, Trust::Pairing).peers().is_none());
    }

    #[test]
    fn configs_are_tls13_only_without_early_data() {
        let t = Tls::pinned(&Identity::generate(), pins(&[]));
        assert_eq!(t.server().max_early_data_size, 0);
        assert_eq!(t.server().send_tls13_tickets, 0);
        assert!(!t.client().enable_early_data);
        let v = Verifier::new(Trust::Pairing);
        assert!(ClientCertVerifier::client_auth_mandatory(&v));
    }
}
