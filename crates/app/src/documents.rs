//! Which files are read in the app, and whether somebody wants that: what they chose in the
//! settings, on this device.

use std::path::PathBuf;

#[cfg(any(target_os = "ios", target_os = "macos"))]
use spjallapp_read::{Kind, Office};

/// What a view is told that a file is.
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub fn says(kind: Kind, bytes: &[u8]) -> &'static str {
    match kind {
        Kind::Pdf => "application/pdf",
        // Another one says itself how its letters are written.
        Kind::Page if std::str::from_utf8(bytes).is_err() => "text/html",
        Kind::Page | Kind::Text { .. } | Kind::Rows(_) => "text/html; charset=utf-8",
        Kind::Office(office) => match office {
            Office::Word => {
                "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            }
            Office::Excel => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Office::Slides => {
                "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            }
            Office::OldWord => "application/msword",
            Office::OldExcel => "application/vnd.ms-excel",
            Office::OldSlides => "application/vnd.ms-powerpoint",
            Office::Rich => "text/rtf",
        },
    }
}

/// Text as a page, so that long lines are broken and it is dark where the app is.
#[cfg(any(target_os = "ios", target_os = "macos", test))]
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
