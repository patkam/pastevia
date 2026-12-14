use serde::{Serialize, Serializer};

pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mime {
    Png,
    Jpeg,
}

impl Mime {
    pub fn parse(s: &str) -> Option<Mime> {
        match s {
            "image/png" => Some(Mime::Png),
            "image/jpeg" => Some(Mime::Jpeg),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mime::Png => "image/png",
            Mime::Jpeg => "image/jpeg",
        }
    }

    pub fn magic(self) -> &'static [u8] {
        match self {
            Mime::Png => b"\x89PNG\r\n\x1a\n",
            Mime::Jpeg => &[0xFF, 0xD8, 0xFF],
        }
    }
}

impl Serialize for Mime {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}
