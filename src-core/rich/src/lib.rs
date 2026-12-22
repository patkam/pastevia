mod clean;
mod output;

pub use clean::is_ignorable;
pub use output::encode;

use serde::de::value::MapAccessDeserializer;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer};

pub const MAX_BYTES: usize = 1024 * 1024;
const MAX_BLOCKS: usize = 2_000;
pub const MAX_RUNS: usize = 10_000;
const MAX_TEXT: usize = 256 * 1024;
pub const MAX_HREF: usize = 2 * 1024;
const MAX_HREFS: usize = 64 * 1024;
const MAX_LEVEL: u8 = 3;
const MAX_TABLE: u8 = 49;
const MAX_ROW: u8 = 99;
const MAX_COL: u8 = 19;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Ul,
    Ol,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    P,
    H(u8),
    Quote,
    Pre,
    Li { list: List, level: u8 },
    Cell { table: u8, row: u8, col: u8 },
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub b: bool,
    pub i: bool,
    pub u: bool,
    pub s: bool,
    pub code: bool,
    pub href: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub runs: Vec<Run>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Doc {
    blocks: Vec<Block>,
}

impl std::fmt::Debug for Doc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Doc")
            .field("blocks", &self.blocks.len())
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Malformed;

struct Object<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Only<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Only<T> {
            type Value = Object<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        d.deserialize_map(Only(std::marker::PhantomData))
    }
}

fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDoc {
    v: u32,
    blocks: Vec<Object<RawBlock>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBlock {
    kind: String,
    #[serde(default, deserialize_with = "given")]
    list: Option<String>,
    #[serde(default, deserialize_with = "given")]
    level: Option<u8>,
    #[serde(default, deserialize_with = "given")]
    table: Option<u8>,
    #[serde(default, deserialize_with = "given")]
    row: Option<u8>,
    #[serde(default, deserialize_with = "given")]
    col: Option<u8>,
    runs: Vec<Object<RawRun>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRun {
    text: String,
    #[serde(default)]
    b: bool,
    #[serde(default)]
    i: bool,
    #[serde(default)]
    u: bool,
    #[serde(default)]
    s: bool,
    #[serde(default)]
    code: bool,
    #[serde(default, deserialize_with = "given")]
    href: Option<String>,
}

fn kind_of(b: &RawBlock) -> Option<Kind> {
    let list = match b.list.as_deref() {
        None => None,
        Some("ul") => Some(List::Ul),
        Some("ol") => Some(List::Ol),
        Some(_) => return None,
    };
    let place = (list, b.level, b.table, b.row, b.col);
    match (b.kind.as_str(), place) {
        ("li", (Some(list), Some(level), None, None, None)) if level <= MAX_LEVEL => {
            Some(Kind::Li { list, level })
        }
        ("cell", (None, None, Some(table), Some(row), Some(col)))
            if table <= MAX_TABLE && row <= MAX_ROW && col <= MAX_COL =>
        {
            Some(Kind::Cell { table, row, col })
        }
        (name, (None, None, None, None, None)) => match name {
            "p" => Some(Kind::P),
            "h1" => Some(Kind::H(1)),
            "h2" => Some(Kind::H(2)),
            "h3" => Some(Kind::H(3)),
            "h4" => Some(Kind::H(4)),
            "h5" => Some(Kind::H(5)),
            "h6" => Some(Kind::H(6)),
            "quote" => Some(Kind::Quote),
            "pre" => Some(Kind::Pre),
            _ => None,
        },
        _ => None,
    }
}

fn tables_in_order(blocks: &[Block]) -> bool {
    let mut last = None;
    let mut open = false;
    blocks.iter().all(|b| {
        let Kind::Cell { table, row, col } = b.kind else {
            open = false;
            return true;
        };
        let fits = last.is_none_or(|(t, r, c)| {
            if t == table {
                open && (r, c) < (row, col)
            } else {
                t < table
            }
        });
        last = Some((table, row, col));
        open = true;
        fits
    })
}

fn hrefs_fit(blocks: &[Block]) -> bool {
    let runs = blocks.iter().flat_map(|b| &b.runs);
    let hrefs = || {
        runs.clone()
            .filter_map(|r| r.href.as_ref())
            .map(String::len)
    };
    hrefs().all(|n| n <= MAX_HREF) && hrefs().sum::<usize>() <= MAX_HREFS
}

fn within_limits(blocks: &[Block]) -> bool {
    let runs = || blocks.iter().flat_map(|b| &b.runs);
    blocks.len() <= MAX_BLOCKS
        && runs().count() <= MAX_RUNS
        && runs().map(|r| r.text.len()).sum::<usize>() <= MAX_TEXT
        && hrefs_fit(blocks)
}

pub fn parse(bytes: &[u8]) -> Result<Doc, Malformed> {
    if bytes.len() > MAX_BYTES {
        return Err(Malformed);
    }
    let Object(raw): Object<RawDoc> = serde_json::from_slice(bytes).map_err(|_| Malformed)?;
    if raw.v != 1 {
        return Err(Malformed);
    }
    let mut blocks = raw
        .blocks
        .into_iter()
        .map(|Object(b)| {
            Some(Block {
                kind: kind_of(&b)?,
                runs: b.runs.into_iter().map(|Object(r)| run_of(r)).collect(),
            })
        })
        .collect::<Option<Vec<_>>>()
        .ok_or(Malformed)?;
    if !within_limits(&blocks) || !tables_in_order(&blocks) {
        return Err(Malformed);
    }
    for run in blocks.iter_mut().flat_map(|b| &mut b.runs) {
        run.text = clean::text(&run.text);
        run.href = run.href.as_deref().and_then(clean::link);
    }
    if !hrefs_fit(&blocks) {
        return Err(Malformed);
    }
    Ok(Doc { blocks })
}

fn run_of(r: RawRun) -> Run {
    Run {
        text: r.text,
        b: r.b,
        i: r.i,
        u: r.u,
        s: r.s,
        code: r.code,
        href: r.href,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(blocks: &str) -> String {
        format!(r#"{{"v":1,"blocks":[{blocks}]}}"#)
    }

    fn ok(json: &str) -> Doc {
        parse(json.as_bytes()).unwrap_or_else(|_| panic!("refused: {json:.200}"))
    }

    fn bad(json: &str) {
        assert!(parse(json.as_bytes()).is_err(), "accepted: {json:.200}");
    }

    fn p(run: &str) -> String {
        format!(r#"{{"kind":"p","runs":[{run}]}}"#)
    }

    fn cell(table: u8, row: u8, col: u8) -> String {
        format!(r#"{{"kind":"cell","table":{table},"row":{row},"col":{col},"runs":[]}}"#)
    }

    #[test]
    fn accepts_every_kind() {
        let d = ok(&doc(&[
            p(r#"{"text":"a","b":true,"i":false,"u":true,"s":true,"code":true,"href":"https://example.com/"}"#),
            r#"{"kind":"h1","runs":[]},{"kind":"h6","runs":[]}"#.into(),
            r#"{"kind":"quote","runs":[]},{"kind":"pre","runs":[]}"#.into(),
            r#"{"kind":"li","list":"ul","level":0,"runs":[]}"#.into(),
            r#"{"kind":"li","list":"ol","level":3,"runs":[]}"#.into(),
            cell(49, 99, 19),
        ]
        .join(",")));
        let kinds: Vec<Kind> = d.blocks.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::P,
                Kind::H(1),
                Kind::H(6),
                Kind::Quote,
                Kind::Pre,
                Kind::Li {
                    list: List::Ul,
                    level: 0
                },
                Kind::Li {
                    list: List::Ol,
                    level: 3
                },
                Kind::Cell {
                    table: 49,
                    row: 99,
                    col: 19
                },
            ]
        );
        let run = &d.blocks[0].runs[0];
        assert!(run.b && !run.i && run.u && run.s && run.code);
        assert_eq!(run.href.as_deref(), Some("https://example.com/"));
    }

    #[test]
    fn refuses_wrong_shapes() {
        ok(&doc(""));
        ok(&doc(&p(r#"{"text":"a"}"#)));
        for json in [
            r#"{"v":1,"blocks":[["p",[]]]}"#,
            r#"[1,[]]"#,
            r#"{"v":1,"blocks":[{"kind":"p","runs":[["a"]]}]}"#,
            r#"{"v":2,"blocks":[]}"#,
            r#"{"v":1.0,"blocks":[]}"#,
            r#"{"blocks":[]}"#,
            r#"{"v":1}"#,
            r#"{"v":1,"blocks":[],"x":1}"#,
            r#"{"v":1,"v":1,"blocks":[]}"#,
            r#"{"v":1,"blocks":[]} x"#,
            r#"{"v":1,"blocks":[]}{}"#,
            "",
            "null",
        ] {
            bad(json);
        }
        for block in [
            r#"{"runs":[]}"#,
            r#"{"kind":"p"}"#,
            r#"{"kind":"p","runs":[],"x":1}"#,
            r#"{"kind":"p","kind":"p","runs":[]}"#,
            r#"{"kind":"p","runs":[],"runs":[]}"#,
            r#"{"kind":"h7","runs":[]}"#,
            r#"{"kind":"h0","runs":[]}"#,
            r#"{"kind":"h","runs":[]}"#,
            r#"{"kind":"P","runs":[]}"#,
            r#"{"kind":{"p":null},"runs":[]}"#,
            r#"{"kind":"p","list":"ul","runs":[]}"#,
            r#"{"kind":"p","list":null,"runs":[]}"#,
            r#"{"kind":"p","level":0,"runs":[]}"#,
            r#"{"kind":"p","row":0,"runs":[]}"#,
            r#"{"kind":"li","list":"ul","level":0,"row":0,"runs":[]}"#,
            r#"{"kind":"li","list":"ul","runs":[]}"#,
            r#"{"kind":"li","level":0,"runs":[]}"#,
            r#"{"kind":"li","list":"dl","level":0,"runs":[]}"#,
            r#"{"kind":"li","list":"ul","level":4,"runs":[]}"#,
            r#"{"kind":"cell","table":0,"row":0,"runs":[]}"#,
            r#"{"kind":"cell","table":0,"col":0,"runs":[]}"#,
            r#"{"kind":"cell","row":0,"col":0,"runs":[]}"#,
            r#"{"kind":"cell","table":0,"row":0,"col":0,"level":0,"runs":[]}"#,
            r#"{"kind":"cell","table":0,"row":1.0,"col":0,"runs":[]}"#,
            r#"{"kind":"cell","table":0,"row":-1,"col":0,"runs":[]}"#,
            &cell(50, 0, 0),
            &cell(0, 100, 0),
            &cell(0, 0, 20),
        ] {
            bad(&doc(block));
        }
        for run in [
            r#"{}"#,
            r#"{"text":1}"#,
            r#"{"text":"a","x":1}"#,
            r#"{"text":"a","text":"b"}"#,
            r#"{"text":"a","b":1}"#,
            r#"{"text":"a","b":null}"#,
            r#"{"text":"a","href":null}"#,
            r#"{"text":"\ud800"}"#,
        ] {
            bad(&doc(&p(run)));
        }
        assert!(parse(b"{\"v\":1,\"blocks\":[{\"kind\":\"\xff\",\"runs\":[]}]}").is_err());
    }

    fn many(count: usize, one: &str) -> String {
        vec![one; count].join(",")
    }

    fn link(len: usize) -> String {
        let base = "https://example.com/";
        format!(
            r#"{{"text":"a","href":"{base}{}"}}"#,
            "a".repeat(len - base.len())
        )
    }

    #[test]
    fn refuses_past_each_limit() {
        let empty = p("");
        ok(&doc(&many(2_000, &empty)));
        bad(&doc(&many(2_001, &empty)));
        let run = r#"{"text":""}"#;
        ok(&doc(&p(&many(10_000, run))));
        bad(&doc(&p(&many(10_001, run))));
        let half = format!(r#"{{"text":"{}"}}"#, "a".repeat(131_072));
        let full = many(2, &half);
        ok(&doc(&p(&full)));
        bad(&doc(&p(&format!(r#"{full},{{"text":"a"}}"#))));
        ok(&doc(&p(&link(2_048))));
        bad(&doc(&p(&link(2_049))));
        let links = many(32, &link(2_048));
        ok(&doc(&p(&links)));
        bad(&doc(&p(&format!("{links},{}", link(21)))));
        let mut padded = doc("");
        padded.push_str(&" ".repeat(MAX_BYTES - padded.len()));
        ok(&padded);
        padded.push(' ');
        bad(&padded);
    }

    #[test]
    fn refuses_tables_out_of_order() {
        let cells = |list: &[(u8, u8, u8)]| {
            let all: Vec<_> = list.iter().map(|&(t, r, c)| cell(t, r, c)).collect();
            doc(&all.join(","))
        };
        ok(&cells(&[(0, 0, 0), (0, 1, 1)]));
        ok(&cells(&[(0, 0, 1), (0, 1, 0), (3, 0, 0)]));
        bad(&cells(&[(0, 0, 1), (0, 0, 0)]));
        bad(&cells(&[(0, 1, 0), (0, 0, 1)]));
        bad(&cells(&[(0, 0, 0), (0, 0, 0)]));
        bad(&cells(&[(0, 0, 0), (1, 0, 0), (0, 1, 0)]));
        bad(&cells(&[(1, 0, 0), (0, 0, 0)]));
        bad(&doc(&[cell(0, 0, 0), p(""), cell(0, 1, 0)].join(",")));
    }

    #[test]
    fn debug_shows_counts_only() {
        let d = ok(&doc(&p(r#"{"text":"secret"}"#)));
        assert_eq!(format!("{d:?}"), "Doc { blocks: 1 }");
    }

    #[test]
    fn parse_cleans_text_and_links() {
        let d = ok(&doc(&p(
            r#"{"text":"a\u202eb","href":"http://example.com/"},{"text":"c","href":"https://example.com"}"#,
        )));
        let runs = &d.blocks[0].runs;
        assert_eq!((runs[0].text.as_str(), &runs[0].href), ("ab", &None));
        assert_eq!(runs[1].href.as_deref(), Some("https://example.com/"));
    }

    #[test]
    fn cleaned_empty_document_is_accepted() {
        let d = ok(&doc(&p(r#"{"text":"\u200b"}"#)));
        assert_eq!(d.blocks[0].runs[0].text, "");
    }

    #[test]
    fn links_that_grow_past_the_total_are_refused() {
        let thai = format!(
            r#"{{"text":"a","href":"https://example.com/{}"}}"#,
            "ก".repeat(200)
        );
        ok(&doc(&p(&many(36, &thai))));
        bad(&doc(&p(&many(37, &thai))));
    }
}
