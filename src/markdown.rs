use crate::document::MAX_HTML;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html};
use std::{fmt, mem, sync::Arc};

fn events(source: &str) -> Parser<'_> {
    Parser::new_ext(
        source,
        Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH,
    )
}

fn web_address(s: &str) -> Option<String> {
    if s.len() > 4096
        || s.contains(['\\', '\0'])
        || s.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let address = url::Url::parse(s).ok()?;
    (matches!(address.scheme(), "http" | "https")
        && address.has_host()
        && address.username().is_empty()
        && address.password().is_none())
    .then(|| address.into())
}

struct Html(String);

impl fmt::Write for Html {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if s.len() > MAX_HTML - self.0.len() {
            return Err(fmt::Error);
        }
        self.0.push_str(s);
        Ok(())
    }
}

pub fn export(source: &str, name: &str) -> Result<Vec<u8>, String> {
    let mut out = Html(String::from(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="referrer" content="no-referrer">
<meta http-equiv="x-dns-prefetch-control" content="off">
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
body{max-width:52rem;margin:3rem auto;padding:0 1.5rem;font:17px/1.65 system-ui,sans-serif;color:#1c283b;overflow-wrap:anywhere}
h1,h2,h3{line-height:1.25;margin-top:1.6em}h1,h2{border-bottom:1px solid #d9e1ec;padding-bottom:.35em}
a{color:#1265b1}blockquote{color:#485f76;margin:1rem 0;padding-left:1rem;border-left:4px solid #1265b1}
code,pre{background:#eef3f8;border-radius:.35em}code{padding:.15em .28em}pre{padding:1rem;overflow:auto}pre code{padding:0}
table{border-collapse:collapse;display:block;overflow:auto}th{background:#eef3f8}td,th{padding:.45em .8em;border:1px solid #cad6e5}
</style><title>"#,
    ));
    // Only the serializer produces markup. Raw HTML becomes literal text;
    // images become alt text, never a request, even in the exported document.
    let mut linked = Vec::new();
    let safe = events(source).filter_map(|event| match event {
        Event::Html(raw) | Event::InlineHtml(raw) => Some(Event::Text(raw)),
        Event::Start(Tag::Image { .. }) => Some(Event::Text("[Image: ".into())),
        Event::End(TagEnd::Image) => Some(Event::Text("]".into())),
        Event::Start(Tag::Link { dest_url, .. }) => {
            let address = web_address(&dest_url);
            linked.push(address.is_some());
            address.map(|url| {
                Event::Start(Tag::Link {
                    link_type: pulldown_cmark::LinkType::Inline,
                    dest_url: url.into(),
                    title: "".into(),
                    id: "".into(),
                })
            })
        }
        Event::End(TagEnd::Link) => linked.pop().unwrap_or(false).then_some(event),
        _ => Some(event),
    });
    let size_error = |_| "HTML would exceed 8 MiB. Export a shorter document.".to_owned();
    html::write_html_fmt(&mut out, std::iter::once(Event::Text(name.into())))
        .map_err(size_error)?;
    fmt::Write::write_str(&mut out, "</title></head><body><main>\n").map_err(size_error)?;
    html::write_html_fmt(&mut out, safe).map_err(size_error)?;
    fmt::Write::write_str(&mut out, "</main></body></html>\n").map_err(size_error)?;
    Ok(out.0.into_bytes())
}

#[derive(Clone, Default, PartialEq)]
pub struct Style {
    pub bold: usize,
    pub italic: usize,
    pub strike: usize,
    pub code: bool,
    pub link: Option<Arc<str>>,
}

pub struct Span {
    pub text: String,
    pub style: Style,
}

#[derive(Default)]
pub enum Kind {
    #[default]
    Prose,
    Heading(usize, usize),
    Code(String),
    Table {
        columns: Vec<Alignment>,
        rows: Vec<Vec<Vec<Span>>>,
    },
    Rule,
}

#[derive(Default)]
pub struct Block {
    pub kind: Kind,
    pub list_depth: usize,
    pub quoted: bool,
    pub marker: String,
    pub spans: Vec<Span>,
}

pub struct Heading {
    pub level: usize,
    pub name: String,
    pub byte: usize,
    pub line: usize,
}

#[derive(Default)]
pub struct Page {
    pub blocks: Vec<Block>,
    pub headings: Vec<Heading>,
}

#[derive(Default)]
struct Builder {
    page: Page,
    current: Block,
    style: Style,
    lists: Vec<Option<u64>>,
    quotes: usize,
    link_bytes: usize,
}

impl Builder {
    fn text(&mut self, value: &str, code: bool) {
        let mut style = self.style.clone();
        style.code = code;
        if let Some(last) = self.current.spans.last_mut()
            && last.style == style
        {
            last.text.push_str(value);
        } else {
            self.current.spans.push(Span {
                text: value.into(),
                style,
            });
        }
    }

    fn flush(&mut self) {
        let mut block = mem::take(&mut self.current);
        block.list_depth = self.lists.len();
        block.quoted = self.quotes > 0;
        match &block.kind {
            Kind::Prose if block.spans.is_empty() && block.marker.is_empty() => return,
            Kind::Heading(level, byte) => {
                let name: String = block.spans.iter().map(|s| s.text.as_str()).collect();
                self.page.headings.push(Heading {
                    level: *level,
                    name: if name.is_empty() {
                        "(Untitled heading)".into()
                    } else {
                        name
                    },
                    byte: *byte,
                    line: 0,
                });
            }
            Kind::Code(_) => {
                if let Some(last) = block.spans.last_mut()
                    && last.text.ends_with('\n')
                {
                    last.text.pop();
                }
            }
            _ => {}
        }
        self.page.blocks.push(block);
    }

    fn event(&mut self, event: Event<'_>, byte: usize) {
        use Event::{End, Start};
        match event {
            Start(Tag::Heading { level, .. }) => {
                self.current.kind = Kind::Heading(level as usize, byte)
            }
            Start(Tag::CodeBlock(kind)) => {
                let lang = match kind {
                    CodeBlockKind::Indented => "",
                    CodeBlockKind::Fenced(ref name) => name.split_whitespace().next().unwrap_or(""),
                };
                self.current.kind = Kind::Code(lang.into());
            }
            Start(Tag::HtmlBlock) => self.current.kind = Kind::Code("html · literal".into()),
            Start(Tag::List(first)) => {
                self.flush();
                self.lists.push(first);
            }
            Start(Tag::Item) => {
                self.flush();
                self.current.marker = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let marker = format!("{n}.");
                        *n = n.saturating_add(1);
                        marker
                    }
                    _ => "•".into(),
                };
            }
            Start(Tag::BlockQuote(_)) => {
                self.flush();
                self.quotes += 1;
            }
            Start(Tag::Table(columns)) => {
                self.current.kind = Kind::Table {
                    columns,
                    rows: Vec::new(),
                };
            }
            Start(Tag::TableHead | Tag::TableRow) => {
                if let Kind::Table { rows, .. } = &mut self.current.kind {
                    rows.push(Vec::new());
                }
            }
            End(TagEnd::TableCell) => {
                if let Kind::Table { rows, .. } = &mut self.current.kind
                    && let Some(row) = rows.last_mut()
                {
                    row.push(mem::take(&mut self.current.spans));
                }
            }
            Start(Tag::Strong) => self.style.bold += 1,
            Start(Tag::Emphasis) => self.style.italic += 1,
            Start(Tag::Strikethrough) => self.style.strike += 1,
            Start(Tag::Link { dest_url, .. }) => {
                self.link_bytes += dest_url.len();
                self.style.link = web_address(&dest_url).map(Into::into);
            }
            Start(Tag::Image { .. }) => self.text("[Image: ", false),
            End(TagEnd::Image) => self.text("]", false),
            End(TagEnd::Link) => self.style.link = None,
            End(TagEnd::Strong) => self.style.bold -= 1,
            End(TagEnd::Emphasis) => self.style.italic -= 1,
            End(TagEnd::Strikethrough) => self.style.strike -= 1,
            End(TagEnd::List(_)) => {
                self.flush();
                self.lists.pop();
            }
            End(TagEnd::BlockQuote(_)) => {
                self.flush();
                self.quotes -= 1;
            }
            End(
                TagEnd::Item
                | TagEnd::Heading(_)
                | TagEnd::Paragraph
                | TagEnd::CodeBlock
                | TagEnd::HtmlBlock
                | TagEnd::Table,
            ) => self.flush(),
            Event::Text(s) => self.text(&s, false),
            Event::Html(s) | Event::InlineHtml(s) | Event::Code(s) => self.text(&s, true),
            Event::SoftBreak => self.text(" ", false),
            Event::HardBreak => self.text("\n", false),
            Event::TaskListMarker(done) => {
                self.current.marker = if done { "☑" } else { "☐" }.into();
            }
            Event::Rule => {
                self.flush();
                self.current.kind = Kind::Rule;
                self.flush();
            }
            _ => {}
        }
    }
}

pub fn render(source: &str) -> Result<Page, String> {
    let mut b = Builder::default();
    for (n, (event, offset)) in events(source).into_offset_iter().enumerate() {
        if n >= 50_000
            || b.page.blocks.len() >= 5_000
            || b.link_bytes > 2 * 1024 * 1024
            || matches!(&event, Event::Start(Tag::Table(columns)) if columns.len() > 64)
        {
            return Err("This document is too complex for live view. Source editing, saving and HTML export are still available.".into());
        }
        b.event(event, offset.start);
    }
    b.flush();
    let (mut last, mut line) = (0, 1);
    for h in &mut b.page.headings {
        line += source[last..h.byte].matches('\n').count();
        h.line = line;
        last = h.byte;
    }
    Ok(b.page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_preview_tracks_outline_nested_lists_tasks_code_and_table_cells() {
        let source = "# Café *one*\n\n3. **Hello**\n   - [x] done\n\n> ~~old~~ `new`\n\n## Details\n\n```rs\nlet x = 1;\n```\n\n|A|B|\n|-|:-:|\n|*hi*|[url](https://example.org)|\n";
        let page = render(source).unwrap();
        assert_eq!(page.headings[0].name, "Café one");
        assert_eq!(page.headings[1].line, 8);
        assert!(source[page.headings[1].byte..].starts_with("## Details"));
        let blocks = page.blocks;
        assert_eq!(blocks[1].marker, "3.");
        assert_eq!(blocks[1].spans[0].style.bold, 1);
        assert_eq!((blocks[2].list_depth, blocks[2].marker.as_str()), (2, "☑"));
        assert!(blocks[3].quoted);
        assert_eq!(blocks[3].spans[0].style.strike, 1);
        assert!(blocks[3].spans.last().unwrap().style.code);
        assert!(matches!(&blocks[5].kind, Kind::Code(lang) if lang == "rs"));
        assert_eq!(blocks[5].spans[0].text, "let x = 1;");
        let Kind::Table { columns, rows } = &blocks[6].kind else {
            panic!("expected table")
        };
        assert_eq!(columns[1], Alignment::Center);
        assert_eq!(rows[1][0][0].style.italic, 1);
        assert_eq!(
            rows[1][1][0].style.link.as_deref(),
            Some("https://example.org/")
        );
    }

    #[test]
    fn export_escapes_html_and_prevents_automatic_requests_and_unsafe_targets() {
        let input = "<script>alert(1)</script>\n\nx <img src=bad> ![alt](https://example.org/image)\n\n[ok](https://example.org/path?q=1&x=2) [bad](javascript:alert(1)) [entity](jav&#x61;script:go) [local](file:///test) [net](//example.org) [user](https://name@example.org/)\n\n**word**\n";
        let output = String::from_utf8(export(input, "</title><script>bad").unwrap()).unwrap();
        assert!(!output.contains("<script"));
        assert!(!output.contains("<img"));
        assert!(!output.contains("example.org/image"));
        assert_eq!(output.matches("href=").count(), 1);
        assert!(output.contains("https://example.org/path?q=1&amp;x=2"));
        assert!(output.contains("default-src 'none'"));
        assert!(output.contains("<strong>word</strong>"));
        assert!(output.contains("[Image: alt]"));
    }

    #[test]
    fn complex_preview_does_not_truncate_the_export() {
        let input = "paragraph\n\n".repeat(5_010);
        assert!(render(&input).is_err());
        let html = String::from_utf8(export(&input, "doc").unwrap()).unwrap();
        assert_eq!(html.matches("<p>").count(), 5_010);
    }
}
