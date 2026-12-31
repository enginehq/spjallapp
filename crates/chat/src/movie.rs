//! Videos carry more than the pictures too: where they were taken, when, and with which phone. None of
//! that is sent. And how large and how long they are, for whoever gets them.

/// Of an MP4 or a QuickTime video.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct About {
    pub size: Option<(u32, u32)>,
    pub millis: Option<u64>,
}

/// Empties everything in it that says something about the video and is not needed to show it. The
/// places stay as they are, because the video says by their number where its pictures are.
pub fn without_whereabouts(video: &mut [u8]) -> About {
    let mut about = About::default();
    // More than one is odd, but costs nothing.
    for (kind, name, from, to) in boxes(video, 0, video.len()) {
        match &kind {
            b"moov" => look(video, from, to, 0, &mut about),
            b"udta" | b"meta" | b"uuid" => empty(video, name, from, to),
            _ => {}
        }
    }
    about
}

fn look(video: &mut [u8], from: usize, to: usize, depth: usize, about: &mut About) {
    for (kind, name, from, to) in boxes(video, from, to) {
        match &kind {
            b"udta" | b"meta" | b"uuid" => empty(video, name, from, to),
            b"trak" | b"mdia" if depth < 4 => look(video, from, to, depth + 1, about),
            b"mvhd" => {
                about.millis = length(&video[from..to]);
                forget_when(&mut video[from..to]);
            }
            b"tkhd" => {
                about.size = about.size.or(size(&video[from..to]));
                forget_when(&mut video[from..to]);
            }
            b"mdhd" => forget_when(&mut video[from..to]),
            _ => {}
        }
    }
}

/// What is in it from one place to another: what each part is, where it says so, and where its inside
/// begins and ends.
fn boxes(video: &[u8], from: usize, to: usize) -> Vec<([u8; 4], usize, usize, usize)> {
    let mut all = Vec::new();
    let mut at = from;
    while let Some(head) = video.get(at..at + 8).filter(|_| at + 8 <= to) {
        let short = u32::from_be_bytes(head[..4].try_into().expect("four")) as usize;
        let kind = head[4..].try_into().expect("four");
        let (length, inside) = match short {
            // Up to the end.
            0 => (to - at, 8),
            1 => {
                let Some(long) = video.get(at + 8..at + 16) else { break };
                let long = u64::from_be_bytes(long.try_into().expect("eight"));
                (usize::try_from(long).unwrap_or(usize::MAX), 16)
            }
            length => (length, 8),
        };
        let Some(end) = at.checked_add(length).filter(|end| length >= inside && *end <= to) else {
            break;
        };
        all.push((kind, at + 4, at + inside, end));
        at = end;
    }
    all
}

/// Turns it into room that is not used.
fn empty(video: &mut [u8], name: usize, from: usize, to: usize) {
    video[name..name + 4].copy_from_slice(b"free");
    video[from..to].fill(0);
}

/// When it was made and changed: the first two numbers after the version.
fn forget_when(head: &mut [u8]) {
    let bytes = if head.first() == Some(&1) { 16 } else { 8 };
    if let Some(when) = head.get_mut(4..4 + bytes) {
        when.fill(0);
    }
}

fn length(mvhd: &[u8]) -> Option<u64> {
    let four = |at: usize| Some(u32::from_be_bytes(mvhd.get(at..at + 4)?.try_into().ok()?));
    let (scale, length) = match mvhd.first()? {
        1 => (four(20)?, u64::from(four(24)?) << 32 | u64::from(four(28)?)),
        _ => (four(12)?, u64::from(four(16)?)),
    };
    (scale > 0).then(|| length.saturating_mul(1000) / u64::from(scale)).filter(|length| *length > 0)
}

/// As it is shown: a phone that was held upright says so with how the picture is to be turned.
fn size(tkhd: &[u8]) -> Option<(u32, u32)> {
    let after = if tkhd.first()? == &1 { 52 } else { 40 };
    let four = |at: usize| Some(u32::from_be_bytes(tkhd.get(at..at + 4)?.try_into().ok()?));
    let (a, b) = (four(after)?, four(after + 4)?);
    let (width, height) = (four(after + 36)? >> 16, four(after + 40)? >> 16);
    let turned = a == 0 && b != 0;
    let size = if turned { (height, width) } else { (width, height) };
    (width > 0 && height > 0).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(kind: &[u8; 4], inside: &[u8]) -> Vec<u8> {
        let mut all = (inside.len() as u32 + 8).to_be_bytes().to_vec();
        all.extend(kind);
        all.extend(inside);
        all
    }

    fn numbers(all: &[u32]) -> Vec<u8> {
        all.iter().flat_map(|n| n.to_be_bytes()).collect()
    }

    fn video() -> Vec<u8> {
        // Version, made, changed, then 600 a second and 90 seconds.
        let mvhd = part(b"mvhd", &numbers(&[0, 77, 77, 600, 54_000, 0]));
        let mut tkhd = numbers(&[0, 77, 77, 1, 0, 54_000, 0, 0, 0, 0]);
        // Turned to the right.
        tkhd.extend(numbers(&[0, 0x10000, 0, 0xFFFF_0000, 0, 0, 0, 0, 0x4000_0000]));
        tkhd.extend(numbers(&[1920 << 16, 1080 << 16]));
        let trak = [part(b"tkhd", &tkhd), part(b"meta", b"iPhone")].concat();
        let udta = part(b"udta", &part(b"\xA9xyz", b"+64.1466-021.9426/"));
        let moov = [mvhd, part(b"trak", &trak), udta].concat();
        [part(b"ftyp", b"qt  "), part(b"moov", &moov), part(b"mdat", b"the pictures")].concat()
    }

    #[test]
    fn says_nothing_of_where_and_when() {
        let mut video = video();
        let length = video.len();
        let about = without_whereabouts(&mut video);
        assert_eq!(about, About { size: Some((1080, 1920)), millis: Some(90_000) });
        assert_eq!(video.len(), length);
        let has = |what: &[u8]| video.windows(what.len()).any(|part| part == what);
        assert!(!has(b"+64.1466") && !has(b"iPhone") && !has(&77u32.to_be_bytes()));
        assert!(has(b"the pictures") && has(b"free"));
    }

    /// Every other byte stays, whatever stands before what is emptied.
    #[test]
    fn nothing_else_is_touched() {
        // Where the only piece of the pictures is: one of them, and at which byte.
        let stco = part(b"stco", &numbers(&[0, 1, 48]));
        let short = part(b"udta", b"secret");
        let long = [&numbers(&[1])[..], b"udta", &22u64.to_be_bytes(), b"secret"].concat();
        for udta in [short, long] {
            let trak = part(b"trak", &[stco.clone(), udta.clone()].concat());
            let mut video = part(b"moov", &trak);
            let at = video.len() - udta.len();
            let mut whole = video.clone();
            whole[at + 4..at + 8].copy_from_slice(b"free");
            let end = whole.len();
            whole[end - 6..].fill(0);
            without_whereabouts(&mut video);
            assert_eq!(video, whole);
        }
    }

    #[test]
    fn what_is_no_video_stays_as_it_is() {
        for mut other in [vec![], vec![1; 7], b"\0\0\0\0moov".to_vec(), vec![0xFF; 40]] {
            let before = other.clone();
            without_whereabouts(&mut other);
            assert_eq!(other, before);
        }
        // Cut off anywhere.
        let whole = video();
        for end in 0..whole.len() {
            without_whereabouts(&mut whole[..end].to_vec());
        }
    }
}
