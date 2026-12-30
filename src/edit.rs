use crate::document::MAX_BYTES;
use std::ops::Range;

#[derive(Clone, Copy)]
pub enum Format {
    Heading(usize),
    Bold,
    Italic,
    Strike,
    Code,
    Link,
    Quote,
    Bullets,
    Numbers,
    Tasks,
    Fence,
    Table,
    Rule,
}

pub struct Edit {
    pub text: String,
    pub selection: Range<usize>,
}

// egui cursors count Unicode scalar values. Parser, search and String edits use bytes.
pub fn byte_at(text: &str, index: usize) -> usize {
    text.char_indices()
        .nth(index)
        .map_or(text.len(), |(n, _)| n)
}

pub fn chars_at(text: &str, bytes: Range<usize>) -> Range<usize> {
    let start = text[..bytes.start].chars().count();
    start..start + text[bytes].chars().count()
}

fn ticks(s: &str) -> usize {
    s.split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default()
        + 1
}

fn inline(s: &str, mut range: Range<usize>, op: Format) -> Edit {
    let selected = &s[range.clone()];
    let (mut mark, hint) = match op {
        Format::Bold => ("**".to_owned(), "bold text"),
        Format::Italic => ("*".into(), "emphasis"),
        Format::Strike => ("~~".into(), "deleted text"),
        Format::Code => ("`".repeat(ticks(selected)), "code"),
        Format::Link => ("[".into(), "link text"),
        _ => unreachable!(),
    };
    let mut text = s.to_owned();
    let content = if selected.is_empty() { hint } else { selected };
    let start = s[..range.start].chars().count();
    let end = start + content.chars().count();
    if matches!(op, Format::Link) {
        text.replace_range(range, &format!("[{content}](https://)"));
        return Edit {
            text,
            selection: end + 3..end + 11,
        };
    }
    if !selected.is_empty()
        && s[..range.start].ends_with(&mark)
        && s[range.end..].starts_with(&mark)
    {
        range.start -= mark.len();
        range.end += mark.len();
        text.replace_range(range, content);
        return Edit {
            text,
            selection: start - mark.len()..end - mark.len(),
        };
    }
    let mut closer = mark.clone();
    if matches!(op, Format::Code) && (content.starts_with('`') || content.ends_with('`')) {
        mark.push(' ');
        closer.insert(0, ' ');
    }
    text.replace_range(range, &format!("{mark}{content}{closer}"));
    Edit {
        text,
        selection: start + mark.len()..end + mark.len(),
    }
}

fn without_heading(s: &str) -> &str {
    let body = s.trim_start_matches('#');
    if (1..=6).contains(&(s.len() - body.len())) {
        body.strip_prefix(' ').unwrap_or(s)
    } else {
        s
    }
}

fn block(s: &str, mut range: Range<usize>, op: Format) -> Edit {
    if !range.is_empty() && s[range.clone()].ends_with('\n') {
        range.end -= 1;
    }
    range.start = s[..range.start].rfind('\n').map_or(0, |p| p + 1);
    range.end += s[range.end..].find('\n').unwrap_or(s.len() - range.end);
    let content = &s[range.clone()];
    let start = s[..range.start].chars().count();
    let mut text = s.to_owned();
    if matches!(op, Format::Fence) {
        let fence = "`".repeat(ticks(content).max(3));
        let code = if content.is_empty() { "code" } else { content };
        text.replace_range(range, &format!("{fence}\n{code}\n{fence}"));
        let pos = start + fence.len() + 1;
        return Edit {
            text,
            selection: pos..pos + code.chars().count(),
        };
    }

    let prefix = |i: usize| match op {
        Format::Heading(0) => String::new(),
        Format::Heading(n) => format!("{} ", "#".repeat(n)),
        Format::Bullets => "- ".into(),
        Format::Numbers => format!("{}. ", i + 1),
        Format::Tasks => "- [ ] ".into(),
        Format::Quote => "> ".into(),
        _ => unreachable!(),
    };
    let remove = !matches!(op, Format::Heading(_))
        && content
            .split('\n')
            .enumerate()
            .all(|(i, line)| line.starts_with(&prefix(i)));
    let lines: Vec<_> = content
        .split('\n')
        .enumerate()
        .map(|(i, line)| {
            let marker = prefix(i);
            if remove {
                line[marker.len()..].to_owned()
            } else if matches!(op, Format::Heading(_)) {
                marker + without_heading(line)
            } else {
                marker + line
            }
        })
        .collect();
    let changed = lines.join("\n");
    text.replace_range(range, &changed);
    let end = start + changed.chars().count();
    let first = if remove || lines.len() > 1 {
        start
    } else {
        start + prefix(0).len()
    };
    Edit {
        text,
        selection: first..end,
    }
}

pub fn format(text: &str, selection: Range<usize>, op: Format) -> Edit {
    let range = byte_at(text, selection.start)..byte_at(text, selection.end);
    match op {
        Format::Bold | Format::Italic | Format::Strike | Format::Code | Format::Link => {
            inline(text, range, op)
        }
        Format::Table | Format::Rule => {
            let at = range.end;
            let (snippet, select) = match op {
                Format::Table => (
                    "| Column | Value |\n| --- | --- |\n| Item | Detail |\n\n",
                    2..8,
                ),
                _ => ("---\n\n", 5..5),
            };
            let prefix = if at == 0 || text[..at].ends_with("\n\n") {
                ""
            } else if text[..at].ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let start = text[..at].chars().count() + prefix.len();
            let mut out = text.to_owned();
            out.insert_str(at, &format!("{prefix}{snippet}"));
            Edit {
                text: out,
                selection: start + select.start..start + select.end,
            }
        }
        _ => block(text, range, op),
    }
}

pub fn find(text: &str, query: &str, match_case: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(query))
        .case_insensitive(!match_case)
        .build()
    else {
        return Vec::new();
    };
    pattern.find_iter(text).map(|m| m.range()).collect()
}

pub fn replace(text: &str, ranges: &[Range<usize>], replacement: &str) -> Result<Edit, String> {
    let removed: usize = ranges.iter().map(Range::len).sum();
    let total =
        (text.len() - removed).saturating_add(replacement.len().saturating_mul(ranges.len()));
    if total > MAX_BYTES {
        return Err("Replacement would exceed 512 KiB. No text was changed.".into());
    }
    let mut out = String::with_capacity(total);
    let mut from = 0;
    for hit in ranges {
        out.push_str(&text[from..hit.start]);
        out.push_str(replacement);
        from = hit.end;
    }
    let pos = out.chars().count();
    out.push_str(&text[from..]);
    Ok(Edit {
        text: out,
        selection: pos..pos,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_round_trip_multibyte_selections() {
        let s = "猫 🌈fin";
        let bold = format(s, 2..4, Format::Bold);
        assert_eq!(bold.text, "猫 **🌈f**in");
        assert_eq!(bold.selection, 4..6);
        let plain = format(&bold.text, bold.selection, Format::Bold);
        assert_eq!(plain.text, s);
        let link = format(s, 2..3, Format::Link);
        assert_eq!(link.text, "猫 [🌈](https://)fin");
        assert_eq!(
            link.text
                .chars()
                .skip(link.selection.start)
                .take(link.selection.len())
                .collect::<String>(),
            "https://"
        );
        assert_eq!(format("`a`", 0..3, Format::Code).text, "`` `a` ``");
    }

    #[test]
    fn block_tools_only_touch_selected_lines_and_replace_existing_headings() {
        let numbered = format("α\nβ\nγ", 0..4, Format::Numbers);
        assert_eq!(numbered.text, "1. α\n2. β\nγ");
        let undone = format(&numbered.text, numbered.selection, Format::Numbers);
        assert_eq!(undone.text, "α\nβ\nγ");
        assert_eq!(
            format("## Hi\nNo", 3..3, Format::Heading(1)).text,
            "# Hi\nNo"
        );
        assert_eq!(
            format("```\n", 1..1, Format::Fence).text,
            "````\n```\n````\n"
        );
    }

    #[test]
    fn literal_find_replace_respects_unicode_case_and_size() {
        let text = "文 ê.* Ê.* E";
        let found = find(text, "Ê.*", false);
        assert_eq!(chars_at(text, found[1].clone()), 6..9);
        assert_eq!(find(text, "Ê.*", true).len(), 1);
        assert_eq!(replace(text, &found, "$1").unwrap().text, "文 $1 $1 E");
        assert!(replace(text, &found, &"x".repeat(MAX_BYTES)).is_err());
    }
}
