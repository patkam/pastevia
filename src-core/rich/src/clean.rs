use url::{Host, Url};

const IGNORABLE: [(u32, u32); 17] = [
    (0xAD, 0xAD),
    (0x34F, 0x34F),
    (0x61C, 0x61C),
    (0x115F, 0x1160),
    (0x17B4, 0x17B5),
    (0x180B, 0x180F),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x206F),
    (0x3164, 0x3164),
    (0xFE00, 0xFE0F),
    (0xFEFF, 0xFEFF),
    (0xFFA0, 0xFFA0),
    (0xFFF0, 0xFFF8),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0000, 0xE0FFF),
];
const BLACK_FLAG: char = '\u{1F3F4}';
const TAG_END: char = '\u{E007F}';
const MAX_FLAG_TAGS: usize = 7;

pub fn is_ignorable(c: char) -> bool {
    let code = u32::from(c);
    IGNORABLE.iter().any(|&(a, b)| (a..=b).contains(&code))
}

fn is_selector(c: char) -> bool {
    matches!(u32::from(c), 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
}

fn is_removed(c: char) -> bool {
    match u32::from(c) {
        0x9 | 0xA | 0xD => false,
        0x0..=0x1F | 0x7F..=0x9F => true,
        0x61C | 0x200B | 0x200E | 0x200F | 0x202A..=0x202E | 0x2060 | 0x2066..=0x2069 => true,
        0xFEFF | 0xE0001 | 0xE0020..=0xE007F => true,
        _ => false,
    }
}

fn flag_tags(rest: &str) -> Option<usize> {
    let mut end = 0;
    for (n, c) in rest.chars().enumerate() {
        end += c.len_utf8();
        match u32::from(c) {
            0xE0030..=0xE0039 | 0xE0061..=0xE007A if n < MAX_FLAG_TAGS => {}
            _ if c == TAG_END && n > 0 => return Some(end),
            _ => return None,
        }
    }
    None
}

pub(crate) fn text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if is_removed(c) || (is_selector(c) && out.chars().next_back().is_none_or(is_selector)) {
            continue;
        }
        out.push(c);
        if c == BLACK_FLAG {
            let rest = chars.as_str();
            if let Some(end) = flag_tags(rest) {
                out.push_str(&rest[..end]);
                chars = rest[end..].chars();
            }
        }
    }
    out
}

fn is_public_name(host: &str) -> bool {
    let name = host.strip_suffix('.').unwrap_or(host);
    let labels: Vec<&str> = name.split('.').collect();
    labels.len() >= 2 && !labels.contains(&"") && labels.last() != Some(&"localhost")
}

pub(crate) fn link(s: &str) -> Option<String> {
    let visible: String = s.chars().filter(|&c| !is_ignorable(c)).collect();
    let url = Url::parse(&visible).ok()?;
    let named = matches!(url.host(), Some(Host::Domain(host)) if is_public_name(host));
    let anonymous = url.username().is_empty() && url.password().is_none();
    let shown = String::from(url.as_str());
    (url.scheme() == "https" && named && anonymous && shown.len() <= crate::MAX_HREF)
        .then_some(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_hidden_and_control_characters() {
        let hidden = [
            0x0, 0x8, 0xB, 0xC, 0xE, 0x1F, 0x7F, 0x80, 0x9F, 0x61C, 0x200B, 0x200E, 0x200F, 0x202A,
            0x202E, 0x2060, 0x2066, 0x2069, 0xFEFF, 0xE0001,
        ];
        for code in hidden {
            let c = char::from_u32(code).unwrap();
            assert_eq!(text(&format!("a{c}b")), "ab", "U+{code:04X}");
        }
        for kept in ["\t", "\n", "\r", "\u{200D}", "\u{A0}", "ที่นี่"] {
            let s = format!("a{kept}b");
            assert_eq!(text(&s), s);
        }
    }

    const SCOTLAND: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}";

    #[test]
    fn keeps_emoji_flags_and_one_selector() {
        for s in [
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "\u{2764}\u{FE0F}",
            "\u{2764}\u{FE0E}",
            "\u{845B}\u{E0100}",
            SCOTLAND,
        ] {
            assert_eq!(text(s), s);
        }
    }

    #[test]
    fn removes_stray_tags_and_extra_selectors() {
        assert_eq!(text("a\u{E0068}\u{E0069}\u{E007F}b"), "ab");
        assert_eq!(text("\u{1F3F4}\u{E0067}\u{E0062}x"), "\u{1F3F4}x");
        assert_eq!(text("\u{1F3F4}\u{E007F}"), "\u{1F3F4}");
        assert_eq!(text("\u{1F3F4}\u{E0067}\u{E0020}\u{E007F}"), "\u{1F3F4}");
        let long = format!("\u{1F3F4}{}\u{E007F}", "\u{E0061}".repeat(8));
        assert_eq!(text(&long), "\u{1F3F4}");
        let seven = format!("\u{1F3F4}{}\u{E007F}", "\u{E0061}".repeat(7));
        assert_eq!(text(&seven), seven);
        assert_eq!(
            text("\u{2764}\u{FE0F}\u{FE0F}\u{E0100}"),
            "\u{2764}\u{FE0F}"
        );
        assert_eq!(text("\u{2764}\u{FE0F}\u{200B}\u{FE0E}"), "\u{2764}\u{FE0F}");
        assert_eq!(text("\u{FE0F}a"), "a");
    }

    #[test]
    fn keeps_only_public_https_links() {
        assert_eq!(
            link("https://example.com/a'b#c'd").as_deref(),
            Some("https://example.com/a'b#c'd")
        );
        assert_eq!(
            link("HTTPS://Example.com:8443").as_deref(),
            Some("https://example.com:8443/")
        );
        assert!(link("https://example.com./").is_some());
        for refused in [
            "",
            "javascript:alert(1)",
            "http://example.com",
            "//example.com",
            "/a",
            "#a",
            "https://u:p@example.com",
            "https://u@example.com",
            "https://0x7f.1/",
            "https://192.168.1.1/",
            "https://[::1]/",
            "https://localhost/",
            "https://localhost./",
            "https://x.localhost/",
            "https://x.localhost./",
            "https://intranet/",
            "https://intranet./",
            "https://example..com/",
            "https://.com/",
        ] {
            assert_eq!(link(refused), None, "{refused}");
        }
    }

    #[test]
    fn shows_idn_hosts_in_punycode() {
        let shown = link("https://ไทย.com/").unwrap();
        assert!(shown.starts_with("https://xn--"), "{shown}");
    }

    #[test]
    fn drops_a_link_that_grows_past_2_kib() {
        let grows = format!("https://example.com/{}", "ก".repeat(600));
        assert!(grows.len() <= crate::MAX_HREF);
        assert_eq!(link(&grows), None);
    }

    #[test]
    fn cleans_targets() {
        for c in "\u{202E}\u{200F}\u{61C}\u{200B}\u{FEFF}\u{AD}\u{3164}\u{FE0F}\u{E0061}".chars() {
            assert_eq!(
                link(&format!("https://exam{c}ple.com/a{c}b")).as_deref(),
                Some("https://example.com/ab"),
                "U+{:04X}",
                c as u32
            );
        }
    }
}
