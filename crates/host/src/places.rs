//! How many can be here at once, and how many of them from one address.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};

pub struct Places {
    all: usize,
    each: usize,
    taken: Mutex<Taken>,
}

#[derive(Default)]
struct Taken {
    all: usize,
    by: HashMap<IpAddr, usize>,
}

/// Somebody's place, until this is dropped.
pub struct Place {
    of: Arc<Places>,
    who: Option<IpAddr>,
}

impl Places {
    pub fn new(all: usize, each: usize) -> Arc<Self> {
        Arc::new(Self { all, each, taken: Mutex::default() })
    }

    /// Unless there are too many.
    pub fn take(self: &Arc<Self>, from: IpAddr) -> Option<Place> {
        let who = who(from);
        let mut taken = self.taken.lock().unwrap();
        if taken.all >= self.all {
            return None;
        }
        if let Some(who) = who {
            let theirs = taken.by.entry(who).or_default();
            if *theirs >= self.each {
                return None;
            }
            *theirs += 1;
        }
        taken.all += 1;
        Some(Place { of: self.clone(), who })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = self.of.taken.lock().unwrap();
        taken.all -= 1;
        if let Some(who) = self.who
            && let Some(theirs) = taken.by.get_mut(&who)
        {
            *theirs -= 1;
            if *theirs == 0 {
                taken.by.remove(&who);
            }
        }
    }
}

/// Whose address that is. In IPv6 everybody has very many, which begin with the same 64 bits. An
/// address that is only good inside of some network may be that of a router which everybody comes
/// through, as with Docker, so nobody is counted by it.
fn who(from: IpAddr) -> Option<IpAddr> {
    match from.to_canonical() {
        IpAddr::V4(at) => {
            let [a, b, ..] = at.octets();
            let shared = a == 100 && (64..128).contains(&b);
            let inside = at.is_private() || at.is_loopback() || at.is_link_local() || shared;
            (!inside).then_some(at.into())
        }
        IpAddr::V6(at) => {
            let inside = at.is_loopback() || at.is_unique_local() || at.is_unicast_link_local();
            let net = at.to_bits() >> 64 << 64;
            (!inside).then(|| std::net::Ipv6Addr::from_bits(net).into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nobody_takes_all_of_them() {
        let places = Places::new(5, 2);
        let take = |from: &str| places.take(from.parse().unwrap());
        let mut here = vec![take("198.51.100.1").unwrap(), take("::ffff:198.51.100.1").unwrap()];
        assert!(take("198.51.100.1").is_none());
        // All of these are one network.
        here.push(take("2001:db8:1:2::1").unwrap());
        here.push(take("2001:db8:1:2:ffff::9").unwrap());
        assert!(take("2001:db8:1:2::3").is_none());
        here.push(take("2001:db8:1:3::3").unwrap());
        assert!(take("203.0.113.7").is_none(), "there are five");
        here.remove(0);
        here.push(take("198.51.100.1").unwrap());
        here.clear();
        assert!(places.taken.lock().unwrap().by.is_empty());
        let inside: Vec<_> = (0..5).map(|_| take("172.18.0.1").unwrap()).collect();
        assert!(take("172.18.0.1").is_none() && inside.len() == 5);
    }
}
