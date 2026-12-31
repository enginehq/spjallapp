//! Plain text, and rows of fields.

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};

use crate::{Block, Field, Sheet, Words};

/// How many letters are drawn as one. A window lays out no more than it shows.
const PART: usize = 2000;
const MOST_ROWS: usize = 100_000;
const MOST_FIELDS: usize = 500;

/// The letters of a text, whatever they were written in. A web page may say that itself.
pub fn letters(bytes: &[u8], page: bool) -> String {
    let begins = |mark: &[u8]| bytes.starts_with(mark);
    let how = if begins(&[0xFF, 0xFE]) {
        UTF_16LE
    } else if begins(&[0xFE, 0xFF]) {
        UTF_16BE
    } else if std::str::from_utf8(bytes).is_ok() {
        UTF_8
    } else {
        said(bytes).filter(|_| page).unwrap_or(WINDOWS_1252)
    };
    how.decode(bytes).0.into_owned()
}

fn said(bytes: &[u8]) -> Option<&'static Encoding> {
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_lowercase();
    let (_, after) = head.split_once("charset=")?;
    let after = after.trim_start_matches(['"', '\'', ' ']);
    let end = after.find(['"', '\'', ' ', '>', ';', '/']).unwrap_or(after.len());
    Encoding::for_label(after[..end].as_bytes())
}

pub fn blocks(text: &str, even: bool) -> Vec<Block> {
    let mut all = Vec::new();
    let mut part = String::new();
    for line in text.lines() {
        let mut line = line;
        // One line may be all of the file.
        loop {
            let end = line.char_indices().nth(PART).map_or(line.len(), |(at, _)| at);
            if !part.is_empty() {
                part.push('\n');
            }
            part.push_str(&line[..end]);
            line = &line[end..];
            if part.len() >= PART || !line.is_empty() {
                all.push(std::mem::take(&mut part));
            }
            if line.is_empty() {
                break;
            }
        }
    }
    all.push(part);
    let block = |part: String| match even {
        true => Block::Typed(part),
        false => Block::words(Words::from(&*part)),
    };
    all.into_iter().map(block).collect()
}

/// Fields may be in quotes, and then there may be anything in them.
pub fn rows(text: &str, between: char) -> Sheet {
    // Excel writes semicolons where a comma is in numbers.
    let first = text.lines().next().unwrap_or_default();
    let more = |a: char, b: char| first.matches(a).count() > first.matches(b).count();
    let between = if between == ',' && more(';', ',') { ';' } else { between };
    let mut rows = Vec::new();
    let (mut row, mut field, mut quoted) = (Vec::new(), String::new(), false);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        if rows.len() >= MOST_ROWS {
            break;
        }
        match letter {
            '"' if quoted && letters.next_if_eq(&'"').is_some() => field.push('"'),
            '"' if quoted => quoted = false,
            '"' if field.is_empty() => quoted = true,
            _ if quoted => field.push(letter),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            _ if letter == between => row.push(std::mem::take(&mut field)),
            _ => field.push(letter),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    let field = |words: String| {
        let digits = words.trim().trim_end_matches('%').replace([' ', ',', '.'], "");
        Field { number: digits.parse::<i64>().is_ok(), words }
    };
    let row = |row: Vec<String>| row.into_iter().take(MOST_FIELDS).map(field).collect();
    Sheet { name: String::new(), rows: rows.into_iter().map(row).collect() }
}
