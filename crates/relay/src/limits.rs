//! How much one person can ask for. Everybody who gets here was let in by one of our servers, but
//! one of them must not be able to stop the calls of all the others.

use std::time::{Duration, Instant};

use spjallapp_wire::{Ask, Offer, SIZES};

/// An offer with every section that there can be, in the words of a browser, is half of that.
pub const MESSAGE: usize = 1 << 20;
/// Sections of an offer: a voice and a camera of everybody, and some more.
pub const SECTIONS: usize = 200;
/// Lines of one section. A browser that knows every codec writes some two hundred.
pub const LINES: usize = 1000;
/// Streams of one section: three sizes, each with two others that repair it.
pub const STREAMS: usize = 32;
pub const TRACKS_EACH: usize = 12;
/// People in one call, and calls.
pub const PEOPLE: usize = 64;
pub const ROOMS: usize = 1000;
/// Names of everything: of people, of rooms, and of what they send.
pub const NAME: usize = 256;

/// The name of a section, which str0m has little room for, and of a kind of video.
const SHORT: usize = 16;

/// Whether that is something that a client of ours could ask for. Everything in it is kept, and some
/// of it told to everybody again and again.
pub fn fits(ask: &Ask) -> bool {
    let short = |name: &String| name.len() <= SHORT && name.bytes().all(|b| b.is_ascii_graphic());
    match ask {
        Ask::Join { can, .. } => can.len() <= SHORT && can.iter().all(short),
        Ask::Offer(Offer { sends, gets, .. }) => {
            sends.len() <= SECTIONS
                && gets.len() <= SECTIONS
                && sends.keys().chain(gets.keys()).all(short)
                && sends.values().all(|one| one.sizes.len() <= SIZES.len())
        }
        Ask::Look { sizes } => sizes.len() <= SECTIONS && sizes.keys().all(short),
        Ask::Mute { mid, .. } => short(mid),
        Ask::Ping | Ask::Leave => true,
    }
}

/// Lets a good deal through at once, and then only so much. Whoever asks for more waits.
pub struct Pace {
    many: u32,
    every: Duration,
    /// When everything that was asked for so far is paid for.
    paid: Instant,
}

impl Pace {
    pub fn new(many: u32, every: Duration, now: Instant) -> Self {
        Self { many, every, paid: now }
    }

    /// Whether there is room for another one now, which it then takes.
    pub fn takes(&mut self, now: Instant) -> bool {
        let paid = self.paid.max(now) + self.every;
        let room = paid <= now + self.every * self.many;
        if room {
            self.paid = paid;
        }
        room
    }

    /// How long the next one has to wait.
    pub fn wait(&mut self, now: Instant) -> Duration {
        self.paid = self.paid.max(now) + self.every;
        self.paid.saturating_duration_since(now + self.every * self.many)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_so_much_goes_through() {
        let start = Instant::now();
        let mut pace = Pace::new(3, Duration::from_secs(1), start);
        let mut at = |seconds| pace.wait(start + Duration::from_secs(seconds)).as_secs();
        assert_eq!([at(0), at(0), at(0), at(0), at(0)], [0, 0, 0, 1, 2]);
        assert_eq!([at(10), at(10), at(10), at(10)], [0, 0, 0, 1]);
        let mut pace = Pace::new(2, Duration::from_secs(1), start);
        let mut at = |seconds| pace.takes(start + Duration::from_secs(seconds));
        assert_eq!(
            [at(0), at(0), at(0), at(0), at(1), at(1)],
            [true, true, false, false, true, false]
        );
    }
}
