use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tempfile::NamedTempFile;

pub const MAX_BYTES: usize = 512 * 1024;
pub const MAX_HTML: usize = 8 * 1024 * 1024;
pub const EXTENSIONS: &[&str] = &["md", "markdown", "mdown", "mkd", "txt"];
pub const HTML_EXTENSIONS: &[&str] = &["html", "htm"];
const BOM: &[u8] = b"\xef\xbb\xbf";

pub type Bytes = Arc<[u8]>;

#[derive(Clone, Copy, Default)]
enum Newline {
    #[default]
    Lf,
    CrLf,
    Cr,
}

#[derive(Default)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub text: String,
    original: String,
    disk: Option<Bytes>,
    newline: Newline,
    mixed: bool,
    bom: bool,
}

impl Document {
    pub fn open(path: PathBuf) -> Result<Self, String> {
        validate_path(&path, false)?;
        let bytes = read_target(&path, MAX_BYTES)?.ok_or("File not found.")?;
        let source = std::str::from_utf8(bytes.strip_prefix(BOM).unwrap_or(&bytes))
            .map_err(|_| "Not valid UTF-8. Convert the file to UTF-8 first.")?;
        if source.contains('\0') {
            return Err("This looks like binary or UTF-16 data. Open a UTF-8 text file.".into());
        }
        let pairs = source.matches("\r\n").count();
        let lf = source.matches('\n').count() - pairs;
        let cr = source.matches('\r').count() - pairs;
        let mixed = [pairs, lf, cr].into_iter().filter(|&n| n > 0).count() > 1;
        let newline = if pairs > 0 && pairs >= lf.max(cr) {
            Newline::CrLf
        } else if cr > lf {
            Newline::Cr
        } else {
            Newline::Lf
        };
        let text = normalize(source);
        Ok(Self {
            path: Some(path),
            original: text.clone(),
            text,
            bom: bytes.starts_with(BOM),
            disk: Some(bytes),
            newline,
            mixed,
        })
    }

    pub fn name(&self) -> &str {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled.md")
    }

    pub fn dirty(&self) -> bool {
        self.text != self.original
    }

    pub fn encoding(&self) -> String {
        let utf = if self.bom { "UTF-8 BOM" } else { "UTF-8" };
        let eol = match self.newline {
            Newline::Lf => "LF",
            Newline::CrLf => "CRLF",
            Newline::Cr => "CR",
        };
        if self.mixed {
            format!("{utf}  ·  Mixed → {eol} on edit")
        } else {
            format!("{utf}  ·  {eol}")
        }
    }

    pub fn check_edit(&self, text: &str) -> Result<(), String> {
        if text.contains('\0') {
            return Err("Edit declined: null characters are not supported.".into());
        }
        let mut size = text.len() + usize::from(self.bom) * BOM.len();
        if matches!(self.newline, Newline::CrLf) {
            size += text.matches('\n').count();
        }
        if size > MAX_BYTES && text != self.original {
            return Err(
                "Edit declined: this file would exceed 512 KiB including line endings.".into(),
            );
        }
        Ok(())
    }

    pub fn save_to(&self, path: PathBuf) -> Result<WritePlan, String> {
        validate_path(&path, false)?;
        self.check_edit(&self.text)?;
        let data = if let Some(bytes) = &self.disk
            && !self.dirty()
        {
            bytes.clone()
        } else {
            let mut data = Vec::with_capacity(self.text.len());
            if self.bom {
                data.extend_from_slice(BOM);
            }
            match self.newline {
                Newline::Lf => data.extend_from_slice(self.text.as_bytes()),
                Newline::CrLf => data.extend_from_slice(self.text.replace('\n', "\r\n").as_bytes()),
                Newline::Cr => data.extend_from_slice(self.text.replace('\n', "\r").as_bytes()),
            }
            data.into()
        };
        Ok(WritePlan {
            expected: if self.path.as_ref() == Some(&path) {
                self.disk.clone()
            } else {
                None
            },
            path,
            data,
        })
    }

    pub fn saved(&mut self, plan: WritePlan) {
        if self.dirty() {
            self.mixed = false;
        }
        self.original.clone_from(&self.text);
        self.disk = Some(plan.data);
        self.path = Some(plan.path);
    }
}

pub fn normalize(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn validate_path(path: &Path, html: bool) -> Result<(), String> {
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    let choices = if html { HTML_EXTENSIONS } else { EXTENSIONS };
    if !choices.iter().any(|v| v.eq_ignore_ascii_case(ext)) {
        return Err(format!("Choose a file ending in .{}.", choices.join(", .")));
    }
    Ok(())
}

fn read_target(path: &Path, limit: usize) -> Result<Option<Bytes>, String> {
    let info = match fs::symlink_metadata(path) {
        Ok(info) => info,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !info.is_file() {
        return Err("Choose a regular file, not a folder or symbolic link.".into());
    }
    let limit_error = || format!("This file exceeds the {} KiB limit.", limit / 1024);
    if info.len() > limit as u64 {
        return Err(limit_error());
    }
    let mut data = Vec::with_capacity(info.len() as usize);
    File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut data))
        .map_err(|e| e.to_string())?;
    if data.len() > limit {
        return Err(limit_error());
    }
    Ok(Some(data.into()))
}

pub struct WritePlan {
    pub path: PathBuf,
    pub data: Bytes,
    pub expected: Option<Bytes>,
}

pub enum Outcome {
    Written,
    Conflict,
}

impl WritePlan {
    // A confirmation only covers the bytes the user was warned about. Recheck
    // after staging, including on retries and when a missing file reappears.
    pub fn commit(&mut self) -> Result<Outcome, String> {
        let parent = self.path.parent().unwrap_or(Path::new("."));
        let mut staged = NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        staged
            .write_all(&self.data)
            .and_then(|_| staged.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        let disk = read_target(&self.path, MAX_HTML)?;
        if disk != self.expected {
            self.expected = disk;
            return Ok(Outcome::Conflict);
        }
        if disk.as_ref() == Some(&self.data) {
            return Ok(Outcome::Written);
        }
        if self.expected.is_some() {
            staged.persist(&self.path)
        } else {
            staged.persist_noclobber(&self.path)
        }
        .map_err(|e| e.error.to_string())?;
        Ok(Outcome::Written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(data: &[u8]) -> tempfile::TempPath {
        let f = tempfile::Builder::new()
            .suffix(".md")
            .tempfile_in("src")
            .unwrap()
            .into_temp_path();
        fs::write(&f, data).unwrap();
        f
    }

    #[test]
    fn preserves_encoding_and_tracks_a_new_save_as_destination() {
        let src = fixture(b"\xef\xbb\xbf# A\r\nB\r\n");
        let dest = fixture(b"other");
        let mut doc = Document::open(src.to_path_buf()).unwrap();
        assert_eq!(doc.text, "# A\nB\n");
        doc.text.push_str("文\n");
        let mut plan = doc.save_to(dest.to_path_buf()).unwrap();
        assert!(matches!(plan.commit(), Ok(Outcome::Conflict)));
        assert_eq!(fs::read(&dest).unwrap(), b"other");
        assert!(matches!(plan.commit(), Ok(Outcome::Written)));
        doc.saved(plan);
        assert!(!doc.dirty());
        assert_eq!(doc.path.as_deref(), Some(dest.as_ref()));
        assert_eq!(
            fs::read_to_string(&dest).unwrap(),
            "\u{feff}# A\r\nB\r\n文\r\n"
        );
        assert_eq!(fs::read(&src).unwrap(), b"\xef\xbb\xbf# A\r\nB\r\n");
    }

    #[test]
    fn checks_external_edits_even_after_confirmation_and_deletion() {
        let file = fixture(b"base");
        let mut doc = Document::open(file.to_path_buf()).unwrap();
        doc.text = "mine".into();
        let mut plan = doc.save_to(file.to_path_buf()).unwrap();
        for other in ["edit", "more"] {
            fs::write(&file, other).unwrap();
            assert!(matches!(plan.commit(), Ok(Outcome::Conflict)));
            assert_eq!(fs::read_to_string(&file).unwrap(), other);
            assert!(doc.dirty());
        }
        fs::remove_file(&file).unwrap();
        assert!(matches!(plan.commit(), Ok(Outcome::Conflict)));
        assert!(!file.exists());
        assert!(matches!(plan.commit(), Ok(Outcome::Written)));
        assert_eq!(fs::read_to_string(&file).unwrap(), "mine");
    }

    #[test]
    fn unchanged_mixed_newlines_round_trip_and_oversize_edits_are_rejected() {
        let data = b"one\r\ntwo\nthree\r\n";
        let src = fixture(data);
        let mut doc = Document::open(src.to_path_buf()).unwrap();
        let plan = doc.save_to(src.to_path_buf()).unwrap();
        assert_eq!(&*plan.data, data);
        doc.text = "\n".repeat(MAX_BYTES / 2 + 1);
        assert!(doc.save_to(src.to_path_buf()).is_err());
        assert_eq!(fs::read(&src).unwrap(), data);
    }

    #[test]
    fn refuses_invalid_and_oversized_input_and_write_failures_do_not_mark_saved() {
        for data in [&[255u8][..], b"\0abc", &vec![b'x'; MAX_BYTES + 1]] {
            assert!(Document::open(fixture(data).to_path_buf()).is_err());
        }
        let file = fixture(b"keep");
        let mut doc = Document::open(file.to_path_buf()).unwrap();
        doc.text.push('!');
        assert!(
            doc.save_to(file.join("missing.md"))
                .unwrap()
                .commit()
                .is_err()
        );
        assert!(doc.dirty());
        assert_eq!(fs::read(&file).unwrap(), b"keep");
        assert!(validate_path(&file, true).is_err());
    }
}
