//! Photos carry more than the picture: where they were taken, when, and with
//! which phone. None of that is sent. Which way is up is kept.

/// Leaves out everything in a JPEG that is not needed to show it. Something
/// that is not a whole JPEG is left as it is.
pub fn without_whereabouts(photo: Vec<u8>) -> Vec<u8> {
    clean(&photo).unwrap_or(photo)
}

fn clean(photo: &[u8]) -> Option<Vec<u8>> {
    let mut rest = photo.strip_prefix(&[0xFF, 0xD8])?;
    let mut out = Vec::with_capacity(photo.len());
    out.extend([0xFF, 0xD8]);
    loop {
        let marker = *rest.get(1).filter(|_| rest[0] == 0xFF)?;
        match marker {
            // Filling between segments.
            0xFF => {
                rest = &rest[1..];
                continue;
            }
            // The picture itself starts, and nothing after it is a segment.
            // Phones put a second picture with its own data behind the first
            // one: only the first is kept.
            0xDA => {
                out.extend(&rest[..end_of_picture(rest)?]);
                return Some(out);
            }
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes([*rest.get(2)?, *rest.get(3)?]));
        let segment = rest.get(..2 + length)?;
        let data = segment.get(4..)?;
        match marker {
            0xE1 => {
                if let Some(way) = data.strip_prefix(b"Exif\0\0").and_then(way_up) {
                    out.extend(only_way_up(way));
                }
            }
            // JFIF, colour profile and Adobe's colour transform are needed to
            // show it right; an MPF index in APP2 points to what is cut off.
            0xE0 | 0xEE => out.extend(segment),
            0xE2 if data.starts_with(b"ICC_PROFILE\0") => out.extend(segment),
            // Other application data, and comments.
            0xE2..=0xEF | 0xFE => {}
            _ => out.extend(segment),
        }
        rest = &rest[2 + length..];
    }
}

/// How far the first picture goes, with its end marker. `rest` starts at its
/// first scan; a progressive picture has more of them, with tables between.
fn end_of_picture(rest: &[u8]) -> Option<usize> {
    let mut at = 0;
    loop {
        let marker = *rest.get(at + 1).filter(|_| rest[at] == 0xFF)?;
        if marker == 0xD9 {
            return Some(at + 2);
        }
        let length = usize::from(u16::from_be_bytes([*rest.get(at + 2)?, *rest.get(at + 3)?]));
        at += 2 + length;
        if marker == 0xDA {
            // In the scan itself FF is followed by 00, or by a restart mark.
            while !(*rest.get(at)? == 0xFF && !matches!(*rest.get(at + 1)?, 0 | 0xD0..=0xD7)) {
                at += 1;
            }
        }
    }
}

/// The orientation in Exif data, 1 to 8.
fn way_up(tiff: &[u8]) -> Option<u16> {
    let little = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let two = |at: usize| {
        let bytes = tiff.get(at..at + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let four = |at: usize| {
        let bytes = tiff.get(at..at + 4)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        } as usize)
    };
    let first = four(4)?;
    for entry in 0..usize::from(two(first)?) {
        let at = first + 2 + entry * 12;
        if two(at)? == 0x0112 {
            return two(at + 8).filter(|way| (1..=8).contains(way));
        }
    }
    None
}

/// Exif data with only an orientation.
fn only_way_up(way: u16) -> Vec<u8> {
    let mut out = vec![0xFF, 0xE1, 0, 34];
    out.extend(b"Exif\0\0MM\0*");
    out.extend([0, 0, 0, 8, 0, 1]);
    out.extend([0x01, 0x12, 0, 3, 0, 0, 0, 1]);
    out.extend(way.to_be_bytes());
    out.extend([0; 6]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend((data.len() as u16 + 2).to_be_bytes());
        out.extend(data);
        out
    }

    fn photo(exif: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        out.extend(segment(0xE0, b"JFIF\0"));
        out.extend(segment(0xE1, exif));
        out.extend(segment(
            0xE1,
            b"http://ns.adobe.com/xap/1.0/\0<GPSLatitude>",
        ));
        out.extend(segment(0xE2, b"ICC_PROFILE\0colours"));
        out.extend(segment(0xE2, b"MPF\0index"));
        out.extend(segment(0xED, b"Photoshop"));
        out.extend(segment(0xFE, b"a comment"));
        out.extend(segment(0xDB, b"tables"));
        for _ in 0..2 {
            out.extend(segment(0xDA, b"scan"));
            out.extend([1, 2, 0xFF, 0, 3, 0xFF, 0xD0, 4]);
            out.extend(segment(0xC4, b"more tables"));
        }
        out.extend([0xFF, 0xD9]);
        out
    }

    fn has(photo: &[u8], what: &[u8]) -> bool {
        photo.windows(what.len()).any(|window| window == what)
    }

    #[test]
    fn a_photo_says_nothing_about_where_it_was_taken() {
        // Little-endian: the way up is 6, then a pointer to where it was.
        let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x02\0".to_vec();
        exif.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
        exif.extend([0x25, 0x88, 4, 0, 1, 0, 0, 0, 0x99, 0, 0, 0]);
        exif.extend(b"64.1466 N 21.9426 W");
        let first = photo(&exif);
        let mut sent = first.clone();
        // The second picture that phones add.
        sent.extend(photo(&exif));
        let clean = without_whereabouts(sent);

        for gone in [
            &b"64.1466"[..],
            b"GPSLatitude",
            b"Photoshop",
            b"a comment",
            b"MPF",
        ] {
            assert!(!has(&clean, gone));
        }
        for kept in [&b"JFIF"[..], b"colours", b"tables", b"more tables"] {
            assert!(has(&clean, kept));
        }
        assert!(clean.ends_with(&[0xFF, 0xD9]));
        assert_eq!(clean.windows(2).filter(|w| *w == [0xFF, 0xD9]).count(), 1);
        let at = clean.windows(6).position(|w| w == b"Exif\0\0").unwrap() + 6;
        assert_eq!(way_up(&clean[at..]), Some(6));
        // Cleaning it again changes nothing.
        assert_eq!(without_whereabouts(clean.clone()), clean);
    }

    #[test]
    fn something_else_is_left_alone() {
        for other in [
            &b""[..],
            b"\xFF\xD8",
            b"\x89PNG",
            b"\xFF\xD8\xFF\xE1\xFF\xFFExif",
        ] {
            assert_eq!(without_whereabouts(other.to_vec()), other);
        }
    }
}
