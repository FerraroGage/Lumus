//! Takes the words out of documents, so a model can read a PDF or a Word file.

use anyhow::{bail, Context, Result};
use std::io::Read;
use std::path::Path;

/// Longer than any local model reads at once.
const MOST: usize = 2_000_000;
/// One packed part may not grow to more than this.
const BIGGEST: u64 = 60_000_000;

pub fn knows(ext: &str) -> bool {
    matches!(
        ext,
        "pdf" | "docx" | "pptx" | "xlsx" | "odt" | "odp" | "ods" | "epub" | "html" | "htm" | "rtf"
    )
}

pub fn text(p: &Path) -> Result<String> {
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let raw = match ext.as_str() {
        "pdf" => pdf(p)?,
        "docx" => packed(p, |n| n == "word/document.xml" || n.starts_with("word/footnotes"))?,
        "pptx" => packed(p, |n| {
            n.starts_with("ppt/slides/slide") || n.starts_with("ppt/notesSlides/notesSlide")
        })?,
        "xlsx" => sheets(p)?,
        "odt" | "odp" | "ods" => packed(p, |n| n == "content.xml")?,
        "epub" => packed(p, |n| {
            n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm")
        })?,
        "html" | "htm" => strip(&String::from_utf8_lossy(&std::fs::read(p)?)),
        "rtf" => rtf(&String::from_utf8_lossy(&std::fs::read(p)?)),
        _ => bail!("This kind of file cannot be read"),
    };
    let t = tidy(&raw);
    if !t.chars().any(char::is_alphanumeric) {
        bail!("There is no text in it. If its pages are scans, attach a picture of the page instead.");
    }
    Ok(t)
}

fn pdf(p: &Path) -> Result<String> {
    let b = std::fs::read(p)?;
    // The reader gives up on some broken files by panicking, and wants a lot of stack for others.
    let r = std::thread::Builder::new()
        .stack_size(16 << 20)
        .spawn(move || {
            std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem(&b)).unwrap_or_else(
                |_| Err(pdf_extract::OutputError::IoError(std::io::Error::other("damaged"))),
            )
        })?
        .join();
    match r {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => {
            tracing::warn!("a PDF could not be read: {e}");
            let s = e.to_string().to_lowercase();
            if s.contains("password") || s.contains("encrypt") || s.contains("decrypt") {
                bail!("It is locked with a password.")
            }
            bail!("This PDF is damaged or built in a way that Lumus cannot read.")
        }
        Err(_) => bail!("This PDF is damaged or built in a way that Lumus cannot read."),
    }
}

type Zip = zip::ZipArchive<std::fs::File>;

fn open(p: &Path) -> Result<Zip> {
    zip::ZipArchive::new(std::fs::File::open(p)?)
        .context("It is damaged or locked with a password.")
}

fn part(z: &mut Zip, name: &str) -> Result<String> {
    let f = z.by_name(name)?;
    let mut b = vec![];
    f.take(BIGGEST).read_to_end(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// Slide 10 comes after slide 9.
fn number(s: &str) -> (u64, String) {
    let n: String = s.chars().filter(char::is_ascii_digit).collect();
    (n.parse().unwrap_or(0), s.to_string())
}

fn packed(p: &Path, want: impl Fn(&str) -> bool) -> Result<String> {
    let mut z = open(p)?;
    let mut names: Vec<String> = z
        .file_names()
        .filter(|n| want(n) && !n.contains("_rels"))
        .map(str::to_string)
        .collect();
    names.sort_by_key(|n| number(n));
    let mut out = String::new();
    for n in names {
        out.push_str(&strip(&part(&mut z, &n)?));
        out.push_str("\n\n");
        if out.len() > MOST {
            break;
        }
    }
    Ok(out)
}

/// Values of one attribute.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[at..].split('"').next()
}

/// Pieces between a pair of tags, together with what is in the opening one.
fn between<'a>(s: &'a str, name: &str) -> Vec<(&'a str, &'a str)> {
    let (open, close) = (format!("<{name}"), format!("</{name}>"));
    let mut out = vec![];
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        if !after.starts_with([' ', '>', '/']) {
            rest = after;
            continue;
        }
        let Some(e) = after.find('>') else { break };
        let head = &after[..e];
        if head.ends_with('/') {
            out.push((head, ""));
            rest = &after[e..];
            continue;
        }
        let body = &after[e + 1..];
        let end = body.find(&close).unwrap_or(body.len());
        out.push((head, &body[..end]));
        rest = &body[end..];
    }
    out
}

fn sheets(p: &Path) -> Result<String> {
    let mut z = open(p)?;
    let shared = part(&mut z, "xl/sharedStrings.xml").unwrap_or_default();
    let shared: Vec<String> = between(&shared, "si")
        .into_iter()
        .map(|(_, b)| between(b, "t").into_iter().map(|t| unescape(t.1)).collect())
        .collect();
    let book = part(&mut z, "xl/workbook.xml").unwrap_or_default();
    let titles: Vec<String> = between(&book, "sheet")
        .into_iter()
        .map(|(h, _)| unescape(attribute(h, "name").unwrap_or("")))
        .collect();
    let mut names: Vec<String> = z
        .file_names()
        .filter(|n| n.starts_with("xl/worksheets/sheet"))
        .map(str::to_string)
        .collect();
    names.sort_by_key(|n| number(n));
    let mut out = String::new();
    for (i, n) in names.iter().enumerate() {
        out.push_str(&format!(
            "Sheet {}\n",
            titles.get(i).cloned().unwrap_or_else(|| (i + 1).to_string())
        ));
        let s = part(&mut z, n)?;
        for (_, row) in between(&s, "row") {
            let mut cells: Vec<String> = vec![];
            for (h, c) in between(row, "c") {
                // Empty cells are left out of the file, but the columns have to line up.
                let col = attribute(h, "r").map_or(cells.len(), |r| {
                    let letters = r.bytes().take_while(u8::is_ascii_alphabetic);
                    letters
                        .fold(0usize, |n, b| n * 26 + usize::from(b.to_ascii_uppercase() - b'A' + 1))
                        .saturating_sub(1)
                });
                while cells.len() < col.min(200) {
                    cells.push(String::new());
                }
                let v = between(c, "v").first().map(|v| v.1.to_string());
                cells.push(match (attribute(h, "t"), v) {
                    (Some("s"), Some(v)) => v
                        .parse::<usize>()
                        .ok()
                        .and_then(|n| shared.get(n).cloned())
                        .unwrap_or_default(),
                    (Some("inlineStr"), _) => {
                        between(c, "t").into_iter().map(|t| unescape(t.1)).collect()
                    }
                    (_, Some(v)) => unescape(&v),
                    _ => String::new(),
                });
            }
            out.push_str(cells.join("\t").trim_end());
            out.push('\n');
            if out.len() > MOST {
                return Ok(out);
            }
        }
        out.push('\n');
    }
    Ok(out)
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.into();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" | "rsquo" | "lsquo" => Some('\''),
            "nbsp" => Some(' '),
            n => n
                .strip_prefix("#x")
                .or_else(|| n.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| n.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        });
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// The words of a web page or an Office part, with line breaks where a reader would see them.
fn strip(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&unescape(&rest[..i]));
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        let Some(e) = rest.find('>') else { break };
        let tag = &rest[1..e];
        rest = &rest[e + 1..];
        let close = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split([' ', '/', '\t', '\r', '\n'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if !close && !tag.ends_with('/') && matches!(name.as_str(), "script" | "style" | "head") {
            let end = format!("</{name}");
            let low = rest.to_ascii_lowercase();
            rest = low.find(&end).map_or("", |x| &rest[x..]);
            continue;
        }
        match name.as_str() {
            "w:p" | "a:p" | "text:p" | "text:h" | "p" | "div" | "li" | "tr" | "w:tr" | "a:tr"
            | "table:table-row" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "section" | "article"
                if close =>
            {
                out.push('\n')
            }
            "br" | "w:br" | "a:br" | "text:line-break" => out.push('\n'),
            "w:tab" | "text:tab" => out.push('\t'),
            "td" | "th" | "w:tc" | "a:tc" | "table:table-cell" if close => {
                // The paragraph inside a cell already ended the line.
                while out.ends_with('\n') {
                    out.pop();
                }
                out.push('\t')
            }
            _ => {}
        }
    }
    if !rest.starts_with('<') {
        out.push_str(&unescape(rest));
    }
    out
}

fn rtf(s: &str) -> String {
    let mut out = String::new();
    // Groups such as the list of fonts hold no text of the document.
    let mut skip: Vec<bool> = vec![false];
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        let hidden = *skip.last().unwrap_or(&false);
        match c {
            '{' => skip.push(hidden),
            '}' => {
                skip.pop();
            }
            '\\' => match it.peek().copied() {
                Some(x) if x.is_ascii_alphabetic() => {
                    let mut word = String::new();
                    while let Some(x) = it.next_if(char::is_ascii_alphabetic) {
                        word.push(x);
                    }
                    let mut n = String::new();
                    while let Some(x) = it.next_if(|x| x.is_ascii_digit() || *x == '-') {
                        n.push(x);
                    }
                    it.next_if_eq(&' ');
                    match word.as_str() {
                        "fonttbl" | "colortbl" | "stylesheet" | "info" | "pict" | "header"
                        | "footer" | "listtable" | "listoverridetable" | "themedata" | "datastore" => {
                            if let Some(l) = skip.last_mut() {
                                *l = true;
                            }
                        }
                        "par" | "line" | "row" if !hidden => out.push('\n'),
                        "tab" | "cell" if !hidden => out.push('\t'),
                        "u" if !hidden => {
                            let v = n.parse::<i32>().unwrap_or(0);
                            let v = if v < 0 { v + 65536 } else { v } as u32;
                            out.extend(char::from_u32(v));
                            // A plain letter for old programs follows.
                            if it.peek() != Some(&'\\') {
                                it.next();
                            }
                        }
                        _ => {}
                    }
                }
                Some('\'') => {
                    it.next();
                    let h: String = it.by_ref().take(2).collect();
                    if let (Ok(b), false) = (u8::from_str_radix(&h, 16), hidden) {
                        out.push(match b {
                            0x91 | 0x92 => '\'',
                            0x93 | 0x94 => '"',
                            0x96 | 0x97 => '-',
                            b => b as char,
                        });
                    }
                }
                Some('*') => {
                    it.next();
                    if let Some(l) = skip.last_mut() {
                        *l = true;
                    }
                }
                Some(x) => {
                    it.next();
                    if !hidden && matches!(x, '\\' | '{' | '}') {
                        out.push(x);
                    }
                }
                None => {}
            },
            '\r' | '\n' => {}
            c if !hidden => out.push(c),
            _ => {}
        }
    }
    out
}

/// At most one empty line in a row, nothing at the ends of lines, and not longer than useful.
fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len().min(MOST));
    let mut empty = 2;
    for l in s.lines() {
        let l = l.trim_end().replace(['\0', '\u{c}'], "");
        if l.trim().is_empty() {
            empty += 1;
            if empty > 1 {
                continue;
            }
        } else {
            empty = 0;
        }
        out.push_str(&l);
        out.push('\n');
        if out.len() > MOST {
            out.push_str("[the rest was left out]\n");
            break;
        }
    }
    out.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make(name: &str, parts: &[(&str, &str)]) -> (tempfile::TempDir, std::path::PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join(name);
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        for (n, s) in parts {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(s.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        (t, p)
    }

    #[test]
    fn reads_word_and_slides_in_order() {
        let (_t, p) = make("a.docx", &[("word/document.xml",
            "<w:document><w:body><w:p><w:r><w:t>Tom &amp; Ann</w:t></w:r><w:r><w:tab/><w:t>9 &lt; 10</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>")]);
        assert_eq!(text(&p).unwrap(), "Tom & Ann\t9 < 10\nA\tB");
        let slide = |s: &str| format!("<p:sld><a:p><a:r><a:t>{s}</a:t></a:r></a:p></p:sld>");
        let (_t, p) = make("a.pptx", &[
            ("ppt/slides/slide10.xml", &slide("ten")),
            ("ppt/slides/slide2.xml", &slide("two")),
            ("ppt/slides/_rels/slide2.xml.rels", "<x>no</x>"),
        ]);
        assert_eq!(text(&p).unwrap(), "two\n\nten");
    }

    #[test]
    fn keeps_the_columns_of_a_sheet() {
        let (_t, p) = make("a.xlsx", &[
            ("xl/workbook.xml", "<workbook><sheets><sheet name=\"Pay &amp; hours\" sheetId=\"1\"/></sheets></workbook>"),
            ("xl/sharedStrings.xml", "<sst><si><t>Name</t></si><si><r><t>Ho</t></r><r><t>urs</t></r></si></sst>"),
            ("xl/worksheets/sheet1.xml", "<worksheet><cols><col min=\"1\"/></cols><sheetData><row r=\"1\"><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"C1\" t=\"s\"><v>1</v></c></row><row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>Sam</t></is></c><c r=\"B2\"/><c r=\"C2\"><v>7.5</v></c></row></sheetData></worksheet>"),
        ]);
        assert_eq!(text(&p).unwrap(), "Sheet Pay & hours\nName\t\tHours\nSam\t\t7.5");
    }

    #[test]
    fn reads_pages_and_old_text() {
        assert_eq!(
            tidy(&strip("<html><head><title>x</title></head><body><script>var a = '<p>';</script><h1>Hi</h1><p>One<br>two&nbsp;&#39;three&#39;</p><!-- <p>no</p> --></body>")),
            "Hi\nOne\ntwo 'three'"
        );
        assert_eq!(
            rtf(r"{\rtf1\ansi{\fonttbl{\f0 Arial;}}{\*\generator X;}\f0 Caf\'e9 \b bold\b0 .\par It\u8217?s}"),
            "Caf\u{e9} bold.\nIt\u{2019}s"
        );
    }

    #[test]
    fn a_broken_file_is_an_error_not_a_crash() {
        let t = tempfile::tempdir().unwrap();
        for n in ["a.pdf", "a.docx", "a.xlsx"] {
            let p = t.path().join(n);
            std::fs::write(&p, b"%PDF-1.4 nothing here").unwrap();
            assert!(text(&p).is_err(), "{n}");
        }
    }

    #[test]
    fn reads_a_small_pdf() {
        let stream = "BT /F1 24 Tf 72 700 Td (Hello from a page) Tj ET";
        let mut b = String::from("%PDF-1.4\n");
        let mut at = vec![];
        for (i, o) in [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".into(),
            format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
        ].iter().enumerate() {
            at.push(b.len());
            b.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
        }
        let x = b.len();
        b.push_str("xref\n0 6\n0000000000 65535 f \n");
        for a in at {
            b.push_str(&format!("{a:010} 00000 n \n"));
        }
        b.push_str(&format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n"));
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.pdf");
        std::fs::write(&p, b).unwrap();
        assert_eq!(text(&p).unwrap(), "Hello from a page");
    }
}
