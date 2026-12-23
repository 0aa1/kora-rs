//! Daily work journal: a local Word file, with secrets redacted.

use crate::sensitive::redact;
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Record {
    time: String,
    summary: String,
}

pub struct Journal {
    dir: PathBuf,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl Journal {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn append(&self, summary: &str, when: DateTime<Local>) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(&self.dir)?;
        let day = when.format("%Y-%m-%d").to_string();
        let journal = self.dir.join(format!(".{day}.jsonl"));
        let record = Record { time: when.format("%H:%M:%S").to_string(), summary: redact(summary).trim().to_string() };
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&journal)?;
        writeln!(f, "{}", serde_json::to_string(&record)?)?;
        let out = self.dir.join(format!("İş Günlüğü {day}.docx"));
        render_docx(&journal, &out, &day)?;
        Ok(out)
    }
}

fn render_docx(journal: &Path, out: &Path, day: &str) -> std::io::Result<()> {
    let records: Vec<Record> = std::fs::read_to_string(journal)?.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let mut paragraphs = vec![format!("İş Günlüğü — {day}")];
    paragraphs.extend(records.iter().map(|r| format!("{} — {}", r.time, r.summary)));
    let body: String = paragraphs.iter().map(|p| format!("<w:p><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>", xml_escape(p))).collect();
    let document = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}<w:sectPr/></w:body></w:document>"#);
    let types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    // Write a complete replacement, then rename: a crash never truncates the old file.
    let tmp = out.with_extension("docx.tmp");
    {
        let file = std::fs::File::create(&tmp)?;
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in [("[Content_Types].xml", types), ("_rels/.rels", rels), ("word/document.xml", document.as_str())] {
            zip.start_file(name, opts).map_err(std::io::Error::other)?;
            zip.write_all(data.as_bytes())?;
        }
        zip.finish().map_err(std::io::Error::other)?;
    }
    std::fs::rename(tmp, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_docx_without_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let j = Journal::new(dir.path());
        let out = j.append("password: gizli123 ile giriş", Local::now()).unwrap();
        let bytes = std::fs::read(&out).unwrap();
        assert_eq!(&bytes[..2], b"PK");
        let jsonl = std::fs::read_dir(dir.path()).unwrap().filter_map(|e| e.ok()).find(|e| e.file_name().to_string_lossy().ends_with(".jsonl")).unwrap();
        assert!(!std::fs::read_to_string(jsonl.path()).unwrap().contains("gizli123"));
    }
}
