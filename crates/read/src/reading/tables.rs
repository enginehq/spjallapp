//! Excel's files.

use std::io::Cursor;
use std::sync::Arc;

use calamine::{Data, DataRef, Reader, Xls, Xlsx};

use crate::{Field, Sheet};

const MOST_ROWS: usize = 100_000;
const MOST_COLUMNS: usize = 500;
/// Of all sheets together.
const MOST_FIELDS: usize = 3_000_000;

struct Filling {
    rows: Vec<Vec<Field>>,
    left: usize,
}

impl Filling {
    fn put(&mut self, (row, column): (u32, u32), field: Field) {
        let (row, column) = (row as usize, column as usize);
        if field.words.is_empty() || row >= MOST_ROWS || column >= MOST_COLUMNS {
            return;
        }
        // One field far out would make all that is before it.
        let there = self.rows.get(row).map_or(0, Vec::len);
        let more = (row + 1).saturating_sub(self.rows.len()) + (column + 1).saturating_sub(there);
        if more > self.left {
            return;
        }
        self.left -= more;
        if row >= self.rows.len() {
            self.rows.resize(row + 1, Vec::new());
        }
        if column >= there {
            self.rows[row].resize(column + 1, Field::default());
        }
        self.rows[row][column] = field;
    }
}

pub fn sheets(bytes: &Arc<[u8]>) -> Option<Vec<Sheet>> {
    let from = Cursor::new(bytes.clone());
    let mut sheets = Vec::new();
    let mut filling = Filling { rows: Vec::new(), left: MOST_FIELDS };
    if bytes.starts_with(b"PK") {
        // It unpacks what it wants itself, and has no end to that.
        if !fits(bytes) {
            return None;
        }
        let mut book = Xlsx::new(from).ok()?;
        for name in book.sheet_names() {
            // One of its charts is not there.
            let Ok(mut fields) = book.worksheet_cells_reader(&name) else { continue };
            while let Ok(Some(cell)) = fields.next_cell() {
                let data = match cell.get_value().clone() {
                    DataRef::SharedString(words) => Data::String(words.into()),
                    other => other.into(),
                };
                filling.put(cell.get_position(), field(&data));
            }
            sheets.push(Sheet { name, rows: std::mem::take(&mut filling.rows) });
        }
    } else {
        let mut book = Xls::new(from).ok()?;
        for name in book.sheet_names() {
            let Ok(range) = book.worksheet_range(&name) else { continue };
            let (above, before) = range.start().unwrap_or_default();
            for (row, column, data) in range.used_cells() {
                filling.put((above + row as u32, before + column as u32), field(data));
            }
            sheets.push(Sheet { name, rows: std::mem::take(&mut filling.rows) });
        }
    }
    (!sheets.is_empty()).then_some(sheets)
}

fn fits(bytes: &Arc<[u8]>) -> bool {
    let Ok(mut all) = zip::ZipArchive::new(Cursor::new(bytes.clone())) else { return false };
    let mut size = 0u64;
    for at in 0..all.len() {
        let Ok(mut file) = all.by_index(at) else { return false };
        // What it says about itself may not be so.
        size += std::io::copy(&mut std::io::Read::take(&mut file, 256 << 20), &mut std::io::sink())
            .unwrap_or(u64::MAX / 2);
        if size >= 256 << 20 {
            return false;
        }
    }
    true
}

fn field(data: &Data) -> Field {
    let number = |words: String| Field { words, number: true };
    match data {
        Data::Empty => Field::default(),
        Data::Int(n) => number(n.to_string()),
        Data::Float(n) => number(short(*n)),
        Data::DateTime(when) if when.is_datetime() => {
            let (year, month, day, hour, minute, _, _) = when.to_ymd_hms_milli();
            let day = format!("{year}-{month:02}-{day:02}");
            // Only a time has the day that Excel counts from.
            number(match (when.as_f64() < 1.0, hour, minute) {
                (true, ..) => format!("{hour:02}:{minute:02}"),
                (_, 0, 0) => day,
                _ => format!("{day} {hour:02}:{minute:02}"),
            })
        }
        other => Field { words: other.to_string(), number: false },
    }
}

/// Without what comes of counting in twos: 0.1 + 0.2 is 0.3.
fn short(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        return format!("{n:.0}");
    }
    let digits = 10 - (n.abs().max(1.0).log10() as usize).min(10);
    let short = format!("{n:.digits$}");
    if digits == 0 { short } else { short.trim_end_matches('0').trim_end_matches('.').into() }
}
