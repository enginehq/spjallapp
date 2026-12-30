//! The few words that are in no window.

use spjallapp_meet::link::LinkWhy;
use spjallapp_meet::{Stage, Why};
use spjallapp_ui::Lang;

use crate::links::Trouble;

#[derive(Clone, Copy)]
pub struct Words(pub Lang);

impl Words {
    fn pick<T>(self, en: T, is: T) -> T {
        match self.0 {
            Lang::En => en,
            Lang::Is => is,
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub fn open(self) -> &'static str {
        self.pick("Open Spjallapp", "Opna Spjallapp")
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub fn quit(self) -> &'static str {
        self.pick("Quit", "Hætta")
    }

    #[cfg(target_os = "android")]
    pub fn no_start(self) -> &'static str {
        self.pick(
            "Spjallapp could not start. Close it and open it again.",
            "Spjallapp fór ekki í gang. Lokaðu því og opnaðu það aftur.",
        )
    }

    pub fn invited(self, by: Option<&str>) -> String {
        match by {
            Some(by) => self
                .pick(format!("{by} wants to chat with you"), format!("{by} vill spjalla við þig")),
            None => self
                .pick("You have been invited to a chat", "Þér hefur verið boðið í samtal")
                .into(),
        }
    }

    /// In a notice that has the caller's name above it.
    pub fn calling(self, video: bool) -> &'static str {
        if video {
            self.pick("Incoming video call", "Myndsímtal til þín")
        } else {
            self.pick("Incoming call", "Símtal til þín")
        }
    }

    /// In a notice that has the group's name above it.
    pub fn started(self, by: &str) -> String {
        self.pick(format!("{by} started a call"), format!("{by} hóf símtal"))
    }

    pub fn stage(self, stage: Stage) -> Option<&'static str> {
        match stage {
            Stage::Joining => Some(self.pick("Connecting…", "Tengist…")),
            Stage::Calling => Some(self.pick("Calling…", "Hringi…")),
            Stage::On { .. } => None,
            Stage::Lost => {
                Some(self.pick(
                    "The connection was lost. Trying again…",
                    "Sambandið rofnaði. Reyni aftur…",
                ))
            }
        }
    }

    /// The microphone, the camera or the screen; `why` is in the system's own words.
    pub fn device(self, why: &str) -> String {
        self.pick(
            format!("Something did not turn on: {why}"),
            format!("Ekki tókst að kveikja: {why}"),
        )
    }

    /// Stands where a call in a chat has the chat's name.
    pub fn by_link(self) -> &'static str {
        self.pick("Call by link", "Símtal með hlekk")
    }

    pub fn trouble(self, trouble: &Trouble) -> &'static str {
        match trouble {
            Trouble::Link(why) => self.link(why),
            Trouble::StillInCall => self.pick(
                "The call you are in could not be left. Try again.",
                "Ekki tókst að fara úr símtalinu sem þú ert í. Reyndu aftur.",
            ),
        }
    }

    fn link(self, why: &LinkWhy) -> &'static str {
        match why {
            LinkWhy::Left | LinkWhy::Over => self.pick(
                "This call link does not work any more",
                "Þessi símtalshlekkur virkar ekki lengur",
            ),
            LinkWhy::Full => self.pick("The call is full", "Símtalið er fullt"),
            LinkWhy::TooFast => self.pick(
                "That was too often. Try again in a minute.",
                "Þetta var of oft. Reyndu aftur eftir mínútu.",
            ),
            LinkWhy::TooMany => self.pick(
                "You have too many call links. End the ones you have first.",
                "Þú átt of marga símtalshlekki. Lokaðu þeim fyrst.",
            ),
            LinkWhy::NotAllowed => self.pick(
                "You may not make call links on this server",
                "Þú mátt ekki búa til símtalshlekki á þessum netþjóni",
            ),
            LinkWhy::Lost => self.pick(
                "The call ended because the connection was lost",
                "Símtalið slitnaði því sambandið rofnaði",
            ),
            LinkWhy::Failed(_) => self.pick(
                "The server for call links did not answer as it should. Try again.",
                "Netþjónninn fyrir símtalshlekki svaraði ekki eins og hann á að gera. Reyndu aftur.",
            ),
        }
    }

    /// Nothing when somebody ended it on purpose.
    pub fn ended(self, why: &Why) -> Option<&'static str> {
        Some(match why {
            Why::Left | Why::OtherLeft | Why::Nobody => return None,
            Why::Declined => self.pick("The call was declined", "Símtalinu var hafnað"),
            Why::NoAnswer => self.pick("Nobody answered", "Enginn svaraði"),
            Why::NotReached => self.pick(
                "The call could not be made to ring. Try again.",
                "Ekki tókst að hringja. Reyndu aftur.",
            ),
            Why::Lost => self.pick(
                "The call ended because the connection was lost",
                "Símtalið slitnaði því sambandið rofnaði",
            ),
            Why::NotEncrypted => self.pick(
                "This chat is not encrypted, so there are no calls in it",
                "Þetta samtal er ekki dulkóðað og því er ekki hægt að hringja í því",
            ),
            Why::NotAllowed => self.pick(
                "You may not start calls in this chat",
                "Þú mátt ekki hefja símtöl í þessu samtali",
            ),
            Why::Failed(_) => {
                self.pick("The call did not work. Try again.", "Símtalið mistókst. Reyndu aftur.")
            }
        })
    }
}
