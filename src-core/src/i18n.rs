use serde::{Deserialize, Serialize};

pub const BAD_LANGUAGE: &str = "invalid language";

const LANG_THAI: u16 = 0x1e;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Th,
    En,
}

impl Lang {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "th" => Ok(Self::Th),
            "en" => Ok(Self::En),
            _ => Err(BAD_LANGUAGE.to_owned()),
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::Th => "th",
            Self::En => "en",
        }
    }

    pub fn from_langid(id: u16) -> Self {
        if id & 0x3ff == LANG_THAI {
            Self::Th
        } else {
            Self::En
        }
    }

    pub fn from_tag(tag: &str) -> Self {
        if tag == "th" || tag.starts_with("th-") {
            Self::Th
        } else {
            Self::En
        }
    }

    pub fn system() -> Self {
        #[cfg(windows)]
        {
            Self::from_langid(unsafe {
                windows_sys::Win32::Globalization::GetUserDefaultUILanguage()
            })
        }
        #[cfg(target_os = "macos")]
        {
            objc2_foundation::NSLocale::preferredLanguages()
                .firstObject()
                .map_or(Self::En, |tag| Self::from_tag(&tag.to_string()))
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        Self::En
    }

    pub fn show_window(self) -> &'static str {
        match self {
            Self::Th => "เปิดหน้าต่าง",
            Self::En => "Open window",
        }
    }

    pub fn quit(self) -> &'static str {
        match self {
            Self::Th => "ออก",
            Self::En => "Quit",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_accepts_only_known_codes() {
        assert_eq!(Lang::parse("th"), Ok(Lang::Th));
        assert_eq!(Lang::parse("en"), Ok(Lang::En));
        for bad in ["", "TH", "fr", "th-TH", " en"] {
            assert_eq!(Lang::parse(bad), Err(BAD_LANGUAGE.to_owned()));
        }
        assert_eq!(BAD_LANGUAGE, "invalid language");
    }

    #[test]
    fn code_round_trips() {
        for l in [Lang::Th, Lang::En] {
            assert_eq!(Lang::parse(l.code()), Ok(l));
        }
    }

    #[test]
    fn thai_langid_picks_thai_whatever_the_sublanguage() {
        assert_eq!(Lang::from_langid(0x041e), Lang::Th);
        assert_eq!(Lang::from_langid(0x081e), Lang::Th);
        assert_eq!(Lang::from_langid(0x0409), Lang::En);
        assert_eq!(Lang::from_langid(0x0411), Lang::En);
    }

    #[test]
    fn from_tag_rules() {
        for th in ["th", "th-TH", "th-Thai-TH"] {
            assert_eq!(Lang::from_tag(th), Lang::Th, "{th}");
        }
        for en in ["en-US", "", "tha", "TH", "the"] {
            assert_eq!(Lang::from_tag(en), Lang::En, "{en}");
        }
    }

    #[test]
    fn system_language_is_supported() {
        assert!(matches!(Lang::system(), Lang::Th | Lang::En));
    }

    #[test]
    fn tray_labels_follow_language() {
        assert_eq!(Lang::Th.show_window(), "เปิดหน้าต่าง");
        assert_eq!(Lang::Th.quit(), "ออก");
        assert_eq!(Lang::En.show_window(), "Open window");
        assert_eq!(Lang::En.quit(), "Quit");
    }

    #[test]
    fn serializes_as_code() {
        assert_eq!(serde_json::to_string(&Lang::Th).unwrap(), "\"th\"");
        assert_eq!(serde_json::from_str::<Lang>("\"en\"").unwrap(), Lang::En);
    }
}
