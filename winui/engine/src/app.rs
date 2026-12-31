use anyhow::{Context, Result, bail, ensure};
use rusty_markdowneditor_engine::{
    document::{self, Document, Outcome, WritePlan},
    edit::{self, Format},
    markdown::{self, Kind, Span},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashMap, ops::Range, path::PathBuf};

#[derive(Default)]
pub struct Engine {
    doc: Document,
    pending: Option<(WritePlan, bool)>,
}

fn checked<T>(result: Result<T, String>) -> Result<T> {
    result.map_err(anyhow::Error::msg)
}

fn path(request: &Value) -> Result<PathBuf> {
    let input = match request.get("paths") {
        None => &request["path"],
        Some(Value::Array(paths)) if paths.len() == 1 => &paths[0],
        _ => bail!("Open a single Markdown or plain text file at a time."),
    };
    let path = PathBuf::from(input.as_str().context("Choose a file.")?);
    ensure!(
        crate::store::local(&path),
        "Choose a file on a local drive."
    );
    Ok(path)
}

fn source(request: &Value) -> Result<String> {
    let text = document::normalize(request["text"].as_str().context("Missing document text.")?);
    ensure!(
        text.len() <= document::MAX_BYTES && !text.contains('\0'),
        "Use UTF-8 text up to 512 KiB."
    );
    Ok(text)
}

// WinUI uses UTF-16 offsets, the formatting module uses Unicode scalars,
// and the parser and matcher return byte offsets.
fn scalar(text: &str, offset: usize) -> Result<usize> {
    let mut units = 0;
    for (i, c) in text.chars().enumerate() {
        if units == offset {
            return Ok(i);
        }
        units += c.len_utf16();
        ensure!(units <= offset, "Selection splits a Unicode character.");
    }
    ensure!(units == offset, "Selection outside the document.");
    Ok(text.chars().count())
}

fn selection(text: &str, chars: Range<usize>) -> (usize, usize) {
    let start = edit::byte_at(text, chars.start);
    let end = edit::byte_at(text, chars.end);
    (
        text[..start].encode_utf16().count(),
        text[start..end].encode_utf16().count(),
    )
}

// A single native replacement keeps the editor's undo history. Measure only complete scalars.
fn difference(before: &str, after: &str) -> (usize, usize, usize) {
    let prefix: usize = before
        .chars()
        .zip(after.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let suffix: usize = before[prefix..]
        .chars()
        .rev()
        .zip(after[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    (
        before[..prefix].encode_utf16().count(),
        before[prefix..before.len() - suffix].encode_utf16().count(),
        after[prefix..after.len() - suffix].encode_utf16().count(),
    )
}

#[derive(Deserialize)]
struct Cursor {
    start: usize,
    end: usize,
}

fn tool(doc: &Document, request: &Value, op: &str) -> Result<Value> {
    let text = source(request)?;
    let cursor: Cursor = serde_json::from_value(request.clone())?;
    ensure!(cursor.start <= cursor.end, "Invalid selection.");
    let selected = scalar(&text, cursor.start)?..scalar(&text, cursor.end)?;
    let mut count = 0;
    let change = if op == "format" {
        let kind = match request["kind"].as_str().unwrap_or_default() {
            "bold" => Format::Bold,
            "italic" => Format::Italic,
            "strike" => Format::Strike,
            "code" => Format::Code,
            "link" => Format::Link,
            "h1" => Format::Heading(1),
            "h2" => Format::Heading(2),
            "h3" => Format::Heading(3),
            "plain" => Format::Heading(0),
            "quote" => Format::Quote,
            "bullets" => Format::Bullets,
            "numbers" => Format::Numbers,
            "tasks" => Format::Tasks,
            "fence" => Format::Fence,
            "table" => Format::Table,
            "rule" => Format::Rule,
            _ => bail!("Choose a formatting tool."),
        };
        edit::format(&text, selected, kind)
    } else {
        let query = request["query"].as_str().context("Enter text to find.")?;
        ensure!(
            (1..=256).contains(&query.chars().count()),
            "Enter 1 to 256 characters to find."
        );
        let hits = edit::find(&text, query, request["matchCase"] == true);
        if hits.is_empty() {
            return Ok(json!({"total":0}));
        }
        let first = edit::byte_at(&text, selected.start);
        let after = edit::byte_at(&text, selected.end);
        let index = if request["back"] == true {
            hits.partition_point(|hit| hit.start < first)
                .checked_sub(1)
                .unwrap_or(hits.len() - 1)
        } else {
            let from = if op == "find" { after } else { first };
            hits.partition_point(|hit| hit.start < from) % hits.len()
        };
        if op == "find" {
            let (start, length) = selection(&text, edit::chars_at(&text, hits[index].clone()));
            return Ok(json!({"start":start,"length":length,"total":hits.len(),"index":index+1}));
        }
        let replacement = request["replacement"]
            .as_str()
            .context("Missing replacement text.")?;
        ensure!(
            replacement.chars().count() <= 1024,
            "Use at most 1,024 characters for replacement."
        );
        let chosen = if op == "replaceAll" {
            &hits[..]
        } else {
            &hits[index..=index]
        };
        count = chosen.len();
        checked(edit::replace(&text, chosen, replacement))?
    };
    checked(doc.check_edit(&change.text))?;
    let (start, length) = selection(&change.text, change.selection);
    let (from, removed, inserted) = difference(&text, &change.text);
    Ok(
        json!({"text":change.text,"start":start,"length":length,"total":count,
        "from":from,"removed":removed,"inserted":inserted}),
    )
}

fn spans(items: &[Span], links: &mut HashMap<String, usize>) -> Vec<Value> {
    items
        .iter()
        .map(|span| {
            let style = &span.style;
            let link = style.link.as_deref().map(|url| {
                let index = links.len();
                *links.entry(url.to_owned()).or_insert(index)
            });
            json!({"text":span.text,"bold":style.bold > 0,"italic":style.italic > 0,
               "strike":style.strike > 0,"code":style.code,"link":link})
        })
        .collect()
}

fn render(text: &str) -> Value {
    let page = match markdown::render(text) {
        Ok(page) => page,
        Err(reason) => return json!({"unavailable":reason}),
    };
    let mut links = HashMap::new();
    let blocks: Vec<_> = page
        .blocks
        .iter()
        .map(|b| {
            let mut block = json!({"depth":b.list_depth,"marker":b.marker,"quote":b.quoted,
                               "spans":spans(&b.spans, &mut links)});
            match &b.kind {
                Kind::Prose => {}
                Kind::Heading(level, _) => block["heading"] = json!(level),
                Kind::Code(lang) => block["code"] = json!(lang),
                Kind::Rule => block["rule"] = json!(true),
                Kind::Table { columns, rows } => {
                    block["align"] =
                        json!(columns.iter().map(|a| format!("{a:?}")).collect::<Vec<_>>());
                    block["rows"] = json!(
                        rows.iter()
                            .map(|row| row
                                .iter()
                                .map(|cell| spans(cell, &mut links))
                                .collect::<Vec<_>>())
                            .collect::<Vec<_>>()
                    );
                }
            }
            block
        })
        .collect();
    let mut urls = vec![String::new(); links.len()];
    for (url, index) in links {
        urls[index] = url;
    }
    let (mut offset, mut last) = (0, 0);
    let headings: Vec<_> = page
        .headings
        .iter()
        .map(|h| {
            offset += text[last..h.byte].encode_utf16().count();
            last = h.byte;
            json!({"name":h.name,"level":h.level,"line":h.line,"start":offset})
        })
        .collect();
    json!({"blocks":blocks,"headings":headings,"links":urls,"words":text.split_whitespace().count()})
}

impl Engine {
    fn write(&mut self, mut plan: WritePlan, html: bool) -> Result<Value> {
        if matches!(checked(plan.commit())?, Outcome::Conflict) {
            let state = if plan.expected.is_some() {
                "exists or changed on disk"
            } else {
                "was deleted"
            };
            self.pending = Some((plan, html));
            return Ok(json!({"conflict":state}));
        }
        if !html {
            self.doc.saved(plan);
        }
        Ok(json!({"encoding":self.doc.encoding()}))
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        let op = request["op"].as_str().context("Missing command.")?;
        match op {
            "new" | "open" => {
                let next = if op == "open" {
                    checked(Document::open(path(request)?))?
                } else {
                    Document::default()
                };
                self.pending = None;
                self.doc = next;
                Ok(json!({"text":self.doc.text,"encoding":self.doc.encoding()}))
            }
            "render" => Ok(render(&source(request)?)),
            "format" | "find" | "replace" | "replaceAll" => tool(&self.doc, request, op),
            "save" | "export" => {
                self.pending = None;
                let path = path(request)?;
                let text = source(request)?;
                let html = op == "export";
                let plan = if html {
                    checked(document::validate_path(&path, true))?;
                    let data = checked(markdown::export(&text, self.doc.name()))?;
                    WritePlan {
                        path,
                        data: data.into(),
                        expected: None,
                    }
                } else {
                    checked(self.doc.check_edit(&text))?;
                    self.doc.text = text;
                    checked(self.doc.save_to(path))?
                };
                self.write(plan, html)
            }
            "confirmWrite" => {
                ensure!(
                    request["confirmed"] == true,
                    "Confirm the replacement first."
                );
                let (plan, html) = self.pending.take().context("No pending replacement.")?;
                self.write(plan, html)
            }
            _ => bail!("Unknown Markdown Editor command."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn winui_offsets_wrap_and_find_astral_characters() -> Result<()> {
        let mut app = Engine::default();
        let doc = "😀\r# 猫🐈";
        let render = app.handle(&json!({"op":"render","text":doc}))?;
        assert_eq!(render["headings"][0]["start"], 3);
        let result =
            app.handle(&json!({"op":"format","text":doc,"start":6,"end":8,"kind":"bold"}))?;
        assert_eq!(result["text"], "😀\n# 猫**🐈**");
        assert_eq!(result["from"], 6);
        assert_eq!(result["removed"], 2);
        assert_eq!(result["inserted"], 6);
        assert_eq!(
            (result["start"].as_u64(), result["length"].as_u64()),
            (Some(8), Some(2))
        );
        let hit = app.handle(&json!({"op":"find","text":doc,"start":0,"end":0,"query":"🐈"}))?;
        assert_eq!(hit["start"], 6);
        assert!(
            app.handle(&json!({"op":"format","text":doc,"start":1,"end":2,"kind":"bold"}))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn drops_reject_batches_without_losing_encoding_and_edits_replace_whole_scalars() -> Result<()>
    {
        let dir = tempfile::tempdir_in("src")?;
        let a = std::path::absolute(dir.path().join("draft.md"))?;
        let b = a.with_file_name("other.txt");
        fs::write(&a, "\u{feff}😀 hello 😸\r\n")?;
        fs::write(&b, "Other")?;
        let mut app = Engine::default();
        let loaded = app.handle(&json!({"op":"open","paths":[a]}))?;
        assert!(app.handle(&json!({"op":"open","paths":[a,b]})).is_err());
        let edit = app.handle(&json!({"op":"replace","text":loaded["text"],"query":"😸","replacement":"😺","start":0,"end":0}))?;
        assert_eq!(edit["from"], 9);
        assert_eq!(edit["removed"], 2);
        assert_eq!(edit["inserted"], 2);
        app.handle(&json!({"op":"save","path":a,"text":edit["text"]}))?;
        assert_eq!(fs::read_to_string(a)?, "\u{feff}😀 hello 😺\r\n");
        Ok(())
    }

    #[test]
    fn replacement_confirms_actual_bytes_and_html_leaves_source_untouched() -> Result<()> {
        let dir = tempfile::tempdir_in("src")?;
        let path = std::path::absolute(dir.path().join("source.md"))?;
        let html = path.with_extension("html");
        let mut app = Engine::default();
        fs::write(&path, "original\r\n")?;
        app.handle(&json!({"op":"open","path":path}))?;
        fs::write(&path, "external")?;
        let pending = app.handle(&json!({"op":"save","path":path,"text":"draft\n"}))?;
        assert!(pending["conflict"].is_string());
        fs::write(&path, "newer")?;
        let confirm = json!({"op":"confirmWrite","confirmed":true});
        assert!(app.handle(&confirm)?["conflict"].is_string());
        assert_eq!(fs::read_to_string(&path)?, "newer");
        app.handle(&confirm)?;
        app.handle(&json!({"op":"export","path":html,"text":"# Unsaved"}))?;
        assert!(fs::read_to_string(html)?.contains("<h1>Unsaved</h1>"));
        assert_eq!(fs::read_to_string(path)?, "draft\r\n");
        Ok(())
    }
}
