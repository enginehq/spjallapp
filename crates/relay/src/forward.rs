//! Turns what somebody sends into what one other person gets. A sender may offer the same video in
//! several sizes, and a receiver gets one of them, now this and then that: the numbers of packets,
//! times and pictures have to go on as if there had been only one. What is inside of the pictures
//! is encrypted and stays as it is.

use std::time::Instant;

use str0m::rtp::{Ssrc, Vp8Descriptor, Vp8Patch};

/// Before the first packet, so that some that were sent earlier and come later still have a number.
const FIRST: u64 = 1000;

/// One packet as it came in.
pub struct Packet<'a> {
    pub from: Ssrc,
    /// Goes on past 65535.
    pub number: u64,
    pub time: u32,
    /// When it was recorded.
    pub at: Instant,
    /// Only of VP8: the others hide where a picture begins that needs no other.
    pub vp8: bool,
    pub payload: &'a [u8],
}

#[derive(Debug, PartialEq)]
pub struct Out {
    pub number: u64,
    pub time: u32,
    pub patch: Option<Vp8Patch>,
}

#[derive(Default)]
pub struct Forward {
    /// Which stream is passed on, and what is added to its numbers.
    now: Option<Now>,
    /// Which stream it should be instead, from its next whole picture on.
    next: Option<Ssrc>,
    last: Option<Last>,
}

struct Now {
    from: Ssrc,
    /// What was sent before this has a number that another packet already got.
    least: u64,
    number: i64,
    time: u32,
    picture: u16,
    base_layer: u8,
}

struct Last {
    number: u64,
    time: u32,
    at: Instant,
    picture: u16,
    base_layer: u8,
}

impl Forward {
    /// Where the pictures should come from; nothing is passed on when that is nowhere.
    pub fn aim(&mut self, at: Option<Ssrc>) {
        match at {
            None => (self.now, self.next) = (None, None),
            Some(at) if self.now.as_ref().is_some_and(|now| now.from == at) => self.next = None,
            Some(at) => self.next = Some(at),
        }
    }

    /// The stream that a whole picture is needed of before anything can go on.
    pub fn waits_for(&self) -> Option<Ssrc> {
        self.next
    }

    pub fn current(&self) -> Option<Ssrc> {
        self.now.as_ref().map(|now| now.from)
    }

    /// `rate` is how much its clock goes on in a second.
    pub fn pass(&mut self, packet: &Packet, rate: u32) -> Option<Out> {
        let vp8 = packet.vp8.then(|| Vp8Descriptor::parse(packet.payload).ok()).flatten();
        if self.next == Some(packet.from) {
            let whole = vp8.as_ref().is_none_or(|vp8| vp8.starts_keyframe(packet.payload));
            // VP8 without pictures is padding, and nothing begins with that.
            if whole && (vp8.is_some() || !packet.vp8) {
                self.next = None;
                self.now = Some(self.begin(packet, vp8.as_ref(), rate));
            }
        }
        let now = self.now.as_ref().filter(|now| now.from == packet.from)?;
        if packet.number < now.least {
            return None;
        }
        let number = (packet.number as i64 + now.number) as u64;
        let time = packet.time.wrapping_add(now.time);
        let patch = vp8.and_then(|vp8| {
            // The number of a picture has 15 bits, or 7 when the sender keeps it short.
            [0x7fff, 0x7f].into_iter().find_map(|most| {
                let mut patch = vp8.patch();
                if let Some(picture) = vp8.picture_id() {
                    patch = patch.picture_id(picture.wrapping_add(now.picture) & most);
                }
                if let Some(base_layer) = vp8.tl0_pic_idx() {
                    patch = patch.tl0_pic_idx(base_layer.wrapping_add(now.base_layer));
                }
                patch.build().ok()
            })
        });
        if self.last.as_ref().is_none_or(|last| last.number < number) {
            let (picture, base_layer) = match vp8 {
                Some(vp8) => (
                    vp8.picture_id().unwrap_or(0).wrapping_add(now.picture) & 0x7fff,
                    vp8.tl0_pic_idx().unwrap_or(0).wrapping_add(now.base_layer),
                ),
                None => self.last.as_ref().map_or((0, 0), |last| (last.picture, last.base_layer)),
            };
            self.last = Some(Last { number, time, at: packet.at, picture, base_layer });
        }
        Some(Out { number, time, patch })
    }

    fn begin(&self, packet: &Packet, vp8: Option<&Vp8Descriptor>, rate: u32) -> Now {
        let from = packet.from;
        let Some(last) = &self.last else {
            return Now {
                from,
                least: packet.number.saturating_sub(FIRST - 1),
                number: FIRST as i64 - packet.number as i64,
                time: 0,
                picture: 0,
                base_layer: 0,
            };
        };
        // As much later as it was recorded later. The clocks of two streams have nothing in common,
        // and when it came says little: the first picture is large and takes its time.
        let later = packet.at.saturating_duration_since(last.at).as_secs_f64();
        let later = ((later * f64::from(rate)) as u32).max(1);
        let picture = vp8.and_then(Vp8Descriptor::picture_id).unwrap_or(0);
        let base_layer = vp8.and_then(Vp8Descriptor::tl0_pic_idx).unwrap_or(0);
        Now {
            from,
            least: packet.number,
            number: last.number as i64 + 1 - packet.number as i64,
            time: last.time.wrapping_add(later).wrapping_sub(packet.time),
            picture: last.picture.wrapping_add(1).wrapping_sub(picture),
            base_layer: last.base_layer.wrapping_add(1).wrapping_sub(base_layer),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const RATE: u32 = 90_000;

    fn small() -> Ssrc {
        1.into()
    }

    fn large() -> Ssrc {
        2.into()
    }

    /// The beginning of a VP8 picture with a number of 15 bits, and of its base layer.
    fn vp8(whole: bool, picture: u16, base_layer: u8) -> Vec<u8> {
        let [high, low] = (picture | 0x8000).to_be_bytes();
        vec![0x90, 0xe0, high, low, base_layer, 0, u8::from(!whole), 1, 2, 3]
    }

    fn patched(out: &Out, payload: &[u8]) -> (u16, u8) {
        // Only str0m can apply a patch; it is the same when it says the same.
        let vp8 = Vp8Descriptor::parse(payload).unwrap();
        for add in 0..=0x7fff_u16 {
            for base_layer in [90, 91, 92, 255, 0, 1] {
                let picture = add;
                let same = vp8.patch().picture_id(picture).tl0_pic_idx(base_layer).build().ok();
                if same == out.patch {
                    return (picture, base_layer);
                }
            }
        }
        panic!("another patch");
    }

    #[test]
    fn everything_else_goes_on_from_any_packet() {
        let mut forward = Forward::default();
        let at = Instant::now();
        let packet =
            |from, number, time| Packet { from, number, time, at, vp8: false, payload: &[1] };
        assert_eq!(forward.pass(&packet(small(), 70_000, 5), RATE), None, "nobody wants it");
        forward.aim(Some(small()));
        let first = forward.pass(&packet(small(), 70_000, 5), RATE).unwrap();
        assert_eq!((first.number, first.time), (FIRST, 5), "below 65536: nobody knows of more");
        // One that was late, and one that is missing.
        assert_eq!(forward.pass(&packet(small(), 69_999, 5), RATE).unwrap().number, FIRST - 1);
        assert_eq!(forward.pass(&packet(small(), 70_002, 9), RATE).unwrap().number, FIRST + 2);
        assert_eq!(forward.pass(&packet(small(), 60_000, 9), RATE), None);

        // Somebody hides the video for a while and looks again.
        forward.aim(None);
        assert_eq!(forward.pass(&packet(small(), 70_003, 9), RATE), None);
        forward.aim(Some(small()));
        let later =
            Packet { at: at + Duration::from_secs(1), ..packet(small(), 70_100, 9 + RATE + 7) };
        let again = forward.pass(&later, RATE).unwrap();
        assert_eq!((again.number, again.time), (FIRST + 3, 9 + RATE), "no hole to ask about");
        assert_eq!(forward.pass(&packet(small(), 70_099, 9), RATE), None);
    }

    #[test]
    fn another_size_begins_with_a_whole_picture() {
        let mut forward = Forward::default();
        let start = Instant::now();
        let pass = |forward: &mut Forward, from, number, time, ms, payload: &[u8]| {
            let at = start + Duration::from_millis(ms);
            forward.pass(&Packet { from, number, time, at, vp8: true, payload }, RATE)
        };
        forward.aim(Some(small()));
        assert_eq!(pass(&mut forward, small(), 10, 100, 0, &vp8(false, 5, 90)), None);
        let one = vp8(true, 6, 90);
        let out = pass(&mut forward, small(), 11, 200, 0, &one).unwrap();
        assert_eq!((out.number, out.time, patched(&out, &one)), (FIRST, 200, (6, 90)));

        forward.aim(Some(large()));
        assert_eq!(forward.waits_for(), Some(large()));
        assert_eq!(pass(&mut forward, large(), 900, 7000, 10, &vp8(false, 300, 7)), None);
        // Meanwhile the old one goes on.
        let two = vp8(false, 7, 91);
        let out = pass(&mut forward, small(), 12, 200 + 900, 10, &two).unwrap();
        assert_eq!((out.number, patched(&out, &two)), (FIRST + 1, (7, 91)));

        let three = vp8(true, 301, 8);
        let out = pass(&mut forward, large(), 901, 8000, 20, &three).unwrap();
        assert_eq!((out.number, out.time), (FIRST + 2, 200 + 900 + 900));
        assert_eq!(patched(&out, &three), (8, 92));
        assert_eq!(forward.waits_for(), None);
        assert_eq!(pass(&mut forward, small(), 13, 300, 21, &vp8(false, 8, 92)), None);
        assert_eq!(pass(&mut forward, large(), 899, 300, 21, &vp8(false, 8, 92)), None);
        let four = vp8(false, 302, 8);
        let out = pass(&mut forward, large(), 903, 8900, 30, &four).unwrap();
        assert_eq!((out.number, out.time), (FIRST + 4, 200 + 900 + 900 + 900));
        assert_eq!(patched(&out, &four), (9, 92));
    }

    #[test]
    fn short_numbers_of_pictures_stay_short() {
        let mut forward = Forward::default();
        let at = Instant::now();
        // Without the bit that says that there are 15.
        let short = |picture: u8| vec![0x90, 0xe0, picture, 5, 0, 0, 1, 2, 3];
        let pass = |forward: &mut Forward, from, payload: &[u8]| {
            let packet = Packet { from, number: 1, time: 0, at, vp8: true, payload };
            forward.pass(&packet, RATE).unwrap().patch
        };
        let patch = |payload: &[u8], picture, base_layer| {
            let vp8 = Vp8Descriptor::parse(payload).unwrap();
            vp8.patch().picture_id(picture).tl0_pic_idx(base_layer).build().ok()
        };
        forward.aim(Some(small()));
        let one = short(127);
        assert_eq!(pass(&mut forward, small(), &one), patch(&one, 127, 5));
        forward.aim(Some(large()));
        let two = short(3);
        let out = pass(&mut forward, large(), &two);
        assert!(out.is_some());
        assert_eq!(out, patch(&two, 0, 6));
    }

    #[test]
    fn changing_ones_mind_keeps_the_picture_that_is_there() {
        let mut forward = Forward::default();
        let at = Instant::now();
        let whole = vp8(true, 1, 1);
        let packet =
            |from, number| Packet { from, number, time: 0, at, vp8: true, payload: &whole };
        forward.aim(Some(small()));
        forward.pass(&packet(small(), 1), RATE).unwrap();
        forward.aim(Some(large()));
        forward.aim(Some(small()));
        assert_eq!(forward.waits_for(), None);
        assert_eq!(forward.pass(&packet(large(), 1), RATE), None);
        assert_eq!(forward.pass(&packet(small(), 2), RATE).unwrap().number, FIRST + 1);
    }
}
