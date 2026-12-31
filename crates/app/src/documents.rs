//! Which files are read in the app, and whether somebody wants that: what they chose in the
//! settings, on this device.

use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    /// A web page.
    Page,
    /// Words, or what is easier to read when all letters are as wide.
    Text {
        even: bool,
    },
    /// Of Word, Excel or PowerPoint, and what others can write too.
    Office(Office),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Office {
    /// A packed folder, as they are now.
    New(&'static str),
    /// As they were until 2007.
    Old(&'static str),
    Rich,
}

/// What a file is by its name. Nothing for what we do not show.
pub fn kind(name: &str) -> Option<Kind> {
    let (_, end) = name.rsplit_once('.')?;
    Some(match end.to_lowercase().as_str() {
        "pdf" => Kind::Pdf,
        "html" | "htm" => Kind::Page,
        "txt" | "md" | "text" => Kind::Text { even: false },
        "csv" | "tsv" | "log" | "json" | "xml" | "yaml" | "yml" | "toml" | "ini" => {
            Kind::Text { even: true }
        }
        "docx" => Kind::Office(Office::New(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )),
        "xlsx" => Kind::Office(Office::New(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        )),
        "pptx" => Kind::Office(Office::New(
            "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        )),
        "doc" => Kind::Office(Office::Old("application/msword")),
        "xls" => Kind::Office(Office::Old("application/vnd.ms-excel")),
        "ppt" => Kind::Office(Office::Old("application/vnd.ms-powerpoint")),
        "rtf" => Kind::Office(Office::Rich),
        _ => return None,
    })
}

impl Kind {
    /// Whether it begins as such files do. The name is the sender's, and a web page that says it is
    /// something else must not be shown by what does not look out for web pages.
    pub fn is(self, bytes: &[u8]) -> bool {
        match self {
            // There may be something before it.
            Self::Pdf => bytes[..bytes.len().min(1024)].windows(5).any(|part| part == b"%PDF-"),
            Self::Page | Self::Text { .. } => true,
            Self::Office(Office::New(_)) => bytes.starts_with(b"PK\x03\x04"),
            Self::Office(Office::Old(_)) => bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]),
            Self::Office(Office::Rich) => bytes.starts_with(b"{\\rtf"),
        }
    }

    pub fn says(self, bytes: &[u8]) -> String {
        match self {
            Self::Pdf => "application/pdf".into(),
            // Another one says itself how its letters are written.
            Self::Page if std::str::from_utf8(bytes).is_err() => "text/html".into(),
            Self::Page | Self::Text { .. } => "text/html; charset=utf-8".into(),
            Self::Office(Office::New(kind) | Office::Old(kind)) => kind.into(),
            Self::Office(Office::Rich) => "text/rtf".into(),
        }
    }
}

/// Text as a page, so that long lines are broken and it is dark where the app is.
pub fn page_of(text: &[u8], even: bool) -> String {
    let wide = |bytes: &[u8], read: fn([u8; 2]) -> u16| {
        let all: Vec<_> = bytes.chunks_exact(2).map(|two| read([two[0], two[1]])).collect();
        String::from_utf16_lossy(&all)
    };
    let text = match text {
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(text).into_owned(),
    };
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    let font = if even { "ui-monospace, monospace" } else { "-apple-system, sans-serif" };
    format!(
        "<!doctype html><meta name=viewport content=\"width=device-width\"><style>:root{{\
         color-scheme:light dark}}body{{margin:16px 18px 32px}}pre{{margin:0;font:15px/1.5 {font};\
         white-space:pre-wrap;overflow-wrap:anywhere}}</style><pre>\n{text}</pre>"
    )
}

/// Whether documents are read here. They are until somebody turns it off.
pub struct Wanted(PathBuf);

impl Wanted {
    pub fn new(file: PathBuf) -> Self {
        Self(file)
    }

    pub fn now(&self) -> bool {
        std::fs::read_to_string(&self.0).map_or(true, |said| said.trim() != "off")
    }

    pub fn keep(&self, on: bool) {
        let kept = self.0.parent().map_or(Ok(()), std::fs::create_dir_all);
        let said = if on { "on" } else { "off" };
        if let Err(error) = kept.and_then(|()| std::fs::write(&self.0, said)) {
            log::warn!("whether documents are read here is not kept: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_what_is_read_here_and_the_file_has_to_agree() {
        assert_eq!(kind("Report.PDF"), Some(Kind::Pdf));
        assert_eq!(kind("a.b.html"), Some(Kind::Page));
        for other in ["photo.jpg", "app.exe", "pdf", "", "file.", "page.html.zip"] {
            assert_eq!(kind(other), None, "{other}");
        }
        assert!(Kind::Pdf.is(b"\n%PDF-1.7") && !Kind::Pdf.is(b"<html>") && !Kind::Pdf.is(b""));
        for name in ["a.docx", "a.xls", "a.rtf"] {
            assert!(!kind(name).unwrap().is(b"<html><img src=http://example.org>"), "{name}");
        }
        assert!(kind("a.docx").unwrap().is(b"PK\x03\x04..."));
    }

    #[test]
    fn text_stays_text() {
        let page = page_of(b"<script>a && b</script>\nnext", true);
        assert!(page.ends_with("<pre>\n&lt;script>a &amp;&amp; b&lt;/script>\nnext</pre>"));
        assert!(page_of(&[0xFF, 0xFE, b'h', 0, b'i', 0], false).ends_with("\nhi</pre>"));
        assert!(page_of("\u{feff}Þór".as_bytes(), false).ends_with("\nÞór</pre>"));
    }

    #[test]
    fn it_stays_off_the_next_time() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("main/documents");
        assert!(Wanted::new(file.clone()).now());
        Wanted::new(file.clone()).keep(false);
        assert!(!Wanted::new(file.clone()).now());
        Wanted::new(file.clone()).keep(true);
        assert!(Wanted::new(file).now());
    }
}
