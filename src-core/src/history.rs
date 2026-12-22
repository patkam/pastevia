use std::path::Path;

use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::hkdf::{HKDF_SHA256, KeyType, Salt};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{Connection, params};

pub const HISTORY_DAYS: [u8; 3] = [1, 7, 30];
pub const BAD_DAYS: &str = "invalid history days";
const DAY: u64 = 24 * 60 * 60;

const AAD_V1: &[u8] = b"pastevia-history-v1";
const AAD_V2: &[u8] = b"pastevia-history-v2";
const KEY_INFO: &[u8] = b"pastevia history key v1";

#[derive(Debug, PartialEq, Eq)]
pub struct HistoryError;

impl From<rusqlite::Error> for HistoryError {
    fn from(_: rusqlite::Error) -> Self {
        HistoryError
    }
}

struct KeyLen;

impl KeyType for KeyLen {
    fn len(&self) -> usize {
        32
    }
}

pub fn history_key(secret: &[u8]) -> [u8; 32] {
    let mut key = [0; 32];
    Salt::new(HKDF_SHA256, &[])
        .extract(secret)
        .expand(&[KEY_INFO], KeyLen)
        .and_then(|okm| okm.fill(&mut key))
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    key
}

pub fn days_input(days: u8) -> Result<u8, String> {
    if HISTORY_DAYS.contains(&days) {
        Ok(days)
    } else {
        Err(BAD_DAYS.to_owned())
    }
}

#[derive(PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub from_id: String,
    pub from: String,
    pub text: String,
    pub fav: bool,
}

impl std::fmt::Debug for Row {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Row")
            .field("id", &self.id)
            .field("len", &self.text.len())
            .field("fav", &self.fav)
            .finish()
    }
}

pub struct History {
    db: Connection,
    key: LessSafeKey,
    rng: SystemRandom,
    max_age: u64,
}

fn encode(from_id: &str, from: &str, text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for part in [from_id, from] {
        let len = u32::try_from(part.len()).unwrap_or(u32::MAX);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(part.as_bytes());
    }
    out.extend_from_slice(text.as_bytes());
    out
}

fn split_part(bytes: &[u8]) -> Option<(String, &[u8])> {
    let (len, rest) = bytes.split_at_checked(4)?;
    let len = usize::try_from(u32::from_be_bytes(len.try_into().ok()?)).ok()?;
    let (part, rest) = rest.split_at_checked(len)?;
    Some((String::from_utf8(part.to_vec()).ok()?, rest))
}

impl History {
    pub fn open(path: &Path, key: [u8; 32], days: u8) -> Result<Self, HistoryError> {
        let db = Connection::open(path)?;
        db.pragma_update(None, "secure_delete", true)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS received (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                at INTEGER NOT NULL,
                sealed BLOB NOT NULL,
                fav INTEGER NOT NULL DEFAULT 0
            )",
        )?;
        if db.prepare("SELECT fav FROM received LIMIT 0").is_err() {
            db.execute_batch("ALTER TABLE received ADD COLUMN fav INTEGER NOT NULL DEFAULT 0")?;
        }
        let key = UnboundKey::new(&AES_256_GCM, &key).map_err(|_| HistoryError)?;
        Ok(Self {
            db,
            key: LessSafeKey::new(key),
            rng: SystemRandom::new(),
            max_age: u64::from(days) * DAY,
        })
    }

    fn seal(&self, from_id: &str, from: &str, text: &str) -> Result<Vec<u8>, HistoryError> {
        let mut nonce = [0; NONCE_LEN];
        self.rng.fill(&mut nonce).map_err(|_| HistoryError)?;
        let mut body = encode(from_id, from, text);
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(AAD_V2),
                &mut body,
            )
            .map_err(|_| HistoryError)?;
        let mut out = nonce.to_vec();
        out.extend_from_slice(&body);
        Ok(out)
    }

    fn unseal(&self, sealed: &[u8], aad: &[u8]) -> Option<Vec<u8>> {
        let (nonce, body) = sealed.split_at_checked(NONCE_LEN)?;
        let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
        let mut body = body.to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(aad), &mut body)
            .ok()?;
        Some(plain.to_vec())
    }

    fn open_row(&self, sealed: &[u8]) -> Option<(String, String, String)> {
        let (from_id, plain) = match self.unseal(sealed, AAD_V2) {
            Some(plain) => {
                let (from_id, rest) = split_part(&plain)?;
                (from_id, rest.to_vec())
            }
            None => (String::new(), self.unseal(sealed, AAD_V1)?),
        };
        let (from, text) = split_part(&plain)?;
        Some((from_id, from, String::from_utf8(text.to_vec()).ok()?))
    }

    pub fn prune(&self, now: u64) -> Result<(), HistoryError> {
        let oldest = i64::try_from(now.saturating_sub(self.max_age)).unwrap_or(i64::MAX);
        self.db
            .execute("DELETE FROM received WHERE at < ?1", params![oldest])?;
        Ok(())
    }

    pub fn push(
        &self,
        from_id: &str,
        from: &str,
        text: &str,
        at: u64,
    ) -> Result<i64, HistoryError> {
        let sealed = self.seal(from_id, from, text)?;
        self.db.execute(
            "INSERT INTO received (at, sealed) VALUES (?1, ?2)",
            params![i64::try_from(at).unwrap_or(i64::MAX), sealed],
        )?;
        let id = self.db.last_insert_rowid();
        let _ = self.prune(at);
        Ok(id)
    }

    pub fn load(&self, now: u64) -> Result<Vec<Row>, HistoryError> {
        self.prune(now)?;
        let rows: Vec<(i64, Vec<u8>, bool)> = self
            .db
            .prepare("SELECT id, sealed, fav FROM received ORDER BY id DESC")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for (id, sealed, fav) in rows {
            match self.open_row(&sealed) {
                Some((from_id, from, text)) => out.push(Row {
                    id,
                    from_id,
                    from,
                    text,
                    fav,
                }),
                None => {
                    self.db
                        .execute("DELETE FROM received WHERE id = ?1", params![id])?;
                }
            }
        }
        Ok(out)
    }

    pub fn set_days(&mut self, days: u8, now: u64) -> Result<(), HistoryError> {
        self.max_age = u64::from(days) * DAY;
        self.prune(now)
    }

    pub fn delete(&self, id: i64) -> Result<(), HistoryError> {
        self.db
            .execute("DELETE FROM received WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn set_fav(&self, id: i64, on: bool) -> Result<(), HistoryError> {
        self.db.execute(
            "UPDATE received SET fav = ?2 WHERE id = ?1",
            params![id, on],
        )?;
        Ok(())
    }

    pub fn clear(&self) -> Result<(), HistoryError> {
        self.db.execute("DELETE FROM received", [])?;
        self.db.execute_batch("VACUUM")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const T0: u64 = 1_800_000_000;
    const KEY: [u8; 32] = [7; 32];

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("pastevia-hist-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("history.db")
    }

    fn pair(from: &str, text: &str) -> (String, String) {
        (from.to_owned(), text.to_owned())
    }

    fn pairs(rows: Vec<Row>) -> Vec<(String, String)> {
        rows.into_iter().map(|r| (r.from, r.text)).collect()
    }

    #[test]
    fn round_trip_newest_first() {
        let h = History::open(&temp(), KEY, 7).unwrap();
        h.push("id", "PC-1", "ก\nสวัสดี 😀", T0).unwrap();
        h.push("id", "iPhone", "https://example.com", T0 + 1)
            .unwrap();
        assert_eq!(
            h.load(T0 + 2).map(pairs).unwrap(),
            [
                pair("iPhone", "https://example.com"),
                pair("PC-1", "ก\nสวัสดี 😀")
            ]
        );
    }

    #[test]
    fn survives_reopen() {
        let p = temp();
        History::open(&p, KEY, 7)
            .unwrap()
            .push("id", "PC-1", "t", T0)
            .unwrap();
        assert_eq!(
            History::open(&p, KEY, 7)
                .unwrap()
                .load(T0)
                .map(pairs)
                .unwrap(),
            [pair("PC-1", "t")]
        );
    }

    #[test]
    fn nothing_is_stored_in_clear() {
        let p = temp();
        let h = History::open(&p, KEY, 7).unwrap();
        h.push("id", "SenderName-XYZ", "secret-text-QWERTY", T0)
            .unwrap();
        drop(h);
        let bytes = std::fs::read(&p).unwrap();
        for needle in [&b"secret-text-QWERTY"[..], b"SenderName-XYZ"] {
            assert!(!bytes.windows(needle.len()).any(|w| w == needle));
        }
    }

    #[test]
    fn other_key_reads_nothing_and_drops_rows() {
        let p = temp();
        History::open(&p, KEY, 7)
            .unwrap()
            .push("id", "PC-1", "t", T0)
            .unwrap();
        assert!(
            History::open(&p, [8; 32], 7)
                .unwrap()
                .load(T0)
                .map(pairs)
                .unwrap()
                .is_empty()
        );
        assert!(
            History::open(&p, KEY, 7)
                .unwrap()
                .load(T0)
                .map(pairs)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn old_rows_are_pruned() {
        let h = History::open(&temp(), KEY, 7).unwrap();
        h.push("id", "a", "old", T0).unwrap();
        h.push("id", "a", "new", T0 + 10).unwrap();
        assert_eq!(h.load(T0 + 7 * DAY).map(pairs).unwrap().len(), 2);
        assert_eq!(
            h.load(T0 + 7 * DAY + 1).map(pairs).unwrap(),
            [pair("a", "new")]
        );
        assert_eq!(h.load(T0).map(pairs).unwrap(), [pair("a", "new")]);
    }

    #[test]
    fn days_input_takes_only_the_listed_values() {
        for d in [1, 7, 30] {
            assert_eq!(days_input(d), Ok(d));
        }
        for d in [0, 2, 31] {
            assert_eq!(days_input(d), Err(BAD_DAYS.to_owned()));
        }
    }

    #[test]
    fn set_days_one_drops_rows_older_than_a_day() {
        let mut h = History::open(&temp(), KEY, 7).unwrap();
        h.push("id", "a", "old", T0).unwrap();
        h.push("id", "a", "new", T0 + 2 * DAY).unwrap();
        h.set_days(1, T0 + 2 * DAY).unwrap();
        assert_eq!(h.load(T0 + 2 * DAY).map(pairs).unwrap(), [pair("a", "new")]);
    }

    #[test]
    fn set_days_thirty_keeps_a_week_old_row() {
        let mut h = History::open(&temp(), KEY, 7).unwrap();
        h.push("id", "a", "t", T0).unwrap();
        h.set_days(30, T0 + 8 * DAY).unwrap();
        assert_eq!(h.load(T0 + 8 * DAY).map(pairs).unwrap(), [pair("a", "t")]);
    }

    #[test]
    fn open_with_seven_days_drops_an_eight_day_old_row() {
        let h = History::open(&temp(), KEY, 7).unwrap();
        h.push("id", "a", "t", T0).unwrap();
        assert!(h.load(T0 + 8 * DAY).map(pairs).unwrap().is_empty());
    }

    #[test]
    fn open_with_thirty_days_keeps_an_eight_day_old_row() {
        let p = temp();
        History::open(&p, KEY, 30)
            .unwrap()
            .push("id", "a", "t", T0)
            .unwrap();
        assert_eq!(
            History::open(&p, KEY, 30)
                .unwrap()
                .load(T0 + 8 * DAY)
                .map(pairs)
                .unwrap(),
            [pair("a", "t")]
        );
    }

    #[test]
    fn clear_empties() {
        let h = History::open(&temp(), KEY, 7).unwrap();
        h.push("id", "a", "t", T0).unwrap();
        h.clear().unwrap();
        assert!(h.load(T0).map(pairs).unwrap().is_empty());
    }

    #[test]
    fn open_fails_on_a_folder() {
        let p = temp();
        std::fs::create_dir_all(&p).unwrap();
        assert!(History::open(&p, KEY, 7).is_err());
    }

    #[test]
    fn key_is_derived_per_secret() {
        let a = history_key(b"secret-a");
        assert_eq!(a, history_key(b"secret-a"));
        assert_ne!(a, history_key(b"secret-b"));
        assert_ne!(a, [0; 32]);
    }

    #[test]
    fn delete_removes_only_that_row() {
        let p = temp();
        let h = History::open(&p, KEY, 7).unwrap();
        h.push("id", "a", "x", T0).unwrap();
        let b = h.push("id", "a", "y", T0 + 1).unwrap();
        h.push("id", "a", "z", T0 + 2).unwrap();
        h.delete(b).unwrap();
        assert_eq!(
            h.load(T0 + 3).map(pairs).unwrap(),
            [pair("a", "z"), pair("a", "x")]
        );
        drop(h);
        assert_eq!(
            History::open(&p, KEY, 7)
                .unwrap()
                .load(T0 + 3)
                .map(pairs)
                .unwrap(),
            [pair("a", "z"), pair("a", "x")]
        );
    }

    #[test]
    fn favorite_still_expires() {
        let h = History::open(&temp(), KEY, 7).unwrap();
        let id = h.push("id", "a", "t", T0).unwrap();
        h.set_fav(id, true).unwrap();
        assert!(h.load(T0 + 7 * DAY + 1).unwrap().is_empty());
    }

    #[test]
    fn old_file_without_fav_opens() {
        let p = temp();
        History::open(&p, KEY, 7)
            .unwrap()
            .push("id", "a", "t", T0)
            .unwrap();
        Connection::open(&p)
            .unwrap()
            .execute_batch("ALTER TABLE received DROP COLUMN fav")
            .unwrap();
        let rows = History::open(&p, KEY, 7).unwrap().load(T0).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].fav);
    }

    #[test]
    fn row_keeps_the_device_id_sealed() {
        let p = temp();
        let h = History::open(&p, KEY, 7).unwrap();
        h.push("DEVICE-ID-XYZ", "PC", "t", T0).unwrap();
        assert_eq!(h.load(T0).unwrap()[0].from_id, "DEVICE-ID-XYZ");
        drop(h);
        let bytes = std::fs::read(&p).unwrap();
        assert!(!bytes.windows(13).any(|w| w == b"DEVICE-ID-XYZ"));
    }

    #[test]
    fn row_from_before_device_ids_still_opens() {
        let h = History::open(&temp(), KEY, 7).unwrap();
        let mut sealed = vec![9; NONCE_LEN];
        let mut body = [&2u32.to_be_bytes()[..], b"PC", b"old text"].concat();
        h.key
            .seal_in_place_append_tag(
                Nonce::try_assume_unique_for_key(&sealed).unwrap(),
                Aad::from(b"pastevia-history-v1"),
                &mut body,
            )
            .unwrap();
        sealed.extend_from_slice(&body);
        h.db.execute(
            "INSERT INTO received (at, sealed) VALUES (?1, ?2)",
            params![i64::try_from(T0).unwrap(), sealed],
        )
        .unwrap();
        let rows = h.load(T0).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].from_id, "");
        assert_eq!((&*rows[0].from, &*rows[0].text), ("PC", "old text"));
    }

    #[test]
    fn row_debug_hides_text() {
        let h = History::open(&temp(), KEY, 7).unwrap();
        h.push("id", "a", "secret-text-QWERTY", T0).unwrap();
        h.push("id", "SenderName-XYZ", "t", T0).unwrap();
        let shown = format!("{:?}", h.load(T0).unwrap());
        assert!(!shown.contains("secret-text-QWERTY"));
        assert!(!shown.contains("SenderName-XYZ"));
    }

    #[test]
    fn deleted_row_leaves_no_ciphertext_in_the_file() {
        let p = temp();
        let h = History::open(&p, KEY, 7).unwrap();
        h.push("id", "a", "keep", T0).unwrap();
        let gone = h.push("id", "a", &"x".repeat(2000), T0).unwrap();
        let sealed: Vec<u8> =
            h.db.query_row(
                "SELECT sealed FROM received WHERE id = ?1",
                params![gone],
                |r| r.get(0),
            )
            .unwrap();
        h.delete(gone).unwrap();
        drop(h);
        let bytes = std::fs::read(&p).unwrap();
        let probe = &sealed[sealed.len() - 64..];
        assert!(!bytes.windows(probe.len()).any(|w| w == probe));
    }

    #[test]
    fn push_returns_the_id_when_pruning_fails() {
        let h = History::open(&temp(), KEY, 7).unwrap();
        h.push("id", "a", "old", T0).unwrap();
        h.db.execute_batch(
            "CREATE TRIGGER keep BEFORE DELETE ON received BEGIN SELECT RAISE(ABORT, 'no'); END",
        )
        .unwrap();
        let id = h.push("id", "a", "new", T0 + 8 * DAY).unwrap();
        h.db.execute_batch("DROP TRIGGER keep").unwrap();
        let rows = h.load(T0 + 8 * DAY).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id);
    }
}
