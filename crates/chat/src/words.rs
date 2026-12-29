//! What the chat side says to people, in their language. The windows have
//! their own.

use matrix_sdk::ruma::api::error::ErrorKind;
use matrix_sdk::{HttpError, RumaApiError};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    Icelandic,
}

#[derive(Clone, Copy)]
pub struct Words(pub Language);

/// Something that happened in a chat. The names are who did it and to whom.
pub enum Event<'a> {
    Started(&'a str),
    Added(&'a str, &'a str),
    Joined(&'a str),
    Left(&'a str),
    Removed(&'a str, &'a str),
    /// Did not want to join.
    Declined(&'a str),
    /// The invitation was taken back.
    Uninvited(&'a str, &'a str),
    Named(&'a str, &'a str),
    Pictured(&'a str),
    NewName(&'a str, &'a str),
    NewPicture(&'a str),
    CallStarted(&'a str),
}

impl Words {
    fn say(self, english: impl Into<String>, icelandic: impl Into<String>) -> Arc<str> {
        match self.0 {
            Language::English => english.into().into(),
            Language::Icelandic => icelandic.into().into(),
        }
    }

    pub fn event(self, event: &Event) -> Arc<str> {
        match event {
            Event::Started(who) => self.say(
                format!("{who} started the chat"),
                format!("{who} stofnaði spjallið"),
            ),
            Event::Added(who, whom) => self.say(
                format!("{who} added {whom}"),
                format!("{who} bætti við: {whom}"),
            ),
            Event::Joined(who) => self.say(format!("{who} joined"), format!("{who} er með")),
            Event::Left(who) => self.say(format!("{who} left"), format!("{who} hætti")),
            Event::Removed(who, whom) => self.say(
                format!("{who} removed {whom}"),
                format!("{who} fjarlægði: {whom}"),
            ),
            Event::Declined(who) => self.say(
                format!("{who} declined the invitation"),
                format!("{who} afþakkaði boðið"),
            ),
            Event::Uninvited(who, whom) => self.say(
                format!("{who} withdrew the invitation to {whom}"),
                format!("{who} dró boðið til baka: {whom}"),
            ),
            Event::Named(who, name) => self.say(
                format!("{who} named the chat “{name}”"),
                format!("{who} nefndi spjallið „{name}“"),
            ),
            Event::Pictured(who) => self.say(
                format!("{who} changed the picture of the chat"),
                format!("{who} breytti mynd spjallsins"),
            ),
            Event::NewName(old, new) => self.say(
                format!("{old} is now called {new}"),
                format!("{old} heitir nú {new}"),
            ),
            Event::NewPicture(who) => self.say(
                format!("{who} has a new picture"),
                format!("{who} er með nýja mynd"),
            ),
            Event::CallStarted(who) => self.say(format!("{who} called"), format!("{who} hringdi")),
        }
    }

    // What stands for a message in the list and in a quote.

    pub fn picture(self) -> Arc<str> {
        self.say("Picture", "Mynd")
    }
    pub fn video(self) -> Arc<str> {
        self.say("Video", "Myndband")
    }
    pub fn sound(self) -> Arc<str> {
        self.say("Recording", "Upptaka")
    }
    pub fn deleted(self) -> Arc<str> {
        self.say("Deleted message", "Eydd skilaboð")
    }
    pub fn locked(self) -> Arc<str> {
        self.say("Locked message", "Læst skilaboð")
    }
    pub fn poll(self) -> Arc<str> {
        self.say("Poll", "Könnun")
    }
    pub fn place(self) -> Arc<str> {
        self.say("Location", "Staðsetning")
    }
    pub fn unknown(self) -> Arc<str> {
        self.say(
            "Something this version cannot show",
            "Eitthvað sem þessi útgáfa getur ekki sýnt",
        )
    }

    // Why a message is locked.

    pub fn key_missing(self) -> Arc<str> {
        self.say(
            "Waiting for the key to this message",
            "Beðið eftir lyklinum að þessum skilaboðum",
        )
    }
    pub fn before_me(self) -> Arc<str> {
        self.say(
            "Sent before you were in this chat",
            "Sent áður en þú varst með í spjallinu",
        )
    }
    pub fn needs_confirming(self) -> Arc<str> {
        self.say(
            "Confirm this device to read older messages",
            "Staðfestu þetta tæki til að lesa eldri skilaboð",
        )
    }
    pub fn no_backup(self) -> Arc<str> {
        self.say(
            "Sent before this device was added, and there is no backup",
            "Sent áður en þessu tæki var bætt við og ekkert afrit er til",
        )
    }
    pub fn stranger_device(self) -> Arc<str> {
        self.say(
            "Sent from a device that its owner has not confirmed",
            "Sent úr tæki sem eigandinn hefur ekki staðfest",
        )
    }
    pub fn changed_person(self) -> Arc<str> {
        self.say(
            "The sender’s identity is not the one it was",
            "Auðkenni sendandans er ekki það sama og áður",
        )
    }

    // Why a message is doubtful.

    pub fn not_encrypted(self) -> Arc<str> {
        self.say(
            "This message was not encrypted",
            "Þessi skilaboð voru ekki dulkóðuð",
        )
    }
    pub fn doubtful(self) -> Arc<str> {
        self.say(
            "It cannot be proved who sent this message",
            "Ekki er hægt að sanna hver sendi þessi skilaboð",
        )
    }

    // Why comparing pictures stopped.

    pub fn check_stopped(self) -> Arc<str> {
        self.say("The other side stopped", "Hinn aðilinn hætti við")
    }
    pub fn check_differs(self) -> Arc<str> {
        self.say(
            "The pictures were not the same. Somebody may be listening in: do not trust this chat until you know why.",
            "Myndirnar voru ekki eins. Einhver gæti verið að hlera: ekki treysta þessu spjalli fyrr en þú veist hvers vegna.",
        )
    }
    pub fn check_too_late(self) -> Arc<str> {
        self.say("Nobody answered in time", "Enginn svaraði í tæka tíð")
    }
    pub fn no_other_device(self) -> Arc<str> {
        self.say(
            "There is no other device to compare with",
            "Það er ekkert annað tæki til að bera saman við",
        )
    }
    pub fn no_identity(self) -> Arc<str> {
        self.say(
            "This person has not set up their encryption yet",
            "Þessi manneskja hefur ekki enn sett upp dulkóðunina sína",
        )
    }

    /// The name of a picture to compare; the SDK has them in English.
    pub fn emoji(self, name: &str) -> Arc<str> {
        let icelandic = match name {
            "Dog" => "Hundur",
            "Cat" => "Köttur",
            "Lion" => "Ljón",
            "Horse" => "Hestur",
            "Unicorn" => "Einhyrningur",
            "Pig" => "Svín",
            "Elephant" => "Fíll",
            "Rabbit" => "Kanína",
            "Panda" => "Panda",
            "Rooster" => "Hani",
            "Penguin" => "Mörgæs",
            "Turtle" => "Skjaldbaka",
            "Fish" => "Fiskur",
            "Octopus" => "Kolkrabbi",
            "Butterfly" => "Fiðrildi",
            "Flower" => "Blóm",
            "Tree" => "Tré",
            "Cactus" => "Kaktus",
            "Mushroom" => "Sveppur",
            "Globe" => "Hnöttur",
            "Moon" => "Tungl",
            "Cloud" => "Ský",
            "Fire" => "Eldur",
            "Banana" => "Banani",
            "Apple" => "Epli",
            "Strawberry" => "Jarðarber",
            "Corn" => "Maís",
            "Pizza" => "Pítsa",
            "Cake" => "Kaka",
            "Heart" => "Hjarta",
            "Smiley" => "Broskall",
            "Robot" => "Vélmenni",
            "Hat" => "Hattur",
            "Glasses" => "Gleraugu",
            "Spanner" => "Skiptilykill",
            "Santa" => "Jólasveinn",
            "Thumbs Up" => "Þumall upp",
            "Umbrella" => "Regnhlíf",
            "Hourglass" => "Stundaglas",
            "Clock" => "Klukka",
            "Gift" => "Gjöf",
            "Light Bulb" => "Ljósapera",
            "Book" => "Bók",
            "Pencil" => "Blýantur",
            "Paperclip" => "Bréfaklemma",
            "Scissors" => "Skæri",
            "Lock" => "Hengilás",
            "Key" => "Lykill",
            "Hammer" => "Hamar",
            "Telephone" => "Sími",
            "Flag" => "Fáni",
            "Train" => "Lest",
            "Bicycle" => "Reiðhjól",
            "Aeroplane" => "Flugvél",
            "Rocket" => "Eldflaug",
            "Trophy" => "Bikar",
            "Ball" => "Bolti",
            "Guitar" => "Gítar",
            "Trumpet" => "Trompet",
            "Bell" => "Bjalla",
            "Anchor" => "Akkeri",
            "Headphones" => "Heyrnartól",
            "Folder" => "Mappa",
            "Pin" => "Teiknibóla",
            other => other,
        };
        self.say(name, icelandic)
    }

    pub fn thrown_out(self) -> Arc<str> {
        self.say(
            "This device was signed out from somewhere else",
            "Þetta tæki var skráð út annars staðar frá",
        )
    }
    pub fn wrong_recovery_key(self) -> Arc<str> {
        self.say(
            "That is not the recovery key",
            "Þetta er ekki endurheimtarlykillinn",
        )
    }
    pub fn too_big(self) -> Arc<str> {
        self.say(
            "The server does not take files this big",
            "Þjónninn tekur ekki við svona stórum skrám",
        )
    }
    pub fn changed_people(self, names: &str) -> Arc<str> {
        self.say(
            format!("Not sent: the identity of {names} is not the one it was"),
            format!("Ekki sent: auðkenni er ekki það sama og áður hjá {names}"),
        )
    }
    pub fn unconfirmed_sender(self) -> Arc<str> {
        self.say(
            "Not sent: confirm this device first",
            "Ekki sent: staðfestu þetta tæki fyrst",
        )
    }

    /// Says what went wrong as well as it can, without the machinery.
    pub fn error(self, error: &anyhow::Error) -> Arc<str> {
        for cause in error.chain() {
            let http = match cause.downcast_ref::<matrix_sdk::Error>() {
                Some(matrix_sdk::Error::Http(http)) => Some(&**http),
                _ => cause.downcast_ref::<HttpError>(),
            };
            if let Some(told) = http.and_then(|http| self.http(http)) {
                return told;
            }
        }
        let told = error.root_cause().to_string();
        self.say(
            format!("That did not work: {told}"),
            format!("Það tókst ekki: {told}"),
        )
    }

    fn http(self, error: &HttpError) -> Option<Arc<str>> {
        if let Some(kind) = error.client_api_error_kind() {
            return Some(match kind {
                ErrorKind::Forbidden => {
                    self.say("Wrong name or password", "Rangt nafn eða lykilorð")
                }
                ErrorKind::UserInUse => {
                    self.say("Somebody has that name already", "Nafnið er þegar í notkun")
                }
                ErrorKind::InvalidUsername => self.say(
                    "A name can only have the letters a–z, digits and . _ = - /",
                    "Í nafni mega bara vera stafirnir a–z, tölustafir og . _ = - /",
                ),
                ErrorKind::WeakPassword => self.say(
                    "The password is too easy to guess",
                    "Of auðvelt er að giska á lykilorðið",
                ),
                ErrorKind::LimitExceeded(_) => self.say(
                    "Too many tries. Wait a little and try again.",
                    "Of margar tilraunir. Bíddu aðeins og reyndu aftur.",
                ),
                ErrorKind::TooLarge => self.too_big(),
                ErrorKind::UserDeactivated => self.say(
                    "This account has been closed",
                    "Þessum reikningi hefur verið lokað",
                ),
                _ => return None,
            });
        }
        if let HttpError::Api(api) = error
            && let matrix_sdk::ruma::api::error::FromHttpResponseError::Server(server) = &**api
            && let RumaApiError::AuthResponse(_) = server
        {
            return Some(self.say(
                "The server did not accept the invite code",
                "Þjónninn samþykkti ekki boðskóðann",
            ));
        }
        matches!(error, HttpError::Reqwest(_)).then(|| {
            self.say(
                "The server could not be reached",
                "Ekki náðist samband við þjóninn",
            )
        })
    }
}
