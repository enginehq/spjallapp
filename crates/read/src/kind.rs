//! Which files can be read, by their names and by how they begin.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    /// A web page.
    Page,
    /// Words, or what is easier to read when all letters are as wide.
    Text {
        even: bool,
    },
    /// Rows with this between their fields.
    Rows(char),
    /// Of Word, Excel or PowerPoint, and what others can write too.
    Office(Office),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Office {
    Word,
    Excel,
    Slides,
    /// As they were until 2007.
    OldWord,
    OldExcel,
    OldSlides,
    Rich,
}

/// What a file is by its name. Nothing for what we do not show.
pub fn kind(name: &str) -> Option<Kind> {
    let (_, end) = name.rsplit_once('.')?;
    Some(match end.to_lowercase().as_str() {
        "pdf" => Kind::Pdf,
        "html" | "htm" => Kind::Page,
        "txt" | "md" | "text" => Kind::Text { even: false },
        "csv" => Kind::Rows(','),
        "tsv" => Kind::Rows('\t'),
        "log" | "json" | "xml" | "yaml" | "yml" | "toml" | "ini" => Kind::Text { even: true },
        "docx" => Kind::Office(Office::Word),
        "xlsx" => Kind::Office(Office::Excel),
        "pptx" => Kind::Office(Office::Slides),
        "doc" => Kind::Office(Office::OldWord),
        "xls" => Kind::Office(Office::OldExcel),
        "ppt" => Kind::Office(Office::OldSlides),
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
            Self::Page | Self::Text { .. } | Self::Rows(_) => true,
            Self::Office(Office::Word | Office::Excel | Office::Slides) => {
                bytes.starts_with(b"PK\x03\x04")
            }
            Self::Office(Office::OldWord | Office::OldExcel | Office::OldSlides) => {
                bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0])
            }
            Self::Office(Office::Rich) => bytes.starts_with(b"{\\rtf"),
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
}
