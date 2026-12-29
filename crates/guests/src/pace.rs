//! How often one address may ask. Everybody can save up a minute's worth.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

/// So many addresses are remembered at most.
const MOST: usize = 20_000;

pub struct Pace {
    a_minute: f64,
    left: Mutex<HashMap<IpAddr, (f64, Instant)>>,
}

impl Pace {
    pub fn new(a_minute: u32) -> Self {
        Self { a_minute: a_minute.into(), left: Mutex::default() }
    }

    /// Whether `who` may ask once more now.
    pub fn allows(&self, who: IpAddr) -> bool {
        let who = one(who);
        let now = Instant::now();
        let filled = |(left, at): (f64, Instant)| {
            (left + (now - at).as_secs_f64() / 60.0 * self.a_minute).min(self.a_minute)
        };
        let mut all = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        if all.len() >= MOST {
            all.retain(|_, entry| filled(*entry) < self.a_minute);
            // Somebody with that many addresses cannot be held up like this anyway. Then
            // everybody starts anew rather than nobody getting in.
            if all.len() >= MOST {
                all.clear();
            }
        }
        let left = all.get(&who).map_or(self.a_minute, |entry| filled(*entry));
        let may = left >= 1.0;
        all.insert(who, (if may { left - 1.0 } else { left }, now));
        may
    }
}

/// One household has a whole block of IPv6 addresses, so the block counts as one.
fn one(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(address) => {
            let [a, b, c, d, ..] = address.segments();
            Ipv6Addr::new(a, b, c, d, 0, 0, 0, 0).into()
        }
        address => address,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_address_has_its_own() {
        let pace = Pace::new(3);
        let ask = |address: &str| pace.allows(address.parse().unwrap());
        assert!(ask("192.0.2.1") && ask("192.0.2.1") && ask("::ffff:192.0.2.1"));
        assert!(!ask("192.0.2.1"));
        assert!(ask("192.0.2.2"));
        assert!(ask("2001:db8::1") && ask("2001:db8::2") && ask("2001:db8::3"));
        assert!(!ask("2001:db8:0:0:ffff::1"));
        assert!(ask("2001:db8:0:1::1"));
    }

    #[test]
    fn it_comes_back() {
        let pace = Pace::new(600);
        let who = "192.0.2.1".parse().unwrap();
        while pace.allows(who) {}
        std::thread::sleep(std::time::Duration::from_millis(250));
        assert!(pace.allows(who));
    }

    #[test]
    fn it_does_not_grow_for_ever() {
        let pace = Pace::new(3);
        for i in 0..50_000u32 {
            assert!(pace.allows(IpAddr::V4(i.into())));
        }
        assert!(pace.left.lock().unwrap().len() <= MOST);
    }
}
