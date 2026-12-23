use serde::{Serialize, Serializer};

pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_RICH_BYTES: usize = 1024 * 1024;
pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mime {
    Png,
    Jpeg,
    Rich,
    File,
}

impl Mime {
    pub fn parse(s: &str) -> Option<Mime> {
        match s {
            "image/png" => Some(Mime::Png),
            "image/jpeg" => Some(Mime::Jpeg),
            "application/vnd.pastevia.rich+json" => Some(Mime::Rich),
            "application/octet-stream" => Some(Mime::File),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mime::Png => "image/png",
            Mime::Jpeg => "image/jpeg",
            Mime::Rich => "application/vnd.pastevia.rich+json",
            Mime::File => "application/octet-stream",
        }
    }

    pub fn max_bytes(self) -> usize {
        match self {
            Mime::Png | Mime::Jpeg => MAX_IMAGE_BYTES,
            Mime::Rich => MAX_RICH_BYTES,
            Mime::File => MAX_FILE_BYTES,
        }
    }
}

impl Serialize for Mime {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}
