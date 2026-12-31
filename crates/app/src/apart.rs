//! Reads documents where the system has no view that could be trusted with a file from somebody
//! else: takes them apart, and the window draws what is in them.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rune::NativeView;
use spjallapp_read::{Document, kind, read};
use spjallapp_ui::{Opens, Reader};

type Tell = Arc<dyn Fn(Came) + Send + Sync>;

pub struct Came {
    /// Nothing when it could not be read.
    pub document: Option<Document>,
    mine: u64,
    turn: Arc<AtomicU64>,
}

impl Came {
    /// Whether it is still the one that is wanted. To be asked where the window is: it may be closed
    /// while this is on its way.
    pub fn is_wanted(&self) -> bool {
        self.turn.load(Ordering::Relaxed) == self.mine
    }
}

pub struct Apart {
    tell: Tell,
    /// Counts those that were opened and closed.
    turn: Arc<AtomicU64>,
}

impl Apart {
    pub fn new(tell: impl Fn(Came) + Send + Sync + 'static) -> Self {
        Self { tell: Arc::new(tell), turn: Arc::default() }
    }
}

impl Reader for Apart {
    fn reads(&self, name: &str) -> bool {
        kind(name).is_some()
    }

    fn open(&mut self, name: &str, bytes: &Arc<[u8]>, _: &NativeView) -> Opens {
        let mine = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let (tell, turn) = (self.tell.clone(), self.turn.clone());
        let (name, bytes) = (name.to_string(), bytes.clone());
        let reading = std::thread::Builder::new().name("documents".into()).spawn(move || {
            tell(Came { document: read(&name, &bytes), mine, turn });
        });
        if reading.is_ok() { Opens::Later } else { Opens::Cannot }
    }

    fn close(&mut self) {
        self.turn.fetch_add(1, Ordering::Relaxed);
    }
}
