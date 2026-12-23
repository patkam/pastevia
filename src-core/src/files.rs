use std::io::Read;
#[cfg(windows)]
use std::io::Write;
#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;

use crate::protocol::Reason;

pub const NO_FILE: &str = "clipboard has no file";
pub const ONE_FILE: &str = "only one file can be sent";
pub const TOO_BIG: &str = "file exceeds 25 MiB";
pub const UNREADABLE: &str = "file cannot be read";
pub const NOT_SAVED: &str = "file cannot be saved there";
pub const NAME_TAKEN: &str = "a file with the safe name already exists";
#[cfg(windows)]
const MARK: &str = "[ZoneTransfer]\r\nZoneId=3\r\n";
pub const NO_FILES_HERE: &str = "files not supported on this device";

pub const MAX_NAME: usize = 200;
const MAX_EXT: usize = 20;
const SHOWN_BY_EXPLORER: [&str; 11] = [
    ".url",
    ".lnk",
    ".scf",
    ".library-ms",
    ".searchconnector-ms",
    ".search-ms",
    ".website",
    ".theme",
    ".themepack",
    ".deskthemepack",
    "desktop.ini",
];

fn acts_when_shown(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SHOWN_BY_EXPLORER.iter().any(|&bad| {
        if bad.starts_with('.') {
            name.ends_with(bad)
        } else {
            name == bad
        }
    })
}

fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    let mut rest = port.unwrap_or_default().chars();
    matches!(
        (rest.next(), rest.next()),
        (Some('0'..='9' | '\u{B9}' | '\u{B2}' | '\u{B3}'), None)
    )
}

fn trimmed(name: &str) -> &str {
    name.trim_end_matches(['.', ' '])
}

fn cut(name: &str) -> String {
    if name.len() <= MAX_NAME {
        return name.to_owned();
    }
    let ext = name
        .rfind('.')
        .map(|at| &name[at..])
        .filter(|ext| ext.len() <= MAX_EXT + 1)
        .unwrap_or_default();
    let stem = &name[..name.len() - ext.len()];
    let stem = &stem[..stem.floor_char_boundary(MAX_NAME - ext.len())];
    trimmed(&format!("{stem}{ext}")).to_owned()
}

pub fn safe_name(raw: &str) -> String {
    let last = raw.rsplit(['/', '\\']).next().unwrap_or_default();
    let kept: String = last
        .chars()
        .filter(|&c| !c.is_control() && !pastevia_rich::is_ignorable(c))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c => c,
        })
        .collect();
    let mut name = cut(trimmed(&kept));
    loop {
        if name.is_empty() {
            return "file".to_owned();
        }
        if is_reserved(&name) {
            name.insert(0, '_');
        } else if acts_when_shown(&name) {
            name.push_str(".txt");
        } else {
            return name;
        }
        name = cut(&name);
    }
}

pub fn pack(name: &str, content: &[u8]) -> Vec<u8> {
    let name = safe_name(name);
    let mut out = Vec::with_capacity(1 + name.len() + content.len());
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(content);
    out
}

pub fn read_one(files: &[PathBuf], limit: usize) -> Result<Vec<u8>, &'static str> {
    let path = match files {
        [] => return Err(NO_FILE),
        [path] => path,
        _ => return Err(ONE_FILE),
    };
    let meta = std::fs::metadata(path).map_err(|_| UNREADABLE)?;
    if !meta.is_file() {
        return Err(ONE_FILE);
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let mut out = pack(&name, &[]);
    let room = limit.saturating_sub(out.len()) as u64;
    if meta.len() > room {
        return Err(TOO_BIG);
    }
    out.reserve_exact(meta.len() as usize);
    let file = std::fs::File::open(path).map_err(|_| UNREADABLE)?;
    let read = file.take(room + 1).read_to_end(&mut out);
    match read {
        Ok(len) if len as u64 <= room => Ok(out),
        Ok(_) => Err(TOO_BIG),
        Err(_) => Err(UNREADABLE),
    }
}

#[cfg(windows)]
pub fn write_saved(chosen: &Path, content: &[u8]) -> Result<(), &'static str> {
    write_steps(chosen, content, &mut |_| Ok(()))
}

#[cfg(windows)]
fn write_steps(
    chosen: &Path,
    content: &[u8],
    after: &mut dyn FnMut(&Path) -> std::io::Result<()>,
) -> Result<(), &'static str> {
    let (Some(folder), Some(typed)) = (chosen.parent(), chosen.file_name()) else {
        return Err(NOT_SAVED);
    };
    let name = safe_name(&typed.to_string_lossy());
    if typed != name.as_str() && chosen.exists() {
        return Err(NAME_TAKEN);
    }
    let target = folder.join(&name);
    let partial = folder.join(format!("{}.pastevia-partial", uuid::Uuid::new_v4()));
    let saved = write_partial(&partial, content, after)
        .map_err(|_| NOT_SAVED)
        .and_then(|()| {
            if typed == name.as_str() {
                std::fs::rename(&partial, &target).map_err(|_| NOT_SAVED)
            } else {
                rename_new(&partial, &target)
            }
        });
    if saved.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    saved
}

#[cfg(windows)]
fn write_partial(
    partial: &Path,
    content: &[u8],
    after: &mut dyn FnMut(&Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let mut file = std::fs::File::create_new(partial)?;
    let mut zone = partial.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    std::fs::write(zone, MARK)?;
    after(partial)?;
    file.write_all(content)?;
    file.sync_all()?;
    after(partial)
}

#[cfg(windows)]
fn rename_new(partial: &Path, target: &Path) -> Result<(), &'static str> {
    std::fs::File::create_new(target).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => NAME_TAKEN,
        _ => NOT_SAVED,
    })?;
    std::fs::rename(partial, target).map_err(|_| {
        let _ = std::fs::remove_file(target);
        NOT_SAVED
    })
}

#[derive(PartialEq, Eq)]
pub struct ReceivedFile {
    pub name: String,
    bytes: Vec<u8>,
    start: usize,
}

impl std::fmt::Debug for ReceivedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReceivedFile")
            .field("size", &self.content().len())
            .finish()
    }
}

impl ReceivedFile {
    pub fn unpack(bytes: Vec<u8>) -> Result<Self, Reason> {
        let start = 1 + usize::from(*bytes.first().ok_or(Reason::Malformed)?);
        let raw = bytes.get(1..start).ok_or(Reason::Malformed)?;
        let raw = std::str::from_utf8(raw).map_err(|_| Reason::Malformed)?;
        Ok(Self {
            name: safe_name(raw),
            bytes,
            start,
        })
    }

    pub fn content(&self) -> &[u8] {
        &self.bytes[self.start..]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(ext: &str) -> String {
        format!("{}{ext}", "a".repeat(300))
    }

    fn cases() -> Vec<(String, String)> {
        let mut all: Vec<(String, String)> = [
            ("..\\a.txt", "a.txt"),
            ("../../etc/passwd", "passwd"),
            ("CON.txt", "_CON.txt"),
            ("con", "_con"),
            ("a:b.txt", "a_b.txt"),
            ("report.pdf.", "report.pdf"),
            ("x\u{202E}fdp.exe", "xfdp.exe"),
            ("", "file"),
            ("...", "file"),
            ("dir/", "file"),
            ("CONIN$.txt", "_CONIN$.txt"),
            ("conout$", "_conout$"),
            ("CLOCK$", "_CLOCK$"),
            ("COM\u{B9}.txt", "_COM\u{B9}.txt"),
            ("lpt\u{B3}", "_lpt\u{B3}"),
            ("LPT0", "_LPT0"),
            ("COM10.txt", "COM10.txt"),
            ("CON .txt", "_CON .txt"),
            ("con.tar.gz", "_con.tar.gz"),
            ("C\u{200E}ON.txt", "_CON.txt"),
            ("a\u{200E}b.txt", "ab.txt"),
            ("a\0\u{7f}\u{85}\nb", "ab"),
            ("<>:\"|?*", "_______"),
            ("a. . ", "a"),
            ("desktop.ini", "desktop.ini.txt"),
            ("Desktop.INI.", "Desktop.INI.txt"),
            ("mydesktop.ini", "mydesktop.ini"),
            ("report.theme.", "report.theme.txt"),
            ("con.lnk", "_con.lnk.txt"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .to_vec();
        for ext in [
            "url",
            "lnk",
            "scf",
            "library-ms",
            "searchConnector-ms",
            "search-ms",
            "website",
            "theme",
            "themepack",
            "deskthemepack",
        ] {
            for ext in [ext.to_owned(), ext.to_uppercase()] {
                all.push((format!("a.{ext}"), format!("a.{ext}.txt")));
            }
        }
        all.push((long(".txt"), format!("{}.txt", "a".repeat(196))));
        all.push((long(&format!(".{}", "x".repeat(21))), "a".repeat(200)));
        all.push((long(".lnk"), format!("{}.txt", "a".repeat(196))));
        all.push((
            format!("{}.lnk{}", "a".repeat(196), "x".repeat(21)),
            format!("{}.txt", "a".repeat(196)),
        ));
        all.push((
            format!("{} . {}", "a".repeat(197), "b".repeat(30)),
            "a".repeat(197),
        ));
        all.push((
            format!("{}.pdf", "ก".repeat(100)),
            format!("{}.pdf", "ก".repeat(65)),
        ));
        all
    }

    #[test]
    fn names_are_made_safe() {
        for (raw, safe) in cases() {
            assert_eq!(safe_name(&raw), safe, "{raw:?}");
            assert!(safe.len() <= MAX_NAME);
        }
    }

    #[test]
    fn safe_names_do_not_change_again() {
        for (raw, _) in cases() {
            let once = safe_name(&raw);
            assert_eq!(safe_name(&once), once, "{raw:?}");
        }
    }

    #[test]
    fn cutting_never_uncovers_a_bad_name() {
        let gap = " ".repeat(198);
        assert_eq!(safe_name(&format!("{gap}   a")), "file");
        for raw in [
            format!("CON{gap}x"),
            format!("CON{gap}x.txt"),
            format!("CON{gap}x.url"),
        ] {
            let safe = safe_name(&raw);
            assert!(safe.starts_with("_CON"), "{safe:?}");
            assert!(safe.len() <= MAX_NAME);
            assert_eq!(safe_name(&safe), safe);
        }
    }

    #[test]
    fn packs_and_unpacks() {
        for content in [&b"hello"[..], b""] {
            let bytes = pack("รายงาน.pdf", content);
            let start = bytes.as_ptr();
            let file = ReceivedFile::unpack(bytes).unwrap();
            assert_eq!(file.name, "รายงาน.pdf");
            assert_eq!(file.content(), content);
            let header = 1 + file.name.len();
            assert_eq!(file.content().as_ptr(), start.wrapping_add(header));
        }
    }

    #[test]
    fn refuses_bad_headers() {
        for bytes in [&b""[..], b"\x02a", b"\xFFabc", b"\x02\xFF\xFEabc"] {
            assert_eq!(
                ReceivedFile::unpack(bytes.to_vec()),
                Err(Reason::Malformed),
                "{bytes:?}"
            );
        }
    }

    #[test]
    fn received_name_is_made_safe() {
        let raw = b"..\\CON.txt";
        let bytes = [&[raw.len() as u8][..], raw, b"x"].concat();
        assert_eq!(ReceivedFile::unpack(bytes).unwrap().name, "_CON.txt");
    }

    #[test]
    fn debug_hides_name_and_content() {
        let file = ReceivedFile::unpack(pack("secret.txt", b"hidden")).unwrap();
        assert_eq!(format!("{file:?}"), "ReceivedFile { size: 6 }");
    }

    #[cfg(windows)]
    mod saving {
        use super::super::*;
        use std::fs;

        const ZONE: &str = "[ZoneTransfer]\r\nZoneId=3\r\n";

        struct Folder(PathBuf);

        impl Folder {
            fn new() -> Self {
                let d = std::env::temp_dir().join(format!("pastevia-{}", uuid::Uuid::new_v4()));
                fs::create_dir_all(&d).unwrap();
                Self(d)
            }

            fn names(&self) -> Vec<String> {
                let mut names: Vec<_> = fs::read_dir(&self.0)
                    .unwrap()
                    .map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect();
                names.sort();
                names
            }
        }

        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        fn zone(path: &Path) -> String {
            fs::read_to_string(format!("{}:Zone.Identifier", path.display())).unwrap()
        }

        #[test]
        fn saved_file_has_content_and_zone() {
            let d = Folder::new();
            for (name, content) in [("a.txt", &b"hello"[..]), ("empty", b"")] {
                let path = d.0.join(name);
                assert_eq!(write_saved(&path, content), Ok(()));
                assert_eq!(fs::read(&path).unwrap(), content);
                assert_eq!(zone(&path), ZONE);
            }
            assert_eq!(d.names(), ["a.txt", "empty"]);
        }

        #[test]
        fn partial_is_marked_before_content() {
            let d = Folder::new();
            let mut steps = Vec::new();
            let mut look = |partial: &Path| {
                assert!(partial.to_str().unwrap().ends_with(".pastevia-partial"));
                assert_eq!(zone(partial), ZONE);
                steps.push(fs::metadata(partial)?.len());
                assert!(!d.0.join("a.txt").exists());
                Ok(())
            };
            assert_eq!(write_steps(&d.0.join("a.txt"), b"hello", &mut look), Ok(()));
            assert_eq!(steps, [0, 5]);
        }

        #[test]
        fn failed_step_leaves_nothing() {
            for fail_at in [1, 2] {
                let d = Folder::new();
                let path = d.0.join("a.txt");
                fs::write(&path, "old").unwrap();
                let mut step = 0;
                let mut fail = |_: &Path| {
                    step += 1;
                    if step == fail_at {
                        Err(std::io::ErrorKind::Other.into())
                    } else {
                        Ok(())
                    }
                };
                assert_eq!(write_steps(&path, b"new", &mut fail), Err(NOT_SAVED));
                assert_eq!(d.names(), ["a.txt"]);
                assert_eq!(fs::read(&path).unwrap(), b"old");
            }
        }

        #[test]
        fn replaces_a_confirmed_file() {
            let d = Folder::new();
            let path = d.0.join("a.txt");
            fs::write(&path, "old").unwrap();
            assert_eq!(write_saved(&path, b"new"), Ok(()));
            assert_eq!(fs::read(&path).unwrap(), b"new");
            assert_eq!(zone(&path), ZONE);
            assert_eq!(d.names(), ["a.txt"]);
        }

        #[test]
        fn typed_name_is_made_safe() {
            let d = Folder::new();
            for name in ["a.url", "report.theme.", "Desktop.ini"] {
                assert_eq!(write_saved(&d.0.join(name), b"x"), Ok(()));
            }
            assert_eq!(
                d.names(),
                ["Desktop.ini.txt", "a.url.txt", "report.theme.txt"]
            );
            assert_eq!(zone(&d.0.join("a.url.txt")), ZONE);
        }

        #[test]
        fn changed_name_never_overwrites() {
            let d = Folder::new();
            let old = d.0.join("a.url.txt");
            fs::write(&old, "old").unwrap();
            assert_eq!(write_saved(&d.0.join("a.url"), b"new"), Err(NAME_TAKEN));
            assert_eq!(fs::read(&old).unwrap(), b"old");
            assert_eq!(d.names(), ["a.url.txt"]);
        }

        #[test]
        fn confirmed_file_with_an_unsafe_name_is_not_half_replaced() {
            let d = Folder::new();
            let chosen = d.0.join("a\u{200B}b.txt");
            fs::write(&chosen, "old").unwrap();
            assert_eq!(write_saved(&chosen, b"new"), Err(NAME_TAKEN));
            assert_eq!(fs::read(&chosen).unwrap(), b"old");
            assert_eq!(d.names().len(), 1);
        }

        #[test]
        fn failed_rename_keeps_what_was_there() {
            let d = Folder::new();
            let locked = d.0.join("a.txt");
            fs::write(&locked, "old").unwrap();
            let open = {
                use std::os::windows::fs::OpenOptionsExt;
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(1)
                    .open(&locked)
                    .unwrap()
            };
            assert_eq!(write_saved(&locked, b"new"), Err(NOT_SAVED));
            drop(open);
            assert_eq!(fs::read(&locked).unwrap(), b"old");
            let folder = d.0.join("sub");
            fs::create_dir(&folder).unwrap();
            fs::write(folder.join("inside"), "x").unwrap();
            assert_eq!(write_saved(&folder, b"new"), Err(NOT_SAVED));
            assert!(folder.join("inside").exists());
            assert_eq!(d.names(), ["a.txt", "sub"]);
        }

        #[test]
        fn read_only_file_is_kept() {
            let d = Folder::new();
            let path = d.0.join("a.txt");
            fs::write(&path, "old").unwrap();
            let mut access = fs::metadata(&path).unwrap().permissions();
            access.set_readonly(true);
            fs::set_permissions(&path, access.clone()).unwrap();
            let saved = write_saved(&path, b"new");
            let content = fs::read(&path).unwrap();
            #[allow(clippy::permissions_set_readonly_false)]
            access.set_readonly(false);
            let _ = fs::set_permissions(&path, access);
            assert_eq!((saved, &content[..]), (Err(NOT_SAVED), &b"old"[..]));
            assert_eq!(d.names(), ["a.txt"]);
        }

        #[test]
        fn missing_folder_fails() {
            let d = Folder::new();
            let path = d.0.join("missing").join("a.txt");
            assert_eq!(write_saved(&path, b"x"), Err(NOT_SAVED));
            assert!(d.names().is_empty());
        }
    }
}
