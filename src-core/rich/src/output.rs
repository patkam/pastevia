use std::collections::HashSet;

use serde::Serialize;

use crate::{Block, Doc, Kind, List, MAX_BYTES, clean, parse};

#[derive(Serialize)]
struct OutDoc {
    v: u32,
    blocks: Vec<OutBlock>,
}

#[derive(Serialize)]
struct OutBlock {
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    list: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    level: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    table: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    row: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    col: Option<u8>,
    runs: Vec<OutRun>,
}

#[derive(Serialize)]
struct OutRun {
    text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    b: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    i: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    u: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    s: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    code: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    href: Option<String>,
}

fn list_tag(list: List) -> &'static str {
    match list {
        List::Ul => "ul",
        List::Ol => "ol",
    }
}

fn out_block(b: Block) -> OutBlock {
    let (mut list, mut level, mut place) = (None, None, None);
    let kind = match b.kind {
        Kind::P => "p".to_owned(),
        Kind::H(n) => format!("h{n}"),
        Kind::Quote => "quote".to_owned(),
        Kind::Pre => "pre".to_owned(),
        Kind::Li { list: l, level: n } => {
            (list, level) = (Some(list_tag(l)), Some(n));
            "li".to_owned()
        }
        Kind::Cell { table, row, col } => {
            place = Some((table, row, col));
            "cell".to_owned()
        }
    };
    let runs = b.runs.into_iter().map(|r| OutRun {
        text: clean::text(&r.text),
        b: r.b,
        i: r.i,
        u: r.u,
        s: r.s,
        code: r.code,
        href: r.href.as_deref().and_then(clean::link),
    });
    OutBlock {
        kind,
        list,
        level,
        table: place.map(|p| p.0),
        row: place.map(|p| p.1),
        col: place.map(|p| p.2),
        runs: runs.collect(),
    }
}

pub fn encode(blocks: Vec<Block>) -> Option<Vec<u8>> {
    let doc = OutDoc {
        v: 1,
        blocks: blocks.into_iter().map(out_block).collect(),
    };
    let bytes = serde_json::to_vec(&doc).ok()?;
    parse(&bytes).ok()?;
    Some(bytes)
}

#[derive(Default)]
struct Writer {
    out: String,
    lists: Vec<(List, bool)>,
    cell: Option<(u8, u8)>,
    gap: bool,
}

impl Writer {
    fn escape(&mut self, s: &str, breaks: bool) {
        for c in s.chars() {
            let gap = std::mem::replace(&mut self.gap, matches!(c, ' ' | '\t' | '\n'));
            match c {
                '&' => self.out.push_str("&amp;"),
                '<' => self.out.push_str("&lt;"),
                '>' => self.out.push_str("&gt;"),
                '"' => self.out.push_str("&quot;"),
                '\'' => self.out.push_str("&#39;"),
                '\n' if breaks => self.out.push_str("<br>"),
                ' ' if breaks && gap => self.out.push_str("&nbsp;"),
                '\t' if breaks => self.out.push_str("&emsp;"),
                c => self.out.push(c),
            }
        }
    }

    fn open(&mut self, tag: &str) {
        self.out.push('<');
        self.out.push_str(tag);
        self.out.push('>');
    }

    fn close(&mut self, tag: &str) {
        self.out.push_str("</");
        self.out.push_str(tag);
        self.out.push('>');
    }

    fn close_lists(&mut self, keep: usize) {
        while self.lists.len() > keep
            && let Some((list, item)) = self.lists.pop()
        {
            if item {
                self.close("li");
            }
            self.close(list_tag(list));
        }
    }

    fn open_item(&mut self, list: List, level: u8) {
        let depth = usize::from(level) + 1;
        self.close_lists(depth);
        if self.lists.len() == depth && self.lists[depth - 1].0 != list {
            self.close_lists(depth - 1);
        }
        while self.lists.len() < depth {
            self.open(list_tag(list));
            self.lists.push((list, false));
        }
        if std::mem::replace(&mut self.lists[depth - 1].1, true) {
            self.close("li");
        }
        self.open("li");
    }

    fn close_table(&mut self) {
        if self.cell.take().is_some() {
            self.out.push_str("</tr></table>");
        }
    }

    fn open_cell(&mut self, table: u8, row: u8) {
        match self.cell {
            Some((t, r)) if (t, r) == (table, row) => {}
            Some((t, _)) if t == table => self.out.push_str("</tr><tr>"),
            _ => {
                self.close_table();
                self.out.push_str("<table><tr>");
            }
        }
        self.cell = Some((table, row));
        self.open("td");
    }

    fn block(&mut self, b: &Block) -> Option<()> {
        if !matches!(b.kind, Kind::Li { .. }) {
            self.close_lists(0);
        }
        if !matches!(b.kind, Kind::Cell { .. }) {
            self.close_table();
        }
        let tag = match b.kind {
            Kind::P => "p",
            Kind::H(1) => "h1",
            Kind::H(2) => "h2",
            Kind::H(3) => "h3",
            Kind::H(4) => "h4",
            Kind::H(5) => "h5",
            Kind::H(_) => "h6",
            Kind::Quote => "blockquote",
            Kind::Pre => "pre",
            Kind::Li { .. } => "",
            Kind::Cell { .. } => "td",
        };
        match b.kind {
            Kind::Li { list, level } => self.open_item(list, level),
            Kind::Cell { table, row, .. } => self.open_cell(table, row),
            _ => self.open(tag),
        }
        self.gap = true;
        for r in b.runs.iter().filter(|r| !r.text.is_empty()) {
            let gap = self.gap;
            if let Some(href) = &r.href {
                self.out.push_str("<a href=\"");
                self.escape(href, false);
                self.out.push_str("\">");
            }
            self.gap = gap;
            let flags = [
                (r.b, "b"),
                (r.i, "i"),
                (r.u, "u"),
                (r.s, "s"),
                (r.code, "code"),
            ];
            for (_, tag) in flags.iter().filter(|f| f.0) {
                self.open(tag);
            }
            self.escape(&r.text, b.kind != Kind::Pre);
            for (_, tag) in flags.iter().rev().filter(|f| f.0) {
                self.close(tag);
            }
            if r.href.is_some() {
                self.close("a");
            }
            if self.out.len() > MAX_BYTES {
                return None;
            }
        }
        if !tag.is_empty() {
            self.close(tag);
        }
        Some(())
    }
}

impl Doc {
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (n, b) in self.blocks.iter().enumerate() {
            if n > 0 {
                out.push('\n');
            }
            b.runs.iter().for_each(|r| out.push_str(&r.text));
        }
        out
    }

    pub fn links(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let runs = self.blocks.iter().flat_map(|b| &b.runs);
        runs.filter_map(|r| r.href.as_ref())
            .filter(|h| seen.insert(h.as_str()))
            .cloned()
            .collect()
    }

    pub fn html(&self) -> Option<String> {
        let mut w = Writer::default();
        for b in &self.blocks {
            w.block(b)?;
        }
        w.close_lists(0);
        w.close_table();
        (w.out.len() <= MAX_BYTES).then_some(w.out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Run, parse};

    fn run(text: &str) -> Run {
        Run {
            text: text.to_owned(),
            ..Run::default()
        }
    }

    fn block(kind: Kind, text: &str) -> Block {
        Block {
            kind,
            runs: vec![run(text)],
        }
    }

    fn html(blocks: Vec<Block>) -> String {
        Doc { blocks }.html().unwrap()
    }

    #[test]
    fn html_uses_fixed_tags() {
        let all = Run {
            text: "x".into(),
            b: true,
            i: true,
            u: true,
            s: true,
            code: true,
            href: Some("https://example.com/".into()),
        };
        let blocks = vec![
            Block {
                kind: Kind::P,
                runs: vec![run("a "), all, run("")],
            },
            block(Kind::H(1), "one"),
            block(Kind::H(6), "six"),
            block(Kind::Quote, "q"),
            block(Kind::Pre, "p"),
        ];
        assert_eq!(
            html(blocks),
            "<p>a <a href=\"https://example.com/\"><b><i><u><s><code>x</code></s></u></i></b></a></p>\
             <h1>one</h1><h6>six</h6><blockquote>q</blockquote><pre>p</pre>"
        );
    }

    fn li(list: List, level: u8, text: &str) -> Block {
        block(Kind::Li { list, level }, text)
    }

    #[test]
    fn html_nests_lists() {
        let blocks = vec![
            li(List::Ul, 0, "a"),
            li(List::Ol, 1, "b"),
            li(List::Ol, 1, "c"),
            li(List::Ul, 0, "d"),
            li(List::Ol, 0, "e"),
            block(Kind::P, "f"),
            li(List::Ul, 2, "g"),
        ];
        assert_eq!(
            html(blocks),
            "<ul><li>a<ol><li>b</li><li>c</li></ol></li><li>d</li></ul><ol><li>e</li></ol>\
             <p>f</p><ul><ul><ul><li>g</li></ul></ul></ul>"
        );
    }

    fn cell(table: u8, row: u8, col: u8, text: &str) -> Block {
        block(Kind::Cell { table, row, col }, text)
    }

    #[test]
    fn missing_cells_are_not_filled_in() {
        let blocks = vec![
            cell(0, 0, 0, "a"),
            cell(0, 0, 2, "b"),
            cell(0, 5, 1, "c"),
            cell(1, 0, 0, "d"),
        ];
        assert_eq!(
            html(blocks),
            "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>\
             <table><tr><td>d</td></tr></table>"
        );
    }

    #[test]
    fn html_escapes_text_and_links() {
        let mut r = run("<script>&\"'");
        r.href = Some("https://example.com/a'b?c&d".into());
        let blocks = vec![Block {
            kind: Kind::P,
            runs: vec![r],
        }];
        assert_eq!(
            html(blocks),
            "<p><a href=\"https://example.com/a&#39;b?c&amp;d\">&lt;script&gt;&amp;&quot;&#39;</a></p>"
        );
    }

    #[test]
    fn line_feeds_become_br_outside_pre() {
        let blocks = vec![block(Kind::P, "a\nb"), block(Kind::Pre, "a\nb")];
        assert_eq!(html(blocks), "<p>a<br>b</p><pre>a\nb</pre>");
    }

    #[test]
    fn text_joins_runs_and_separates_blocks() {
        let d = Doc {
            blocks: vec![
                Block {
                    kind: Kind::P,
                    runs: vec![run("a"), run("b")],
                },
                cell(0, 0, 0, "c"),
                cell(0, 0, 1, "d"),
            ],
        };
        assert_eq!(d.text(), "ab\nc\nd");
    }

    #[test]
    fn links_are_distinct_and_in_order() {
        let to = |href: &str| Run {
            text: "x".into(),
            href: Some(href.into()),
            ..Run::default()
        };
        let d = Doc {
            blocks: vec![Block {
                kind: Kind::P,
                runs: vec![
                    to("https://b.com/"),
                    to("https://a.com/"),
                    to("https://b.com/"),
                ],
            }],
        };
        assert_eq!(d.links(), ["https://b.com/", "https://a.com/"]);
    }

    #[test]
    fn generation_stops_past_1_mib() {
        let quotes = |runs: usize| Doc {
            blocks: vec![Block {
                kind: Kind::P,
                runs: vec![run(&"'".repeat(256)); runs],
            }],
        };
        assert!(quotes(800).html().is_some());
        assert_eq!(quotes(1_024).html(), None);
    }

    #[test]
    fn encode_round_trips() {
        let mut linked = run("a\u{202E}b");
        linked.b = true;
        linked.href = Some("https://example.com".into());
        let mut unsafe_link = run("c");
        unsafe_link.href = Some("javascript:alert(1)".into());
        let blocks = vec![
            Block {
                kind: Kind::P,
                runs: vec![linked, unsafe_link],
            },
            block(Kind::H(3), "h"),
            block(Kind::Quote, "q"),
            block(Kind::Pre, "p"),
            li(List::Ul, 0, "u"),
            li(List::Ol, 3, "o"),
            cell(2, 1, 0, "t"),
        ];
        let kinds: Vec<_> = blocks.iter().map(|b| b.kind).collect();
        let bytes = encode(blocks).unwrap();
        let json = String::from_utf8(bytes.clone()).unwrap();
        assert!(!json.contains("false") && !json.contains("null"), "{json}");
        assert!(!json.contains("javascript"), "{json}");
        let d = parse(&bytes).unwrap();
        assert_eq!(d.blocks.iter().map(|b| b.kind).collect::<Vec<_>>(), kinds);
        assert_eq!(d.text(), "abc\nh\nq\np\nu\no\nt");
        assert_eq!(d.links(), ["https://example.com/"]);
        assert!(d.blocks[0].runs[0].b);
    }

    #[test]
    fn encode_refuses_past_limits() {
        assert!(encode(vec![block(Kind::P, "a"); 2_000]).is_some());
        assert!(encode(vec![block(Kind::P, "a"); 2_001]).is_none());
    }

    #[test]
    #[ignore]
    fn worst_case_is_fast() {
        let runs: Vec<Run> = (0..10_000)
            .map(|n| Run {
                text: "'".repeat(26),
                b: true,
                i: true,
                u: true,
                s: true,
                code: true,
                href: (n % 32 == 0).then(|| format!("https://example.com/{}", "'".repeat(180))),
            })
            .collect();
        let mut bytes = encode(vec![Block {
            kind: Kind::P,
            runs,
        }])
        .unwrap();
        bytes.resize(crate::MAX_BYTES, b' ');
        let start = std::time::Instant::now();
        let d = parse(&bytes).unwrap();
        let (html, text, links) = (d.html(), d.text(), d.links());
        let took = start.elapsed();
        println!(
            "{took:?}, html {:?}, text {}, links {}",
            html.as_ref().map(String::len),
            text.len(),
            links.len()
        );
        assert!(took < std::time::Duration::from_millis(100), "{took:?}");
    }

    #[test]
    fn repeated_and_leading_spaces_survive_outside_pre() {
        let mut bold = run(" c");
        bold.b = true;
        let blocks = vec![
            block(Kind::P, "  a b  \n d\te"),
            Block {
                kind: Kind::P,
                runs: vec![run("a "), bold],
            },
            block(Kind::P, " f"),
            block(Kind::Pre, "  g\th"),
        ];
        assert_eq!(
            html(blocks),
            "<p>&nbsp;&nbsp;a b &nbsp;<br>&nbsp;d&emsp;e</p><p>a <b>&nbsp;c</b></p>\
             <p>&nbsp;f</p><pre>  g\th</pre>"
        );
    }
}
