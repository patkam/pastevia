use std::rc::Rc;
use std::time::Instant;

use dom_query::{Document, NodeId, NodeRef};
use html5ever::buffer_queue::BufferQueue;
use html5ever::tokenizer::{Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts, create_element};
use html5ever::{LocalName, QualName, TokenizerResult, ns};
use pastevia_rich::{Block, Kind, List, MAX_HREF, MAX_RUNS, Run, encode, parse};

use crate::commands::CONVERT_LIMIT;

pub const MAX_HTML: usize = 1024 * 1024;
const MAX_NODES: usize = 400_000;
const STEP: usize = 32;
const MAX_LEVEL: u8 = 3;

#[derive(Clone, Default)]
struct Format {
    b: bool,
    i: bool,
    u: bool,
    s: bool,
    code: bool,
    href: Option<Rc<str>>,
}

#[derive(Clone)]
struct Frame {
    format: Format,
    kind: Kind,
    keep_space: bool,
    list: Option<(List, u8)>,
    breaks: bool,
    owns_block: bool,
}

impl Frame {
    fn root() -> Self {
        Self {
            format: Format::default(),
            kind: Kind::P,
            keep_space: false,
            list: None,
            breaks: false,
            owns_block: false,
        }
    }
}

#[derive(Default)]
struct Walker {
    blocks: Vec<Block>,
    current: Option<Block>,
    break_due: bool,
    tables: usize,
    rows: usize,
    cols: usize,
    runs: usize,
    failed: bool,
}

fn last_char(b: &Block) -> Option<char> {
    b.runs.last().and_then(|r| r.text.chars().next_back())
}

fn trim_end(b: &mut Block) {
    while let Some(run) = b.runs.last_mut() {
        let kept = run.text.trim_end_matches([' ', '\n', '\t', '\r']).len();
        run.text.truncate(kept);
        if kept > 0 {
            break;
        }
        b.runs.pop();
    }
}

impl Walker {
    fn flush(&mut self) {
        self.break_due = false;
        if let Some(mut b) = self.current.take() {
            trim_end(&mut b);
            if !b.runs.is_empty() || matches!(b.kind, Kind::Cell { .. }) {
                self.runs += b.runs.len();
                self.blocks.push(b);
            }
        }
    }

    fn boundary(&mut self, kind: Kind) {
        if matches!(kind, Kind::Li { .. } | Kind::Cell { .. }) {
            self.break_due = self.current.as_ref().is_some_and(|b| !b.runs.is_empty());
        } else {
            self.flush();
        }
    }

    fn push(&mut self, text: &str, frame: &Frame) {
        let block = self.current.get_or_insert_with(|| Block {
            kind: frame.kind,
            runs: Vec::new(),
        });
        let f = &frame.format;
        let run = Run {
            text: text.to_owned(),
            b: f.b,
            i: f.i,
            u: f.u,
            s: f.s,
            code: f.code && frame.kind != Kind::Pre,
            href: f.href.as_deref().map(str::to_owned),
        };
        match block.runs.last_mut() {
            Some(last)
                if (last.b, last.i, last.u, last.s, last.code, &last.href)
                    == (run.b, run.i, run.u, run.s, run.code, &run.href) =>
            {
                last.text.push_str(text);
            }
            _ => block.runs.push(run),
        }
        self.failed |= self.runs + block.runs.len() > MAX_RUNS;
    }

    fn line_feed(&mut self, frame: &Frame) {
        if let Some(b) = &mut self.current {
            if last_char(b) == Some(' ')
                && let Some(run) = b.runs.last_mut()
            {
                run.text.pop();
            }
            self.push("\n", frame);
        }
    }

    fn text(&mut self, text: &str, frame: &Frame) {
        if text.is_empty() {
            return;
        }
        let blank = text.chars().all(|c| c.is_ascii_whitespace());
        if self.break_due && !blank {
            self.break_due = false;
            self.line_feed(frame);
        }
        if frame.keep_space {
            self.push(text, frame);
            return;
        }
        let last = self.current.as_ref().and_then(last_char);
        let mut spaced = last.is_none_or(|c| c.is_ascii_whitespace());
        let mut out = String::with_capacity(text.len());
        for c in text.chars() {
            if !c.is_ascii_whitespace() {
                out.push(c);
                spaced = false;
            } else if !spaced {
                out.push(' ');
                spaced = true;
            }
        }
        if !out.is_empty() {
            self.push(&out, frame);
        }
    }

    fn start_cell(&mut self) -> Kind {
        self.flush();
        let place = |n: usize| u8::try_from(n.saturating_sub(1));
        self.cols += 1;
        let (Ok(table), Ok(row), Ok(col)) =
            (place(self.tables), place(self.rows), place(self.cols))
        else {
            self.failed = true;
            return Kind::P;
        };
        let kind = Kind::Cell { table, row, col };
        self.current = Some(Block {
            kind,
            runs: Vec::new(),
        });
        kind
    }

    fn enter(&mut self, node: &NodeRef<'_>, parent: &Frame) -> Option<Frame> {
        if node.is_text() {
            self.text(&node.text(), parent);
            return None;
        }
        let name = node.node_name()?;
        let tag: &str = &name;
        let mut frame = Frame {
            breaks: false,
            owns_block: false,
            ..parent.clone()
        };
        if matches!(
            tag,
            "script"
                | "style"
                | "title"
                | "template"
                | "head"
                | "noscript"
                | "iframe"
                | "object"
                | "svg"
                | "math"
                | "select"
                | "textarea"
        ) || node.attr("hidden").is_some()
        {
            return None;
        }
        let style = node.attr("style").unwrap_or_default().to_ascii_lowercase();
        let declared = || {
            style
                .split(';')
                .filter_map(|d| d.split_once(':'))
                .map(|(k, v)| (k.trim(), v.trim()))
        };
        if declared().any(|(k, v)| k == "display" && v.starts_with("none")) {
            return None;
        }
        let in_cell = matches!(parent.kind, Kind::Cell { .. });
        let in_item = in_cell || matches!(parent.kind, Kind::Li { .. });
        let f = &mut frame.format;
        match tag {
            "br" => {
                self.line_feed(parent);
                return None;
            }
            "b" | "strong" => f.b = true,
            "i" | "em" => f.i = true,
            "u" | "ins" => f.u = true,
            "s" | "strike" | "del" => f.s = true,
            "code" | "kbd" | "samp" | "tt" => f.code = true,
            "a" => {
                let href = node.attr("href").filter(|h| h.len() <= MAX_HREF);
                f.href = href.map(|h| Rc::from(&*h));
            }
            "td" | "th" if !in_cell => {
                f.b |= tag == "th";
                frame.kind = self.start_cell();
                frame.owns_block = true;
            }
            "li" if !in_cell => {
                self.flush();
                let (list, level) = parent.list.unwrap_or((List::Ul, 0));
                frame.kind = Kind::Li { list, level };
                frame.owns_block = true;
            }
            "ul" | "ol" | "table" | "tr" | "td" | "th" | "li" | "p" | "div" | "section"
            | "article" | "header" | "footer" | "main" | "aside" | "nav" | "address" | "figure"
            | "figcaption" | "dl" | "dt" | "dd" | "form" | "fieldset" | "hr" | "details"
            | "summary" | "caption" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote"
            | "pre" => {
                self.boundary(parent.kind);
                frame.breaks = true;
            }
            _ => {}
        }
        match tag {
            "ul" | "ol" if !in_cell => {
                let list = if tag == "ul" { List::Ul } else { List::Ol };
                let level = parent.list.map_or(0, |(_, n)| (n + 1).min(MAX_LEVEL));
                frame.list = Some((list, level));
            }
            "table" if !in_cell => {
                self.flush();
                frame.kind = Kind::P;
                frame.list = None;
                self.tables += 1;
                self.rows = 0;
            }
            "tr" if !in_cell => {
                self.rows += 1;
                self.cols = 0;
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" if !in_item => {
                frame.kind = Kind::H(tag.as_bytes()[1] - b'0');
            }
            "blockquote" if !in_item => frame.kind = Kind::Quote,
            "pre" => {
                frame.keep_space = true;
                if !in_item {
                    frame.kind = Kind::Pre;
                }
            }
            _ => {}
        }
        for (key, value) in declared() {
            let f = &mut frame.format;
            match key {
                "font-weight" => {
                    f.b = match value {
                        "bold" | "bolder" => true,
                        v => v.parse::<u32>().is_ok_and(|n| n >= 600),
                    }
                }
                "font-style" => f.i = value.starts_with("italic") || value.starts_with("oblique"),
                "text-decoration" | "text-decoration-line" => {
                    f.u |= value.contains("underline");
                    f.s |= value.contains("line-through");
                }
                "white-space" => {
                    frame.keep_space = value.starts_with("pre") || value == "break-spaces"
                }
                _ => {}
            }
        }
        if matches!(frame.kind, Kind::H(_)) {
            frame.format.b = false;
        }
        if frame.format.href.is_some() {
            frame.format.u = false;
        }
        Some(frame)
    }

    fn leave(&mut self, frame: &Frame) {
        if frame.owns_block {
            self.flush();
        } else if frame.breaks {
            self.boundary(frame.kind);
        }
    }

    fn walk(&mut self, root: &NodeRef<'_>, until: Instant) {
        let mut open = vec![Frame::root()];
        let mut next = root.first_child();
        while let Some(node) = next.take() {
            self.failed |= Instant::now() >= until;
            if self.failed {
                return;
            }
            let entered = open.last().and_then(|parent| self.enter(&node, parent));
            if let Some(frame) = entered {
                if let Some(child) = node.first_child() {
                    open.push(frame);
                    next = Some(child);
                    continue;
                }
                self.leave(&frame);
            }
            let mut at = node;
            while next.is_none() {
                next = at.next_sibling();
                if next.is_none() {
                    let Some(parent) = at.parent().filter(|p| p.id != root.id) else {
                        break;
                    };
                    if let Some(frame) = open.pop() {
                        self.leave(&frame);
                    }
                    at = parent;
                }
            }
        }
        self.flush();
    }
}

struct Trimmed(TreeBuilder<NodeId, Document>);

impl TokenSink for Trimmed {
    type Handle = NodeId;

    fn process_token(&self, mut token: Token, line: u64) -> TokenSinkResult<NodeId> {
        if let Token::TagToken(tag) = &mut token {
            tag.attrs
                .retain(|a| matches!(&*a.name.local, "href" | "style" | "hidden"));
        }
        self.0.process_token(token, line)
    }

    fn end(&self) {
        self.0.end();
    }

    fn adjusted_current_node_present_but_not_in_html_namespace(&self) -> bool {
        self.0
            .adjusted_current_node_present_but_not_in_html_namespace()
    }
}

fn starts_inside_a_table(html: &str) -> bool {
    let Some(rest) = html.trim_start().strip_prefix('<') else {
        return false;
    };
    let end = rest.find(|c: char| !c.is_ascii_alphabetic());
    let name = rest[..end.unwrap_or(rest.len())].to_ascii_lowercase();
    matches!(
        name.as_str(),
        "col" | "colgroup" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th"
    )
}

fn parse_until(html: &str, until: Instant) -> Option<Document> {
    let sink = Document::fragment_sink();
    let body = QualName::new(None, ns!(html), LocalName::from("body"));
    let body = create_element(&sink, body, Vec::new());
    let opts = TreeBuilderOpts {
        scripting_enabled: false,
        drop_doctype: true,
        ..TreeBuilderOpts::default()
    };
    let builder = Trimmed(TreeBuilder::new_for_fragment(sink, body, None, opts));
    let tokenizer = Tokenizer::new(builder, TokenizerOpts::default());
    let input = BufferQueue::default();
    if starts_inside_a_table(html) {
        input.push_back("<table>".into());
    }
    let mut rest = html;
    while !rest.is_empty() {
        let (step, after) = rest.split_at(rest.ceil_char_boundary(STEP));
        rest = after;
        input.push_back(step.into());
        while let TokenizerResult::Script(_) = tokenizer.feed(&input) {}
        if tokenizer.sink.0.sink.tree.len() > MAX_NODES || Instant::now() >= until {
            return None;
        }
    }
    tokenizer.end();
    Some(tokenizer.sink.0.sink)
}

fn has_clipboard_header(html: &str) -> bool {
    let (head, rest) = html.split_at(html.find('<').unwrap_or(html.len()));
    let named = head.lines().any(|line| {
        line.split_once(':').is_some_and(|(key, _)| {
            matches!(
                key,
                "StartHTML" | "EndHTML" | "StartFragment" | "EndFragment" | "SourceURL"
            )
        })
    });
    let before_the_page = ["<html", "<!doctype", "<!--startfragment-->"]
        .iter()
        .any(|p| {
            rest.get(..p.len())
                .is_some_and(|r| r.eq_ignore_ascii_case(p))
        });
    named || (before_the_page && !head.trim().is_empty())
}

pub fn convert(html: &str) -> Option<Vec<u8>> {
    convert_until(html, Instant::now() + CONVERT_LIMIT)
}

fn convert_until(html: &str, until: Instant) -> Option<Vec<u8>> {
    if html.len() > MAX_HTML || has_clipboard_header(html) {
        return None;
    }
    let doc = parse_until(html, until)?;
    let mut walker = Walker::default();
    walker.walk(&doc.root(), until);
    if walker.failed {
        return None;
    }
    let bytes = encode(walker.blocks)?;
    let shown = parse(&bytes).ok()?.text();
    (!shown.trim().is_empty()).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn html(source: &str) -> String {
        let bytes = convert(source).unwrap_or_else(|| panic!("no result: {source:.200}"));
        pastevia_rich::parse(&bytes).unwrap().html().unwrap()
    }

    #[test]
    fn keeps_bold_links_lists_and_tables() {
        let source = r#"<meta charset='utf-8'>
            <p style="margin: 0px; font-weight: 400;">A <b>bold</b> <a style="color: red"
            href="https://example.com/wiki">link</a>.</p>
            <ul style="list-style: disc"><li style="margin: 0">one<ol><li>two</li></ol></li><li><p>three</p><p>four</p></li></ul>
            <table><tbody><tr><th>h</th><td></td></tr><tr><td>a<br>b</td><td><p>c</p><p>d</p></td></tr></tbody></table>
            <h2>head</h2><blockquote><p>quote</p></blockquote>"#;
        assert_eq!(
            html(source),
            "<p>A <b>bold</b> <a href=\"https://example.com/wiki\">link</a>.</p>\
             <ul><li>one<ol><li>two</li></ol></li><li>three<br>four</li></ul>\
             <table><tr><td><b>h</b></td><td></td></tr><tr><td>a<br>b</td><td>c<br>d</td></tr></table>\
             <h2>head</h2><blockquote>quote</blockquote>"
        );
    }

    #[test]
    fn keeps_every_inline_flag() {
        assert_eq!(
            html(
                "<strong>a</strong><em>b</em><u>c</u><ins>d</ins><s>e</s><del>f</del><code>g</code>"
            ),
            "<p><b>a</b><i>b</i><u>cd</u><s>ef</s><code>g</code></p>"
        );
    }

    #[test]
    fn drops_active_and_hidden_content() {
        let source = r#"<style>p{}</style><script>alert(1)</script><title>t</title>
            <template>t</template><img src="https://t.example/x.png" alt="x"><!-- c -->
            <span hidden>h</span><span style="display: none">n</span>
            <p onclick="x()">shown <a href="javascript:alert(1)">text</a></p>"#;
        assert_eq!(html(source), "<p>shown text</p>");
    }

    #[test]
    fn collapses_white_space_outside_pre() {
        assert_eq!(
            html(" <p> a \n\t b<b> c</b> </p>\n<pre>x\n  <code>y</code>\n</pre>"),
            "<p>a b<b> c</b></p><pre>x\n  y</pre>"
        );
        assert_eq!(
            html(r#"<div style="white-space: pre;"><div>  a</div><div>b</div></div>"#),
            "<p>&nbsp;&nbsp;a</p><p>b</p>"
        );
        assert_eq!(html("a\u{A0}\u{A0}b"), "<p>a\u{A0}\u{A0}b</p>");
    }

    #[test]
    fn br_is_a_line_feed() {
        assert_eq!(html("<p>a <br> b<br></p>"), "<p>a<br>b</p>");
    }

    #[test]
    fn style_sets_and_clears_flags() {
        assert_eq!(
            html(r#"<b style="font-weight:normal"><span style="font-weight:700">a</span>b</b>"#),
            "<p><b>a</b>b</p>"
        );
        assert_eq!(
            html(
                r#"<span style="font-style: italic; text-decoration: underline line-through">a</span>"#
            ),
            "<p><i><u><s>a</s></u></i></p>"
        );
    }

    #[test]
    fn nested_tables_stay_in_the_outer_cell() {
        let source = "<table><tr><td>a<table><tr><td>b</td><td>c</td></tr></table></td><td>d</td></tr></table>\
                      <table><tr><td>e</td></tr></table>";
        assert_eq!(
            html(source),
            "<table><tr><td>a<br>b<br>c</td><td>d</td></tr></table><table><tr><td>e</td></tr></table>"
        );
        assert_eq!(
            html("<table><tr><td><ul><li>a</li><li>b</li></ul></td></tr></table>"),
            "<table><tr><td>a<br>b</td></tr></table>"
        );
    }

    #[test]
    fn deep_lists_stop_at_level_3() {
        let source = format!("{}x{}", "<ul><li>".repeat(6), "</li></ul>".repeat(6));
        assert_eq!(
            html(&source),
            "<ul><ul><ul><ul><li>x</li></ul></ul></ul></ul>"
        );
    }

    #[test]
    fn tables_past_the_limits_give_none() {
        let row = |cells: usize| format!("<tr>{}</tr>", "<td>a</td>".repeat(cells));
        let table = |rows: usize, cells| format!("<table>{}</table>", row(cells).repeat(rows));
        assert!(convert(&table(100, 20)).is_some());
        assert!(convert(&table(1, 21)).is_none());
        assert!(convert(&table(101, 1)).is_none());
        assert!(convert(&table(300, 1)).is_none());
        assert!(convert(&table(1, 1).repeat(50)).is_some());
        assert!(convert(&table(1, 1).repeat(51)).is_none());
    }

    #[test]
    fn deep_nesting_does_not_overflow() {
        let source = format!("{}x", "<span>".repeat(100_000));
        let far = Instant::now() + Duration::from_secs(60);
        let bytes = convert_until(&source, far).unwrap();
        let doc = pastevia_rich::parse(&bytes).unwrap();
        assert_eq!(doc.html().unwrap(), "<p>x</p>");
    }

    #[test]
    fn refuses_html_over_1_mib() {
        let far = Instant::now() + Duration::from_secs(60);
        let source = |len: usize| format!("x<!--{}-->", "a".repeat(len - 8));
        assert!(convert_until(&source(MAX_HTML), far).is_some());
        assert!(convert_until(&source(MAX_HTML + 1), far).is_none());
    }

    #[test]
    fn html_that_still_has_its_clipboard_header_is_refused() {
        let page = "<html>\r\n<body>\r\n<!--StartFragment--><p>a</p><!--EndFragment-->\r\n</body>\r\n</html>";
        let url = "SourceURL:https://example.com/private?token=1\r\n";
        for source in [
            format!("Version:0.9\r\nStartHTML:0000000105\r\nEndHTML:0000000187\r\n{url}{page}"),
            format!("Version:0.9\r\nStartFragment:-1\r\nEndFragment:-1\r\n{url}{page}"),
            format!("{url}<p>a</p>"),
            format!("{url}a"),
            format!("ate?token=1\r\n{page}"),
            "ate?token=1\r\n<!DOCTYPE html><p>a</p>".to_owned(),
            "ate?token=1\r\n<!--StartFragment--><p>a</p>".to_owned(),
        ] {
            assert!(convert(&source).is_none(), "{source}");
        }
    }

    #[test]
    fn fragments_that_look_a_little_like_a_header_are_kept() {
        for (source, want) in [
            (
                "Note: see https://example.com",
                "<p>Note: see https://example.com</p>",
            ),
            ("Version: 2<br>b", "<p>Version: 2<br>b</p>"),
            ("<p>SourceURL:x</p>", "<p>SourceURL:x</p>"),
            ("\r\n<html><body><p>a</p></body></html>", "<p>a</p>"),
            ("<!--StartFragment--><p>a</p><!--EndFragment-->", "<p>a</p>"),
        ] {
            assert_eq!(html(source), want);
        }
    }

    #[test]
    fn html_without_text_gives_none() {
        for source in [
            "",
            " \n ",
            "<p></p>",
            "<img src=x>",
            "<table><tr><td></td></tr></table>",
        ] {
            assert!(convert(source).is_none(), "{source}");
        }
        assert!(convert("\u{200B}").is_none());
    }

    fn reopened(tags: &str) -> String {
        format!("<p>{tags}{}", "</p><p>x".repeat(1_500))
    }

    #[test]
    fn stops_when_the_parser_multiplies_nodes() {
        let tags = |n: usize| {
            (0..n)
                .map(|i| format!("<b style=x{i}>"))
                .collect::<String>()
        };
        assert!(convert(&reopened(&tags(5))).is_some());
        assert!(convert(&reopened(&tags(500))).is_none());
    }

    #[test]
    fn only_used_attributes_reach_the_tree() {
        let far = Instant::now() + Duration::from_secs(60);
        let source = "<a id=1 href=x onclick=y class=z style=s hidden>a</a>";
        let doc = parse_until(source, far).unwrap();
        let kept = doc.select("a").nodes()[0].attrs();
        let names: Vec<_> = kept.iter().map(|a| a.name.local.to_string()).collect();
        assert_eq!(names, ["href", "style", "hidden"]);
    }

    #[test]
    fn stops_at_the_deadline() {
        let start = Instant::now();
        assert!(convert_until("<p>x</p>", start + Duration::from_secs(60)).is_some());
        assert!(convert_until("<p>x</p>", start).is_none());
        let source = "<div>".repeat(200_000);
        assert!(convert_until(&source, Instant::now() + Duration::from_millis(200)).is_none());
        assert!(start.elapsed() < Duration::from_secs(20));
    }

    fn walked(source: &str) -> Walker {
        let far = Instant::now() + Duration::from_secs(60);
        let mut walker = Walker::default();
        walker.walk(&parse_until(source, far).unwrap().root(), far);
        walker
    }

    #[test]
    fn walk_stops_past_10_000_runs() {
        let source = |pairs: usize| {
            let href = "a".repeat(1_900);
            let runs = "<b>x</b>y".repeat(pairs);
            format!(r#"<a href="https://e.com/{href}">{runs}</a>"#)
        };
        assert!(!walked(&source(5_000)).failed);
        let past = walked(&source(20_000));
        assert!(past.failed);
        let runs: usize = past.blocks.iter().map(|b| b.runs.len()).sum();
        assert!(runs <= MAX_RUNS + 1, "{runs}");
    }

    #[test]
    fn long_targets_are_not_copied() {
        let href = |len: usize| {
            let source = format!("<a href=\"{}\">x</a>", "a".repeat(len));
            walked(&source).blocks[0].runs[0].href.clone()
        };
        assert_eq!(href(MAX_HREF).map(|h| h.len()), Some(MAX_HREF));
        assert_eq!(href(MAX_HREF + 1), None);
    }

    #[test]
    fn rows_without_their_table_stay_a_table() {
        let rows =
            "<tr height=20><td>Name</td><td>Qty</td></tr>\r\n<tr><td>Apple</td><td>3</td></tr>";
        let table =
            "<table><tr><td>Name</td><td>Qty</td></tr><tr><td>Apple</td><td>3</td></tr></table>";
        for before in [
            "",
            "\r\n <col width=64 span=2>",
            "<COLGROUP><col></COLGROUP>",
        ] {
            assert_eq!(html(&format!("{before}{rows}")), table, "{before}");
        }
        assert_eq!(
            html("<td>a</td><td>b</td>"),
            "<table><tr><td>a</td><td>b</td></tr></table>"
        );
        assert_eq!(html("<track>a"), "<p>a</p>");
    }
}
