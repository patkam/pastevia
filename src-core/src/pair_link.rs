use std::net::Ipv4Addr;

use crate::transport::Fingerprint;
use crate::transport::pairing::QrSecret;

pub const BAD_LINK: &str = "invalid pairing link";
pub const MAX_HOSTS: usize = 4;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PairLink {
    pub hosts: Vec<Ipv4Addr>,
    pub port: u16,
    pub fingerprint: Fingerprint,
    pub secret: QrSecret,
}

const PREFIX: &str = "pastevia://pair?";

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn hosts(s: &str) -> Option<Vec<Ipv4Addr>> {
    let hosts = s
        .split(',')
        .map(|h| h.parse().ok())
        .collect::<Option<Vec<Ipv4Addr>>>()?;
    ((1..=MAX_HOSTS).contains(&hosts.len()) && hosts.iter().all(Ipv4Addr::is_private))
        .then_some(hosts)
}

impl PairLink {
    pub fn to_uri(&self) -> String {
        let hosts: Vec<String> = self.hosts.iter().map(Ipv4Addr::to_string).collect();
        format!(
            "{PREFIX}v=1&h={}&p={}&f={}&s={}",
            hosts.join(","),
            self.port,
            hex(&self.fingerprint.0),
            hex(self.secret.bytes())
        )
    }

    pub fn parse(raw: &str) -> Result<Self, &'static str> {
        Self::read(raw.trim()).ok_or(BAD_LINK)
    }

    fn read(raw: &str) -> Option<Self> {
        let query = raw.strip_prefix(PREFIX)?;
        let mut fields: [Option<&str>; 5] = [None; 5];
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=')?;
            let slot = ["v", "h", "p", "f", "s"].iter().position(|k| *k == key)?;
            if fields[slot].replace(value).is_some() {
                return None;
            }
        }
        let [Some("1"), Some(h), Some(p), Some(f), Some(s)] = fields else {
            return None;
        };
        let port: u16 = p.parse().ok().filter(|p| *p != 0)?;
        Some(Self {
            hosts: hosts(h)?,
            port,
            fingerprint: Fingerprint(unhex(f)?),
            secret: QrSecret::from_bytes(unhex(s)?),
        })
    }
}

pub fn lan_hosts(addrs: impl IntoIterator<Item = Ipv4Addr>) -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for a in addrs {
        if a.is_private() && !out.contains(&a) && out.len() < MAX_HOSTS {
            out.push(a);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> PairLink {
        PairLink {
            hosts: vec![Ipv4Addr::new(192, 168, 1, 5), Ipv4Addr::new(10, 0, 0, 2)],
            port: 47322,
            fingerprint: Fingerprint([0xab; 32]),
            secret: QrSecret::from_bytes([0x0f; 32]),
        }
    }

    const URI: &str = concat!(
        "pastevia://pair?v=1&h=192.168.1.5,10.0.0.2&p=47322",
        "&f=abababababababababababababababababababababababababababababababab",
        "&s=0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f"
    );

    #[test]
    fn builds_the_documented_uri() {
        assert_eq!(link().to_uri(), URI);
    }

    #[test]
    fn parses_what_it_builds() {
        assert_eq!(PairLink::parse(URI), Ok(link()));
        assert_eq!(PairLink::parse(&format!("  {URI}\n")), Ok(link()));
    }

    #[test]
    fn rejects_malformed_links() {
        let f = "ab".repeat(32);
        let s = "0f".repeat(32);
        let ok = |h: &str, p: &str| format!("pastevia://pair?v=1&h={h}&p={p}&f={f}&s={s}");
        for bad in [
            String::new(),
            URI.replace("pastevia://pair", "https://pair"),
            URI.replace("v=1", "v=2"),
            ok("", "47322"),
            ok("::1", "47322"),
            ok("8.8.8.8", "47322"),
            ok("192.168.1.5,127.0.0.1", "47322"),
            ok("192.168.1.5,", "47322"),
            ok("1.1.1.1,1.1.1.2,1.1.1.3,1.1.1.4,1.1.1.5", "47322"),
            ok("192.168.1.5", "0"),
            ok("192.168.1.5", "70000"),
            ok("192.168.1.5", "x"),
            URI.replace(&f, &"ab".repeat(31)),
            URI.replace(&s, &"zz".repeat(32)),
            URI.replace(&s, &"0F".repeat(32)),
            format!("{URI}&x=1"),
            format!("{URI}&v=1"),
            URI.replace("&p=47322", ""),
        ] {
            assert_eq!(PairLink::parse(&bad), Err(BAD_LINK), "{bad}");
        }
    }

    #[test]
    fn debug_hides_the_secret() {
        assert!(!format!("{:?}", link()).contains("0f0f"));
    }

    #[test]
    fn lan_hosts_keeps_private_ipv4_only() {
        let got = lan_hosts([
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::new(8, 8, 8, 8),
            Ipv4Addr::new(192, 168, 1, 5),
            Ipv4Addr::new(169, 254, 3, 4),
            Ipv4Addr::new(10, 0, 0, 2),
            Ipv4Addr::new(172, 16, 0, 9),
            Ipv4Addr::new(10, 0, 0, 2),
            Ipv4Addr::new(10, 0, 0, 3),
            Ipv4Addr::new(10, 0, 0, 4),
        ]);
        assert_eq!(
            got,
            [
                Ipv4Addr::new(192, 168, 1, 5),
                Ipv4Addr::new(10, 0, 0, 2),
                Ipv4Addr::new(172, 16, 0, 9),
                Ipv4Addr::new(10, 0, 0, 3),
            ]
        );
    }
}
