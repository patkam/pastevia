use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use rustls::ClientConfig;
use rustls::client::Resumption;
use rustls::client::danger::ServerCertVerifier;
use rustls::crypto::ring;
use rustls::pki_types::ServerName;
use serde::Deserialize;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;

use crate::settings::{Relay, relay_input};
use crate::transport::{Fingerprint, Identity};

pub const OFFLINE: &str = "account server unreachable";
pub const PROTOCOL: &str = "account server answered wrongly";
pub const NO_ACCOUNT: &str = "no-account";
pub const NO_DEVICE: &str = "no-device";
pub const ALREADY_IN: &str = "already-signed-in";
pub const NO_LOGIN: &str = "no-login";

const CALL_LIMIT: Duration = Duration::from_secs(15);
const MAX_ANSWER: usize = 64 * 1024;
const MAX_DEVICES: usize = 64;
const MAX_NAME: usize = 64;
const NAMELESS: &str = "Pastevia";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub fingerprint: Fingerprint,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overview {
    pub devices: Vec<Listed>,
    pub relay: Relay,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    pub id: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginState {
    Pending,
    Done,
    Failed(String),
}

#[derive(Clone)]
pub struct Client {
    addr: String,
    host: String,
    tls: Arc<ClientConfig>,
}

fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{feff}')
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
}

pub fn clean_name(name: &str) -> String {
    let kept: String = name
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !hidden(*c))
        .collect();
    let kept: String = kept.trim().chars().take(MAX_NAME).collect();
    if kept.is_empty() {
        NAMELESS.to_owned()
    } else {
        kept
    }
}

pub fn hex(fp: &Fingerprint) -> String {
    fp.0.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Fingerprint> {
    let digits = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    if s.len() != 64 || !s.bytes().all(digits) {
        return None;
    }
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(Fingerprint(out))
}

fn login_url_ok(url: &str, host: &str, id: &str) -> bool {
    let token = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let Some((origin, path)) = rest.split_once('/') else {
        return false;
    };
    let same_host = match origin.strip_prefix(host) {
        Some("") => true,
        Some(port) => port
            .strip_prefix(':')
            .is_some_and(|p| p.parse::<u16>().is_ok_and(|n| n != 0)),
        None => false,
    };
    same_host
        && (16..=128).contains(&id.len())
        && id.bytes().all(token)
        && path == format!("v1/login/{id}/go")
}

fn parse<T: for<'de> Deserialize<'de>>(body: &[u8]) -> Result<T, String> {
    serde_json::from_slice(body).map_err(|_| PROTOCOL.to_owned())
}

impl Client {
    pub fn new(
        addr: &str,
        identity: &Identity,
        roots: Arc<dyn ServerCertVerifier>,
    ) -> Option<Self> {
        let host = addr.rsplit_once(':')?.0.to_owned();
        ServerName::try_from(host.clone()).ok()?;
        let mut tls = ClientConfig::builder_with_provider(Arc::new(ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .ok()?
            .dangerous()
            .with_custom_certificate_verifier(roots)
            .with_client_auth_cert(vec![identity.cert.clone()], identity.key())
            .ok()?;
        tls.resumption = Resumption::disabled();
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        Some(Self {
            addr: addr.to_owned(),
            host,
            tls: Arc::new(tls),
        })
    }

    async fn exchange(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Option<(StatusCode, Bytes)> {
        let tcp = TcpStream::connect(&self.addr).await.ok()?;
        let name = ServerName::try_from(self.host.clone()).ok()?;
        let tls = TlsConnector::from(self.tls.clone())
            .connect(name, tcp)
            .await
            .ok()?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(tls))
            .await
            .ok()?;
        let body = body.map(|b| b.to_string()).unwrap_or_default();
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", &self.addr)
            .header("connection", "close")
            .body(Full::new(Bytes::from(body)))
            .ok()?;
        let answer = async {
            let (head, body) = sender.send_request(request).await.ok()?.into_parts();
            let body = Limited::new(body, MAX_ANSWER).collect().await.ok()?;
            Some((head.status, body.to_bytes()))
        };
        tokio::pin!(answer);
        tokio::select! {
            got = &mut answer => got,
            _ = conn => answer.await,
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<Bytes, String> {
        #[derive(Deserialize)]
        struct Refusal {
            error: String,
        }
        let (status, body) = timeout(CALL_LIMIT, self.exchange(method, path, body))
            .await
            .ok()
            .flatten()
            .ok_or(OFFLINE)?;
        if status.is_success() {
            Ok(body)
        } else {
            Err(parse::<Refusal>(&body)?.error)
        }
    }

    pub async fn start_login(&self, name: &str) -> Result<Login, String> {
        #[derive(Deserialize)]
        struct Started {
            id: String,
            url: String,
        }
        let body = serde_json::json!({ "name": clean_name(name) });
        let got: Started = parse(&self.call(Method::POST, "/v1/login", Some(body)).await?)?;
        if !login_url_ok(&got.url, &self.host, &got.id) {
            return Err(PROTOCOL.to_owned());
        }
        Ok(Login {
            id: got.id,
            url: got.url,
        })
    }

    pub async fn login_state(&self, id: &str) -> Result<LoginState, String> {
        #[derive(Deserialize)]
        struct State {
            status: String,
            #[serde(default)]
            reason: String,
        }
        let path = format!("/v1/login/{id}");
        let got: State = parse(&self.call(Method::GET, &path, None).await?)?;
        match got.status.as_str() {
            "pending" => Ok(LoginState::Pending),
            "done" => Ok(LoginState::Done),
            "failed" => Ok(LoginState::Failed(got.reason)),
            _ => Err(PROTOCOL.to_owned()),
        }
    }

    pub async fn overview(&self) -> Result<Overview, String> {
        #[derive(Deserialize)]
        struct Device {
            fp: String,
            name: String,
        }
        #[derive(Deserialize)]
        struct Account {
            devices: Vec<Device>,
            relay: Relay,
        }
        let got: Account = parse(&self.call(Method::GET, "/v1/account", None).await?)?;
        let relay = relay_input(&got.relay.addr, &got.relay.pin).map_err(|_| PROTOCOL)?;
        if got.devices.len() > MAX_DEVICES {
            return Err(PROTOCOL.to_owned());
        }
        let devices = got
            .devices
            .iter()
            .map(|d| {
                Some(Listed {
                    fingerprint: unhex(&d.fp)?,
                    name: clean_name(&d.name),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(PROTOCOL)?;
        Ok(Overview { devices, relay })
    }

    pub async fn rename(&self, name: &str) -> Result<(), String> {
        let body = serde_json::json!({ "name": clean_name(name) });
        self.call(Method::PUT, "/v1/devices/self", Some(body))
            .await
            .map(|_| ())
    }

    pub async fn remove(&self, fp: &Fingerprint) -> Result<(), String> {
        let path = format!("/v1/devices/{}", hex(fp));
        self.call(Method::DELETE, &path, None).await.map(|_| ())
    }

    pub async fn delete_account(&self) -> Result<(), String> {
        self.call(Method::DELETE, "/v1/account", None)
            .await
            .map(|_| ())
    }
}
