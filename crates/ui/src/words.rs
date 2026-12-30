//! Every word a person reads, in each language, so that none are scattered over the views.
//!
//! Icelandic bends names by their place in a sentence, which a program cannot do for a name it
//! does not know. So a sentence with a name in it is built to need the plain form, or the name
//! stands on its own beside the words.

use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    En,
    Is,
}

impl Lang {
    /// The first language in the person's own order that we speak; English when there is none.
    pub fn from_system(tags: &[String]) -> Self {
        tags.iter()
            .find_map(|tag| match tag.split(['-', '_']).next()? {
                "is" => Some(Lang::Is),
                "en" => Some(Lang::En),
                _ => None,
            })
            .unwrap_or(Lang::En)
    }

    pub fn words(self) -> &'static Words {
        match self {
            Lang::En => &EN,
            Lang::Is => &IS,
        }
    }
}

macro_rules! words {
    ($($name:ident: $en:literal, $is:literal;)*) => {
        pub struct Words {
            pub lang: Lang,
            pub weekdays: [&'static str; 7],
            pub weekdays_short: [&'static str; 7],
            pub months: [&'static str; 12],
            $(pub $name: &'static str,)*
        }

        static EN: Words = Words {
            lang: Lang::En,
            weekdays: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
            weekdays_short: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
            months: [
                "January", "February", "March", "April", "May", "June", "July", "August",
                "September", "October", "November", "December",
            ],
            $($name: $en,)*
        };

        static IS: Words = Words {
            lang: Lang::Is,
            weekdays: [
                "mánudagur", "þriðjudagur", "miðvikudagur", "fimmtudagur", "föstudagur",
                "laugardagur", "sunnudagur",
            ],
            weekdays_short: ["mán.", "þri.", "mið.", "fim.", "fös.", "lau.", "sun."],
            months: [
                "janúar", "febrúar", "mars", "apríl", "maí", "júní", "júlí", "ágúst",
                "september", "október", "nóvember", "desember",
            ],
            $($name: $is,)*
        };
    };
}

words! {
    today: "Today", "Í dag";
    yesterday: "Yesterday", "Í gær";

    // Anywhere
    cancel: "Cancel", "Hætta við";
    close: "Close", "Loka";
    done: "Done", "Lokið";
    save: "Save", "Vista";
    delete: "Delete", "Eyða";
    again: "Try again", "Reyna aftur";
    back: "Back", "Til baka";
    copy: "Copy", "Afrita";
    you: "You", "Þú";

    // Signing in
    tagline: "Private chat and calls. Nobody else can listen in.", "Spjall og símtöl sem enginn annar kemst í.";
    sign_in: "Sign in", "Skrá mig inn";
    create_account: "Create account", "Stofna aðgang";
    server: "Server", "Netþjónn";
    user_name: "Username", "Notandanafn";
    password: "Password", "Lykilorð";
    show_password: "Show password", "Sýna lykilorð";
    hide_password: "Hide password", "Fela lykilorð";
    invite_code: "Invite code", "Boðskóði";
    invite_code_help: "You get it from whoever runs the server.", "Þú færð hann hjá þeim sem sér um netþjóninn.";
    no_account_yet: "New here?", "Ertu ekki með aðgang?";
    have_account: "Already have an account?", "Ertu með aðgang?";
    signing_in: "Signing in…", "Skrái þig inn…";
    creating_account: "Creating your account…", "Stofna aðganginn…";
    starting: "Starting…", "Ræsi…";

    // The list
    chats: "Chats", "Samtöl";
    find_chat: "Search", "Leita";
    new_chat: "New chat", "Nýtt samtal";
    no_chats: "No chats yet", "Engin samtöl enn";
    no_chats_help: "Start one with somebody you know.", "Byrjaðu samtal við einhvern sem þú þekkir.";
    nothing_found: "Nothing found", "Ekkert fannst";
    muted: "Notifications are off", "Slökkt á tilkynningum";
    invitation: "Invitation", "Boð";
    accept: "Accept", "Þiggja";
    decline: "Decline", "Afþakka";
    in_call: "Call in progress", "Símtal í gangi";
    names_you: "Mentions you", "Minnst á þig";
    settings: "Settings", "Stillingar";
    choose_chat: "Choose a chat to read it here.", "Veldu samtal til að lesa það hér.";

    // Connection
    connecting: "Connecting…", "Tengist…";
    offline: "No connection. Trying again…", "Ekkert samband. Reyni aftur…";

    // A chat
    details: "Details", "Nánar";
    call: "Call", "Hringja";
    opening: "Opening…", "Opna…";
    encrypted: "End-to-end encrypted", "Dulkóðað enda á milli";
    encrypted_short: "Encrypted", "Dulkóðað";
    encrypted_help: "Only the people in this chat can read it. The server cannot.", "Aðeins fólkið í samtalinu getur lesið það. Netþjónninn getur það ekki.";
    not_encrypted: "This chat is not encrypted. Whoever runs the server can read it.", "Þetta samtal er ekki dulkóðað. Sá sem rekur netþjóninn getur lesið það.";
    beginning: "The chat begins here", "Hér hefst samtalið";
    load_older: "Load older messages", "Sækja eldri skilaboð";
    loading_older: "Loading older messages…", "Sæki eldri skilaboð…";
    new: "New", "Nýtt";
    to_newest: "To the newest message", "Að nýjustu skilaboðum";
    messages: "Messages", "Skilaboð";
    edited: "edited", "breytt";
    sending: "Sending…", "Sendi…";
    not_sent: "Not sent", "Ekki sent";
    chat_gone_not_sent: "Not sent, in a chat that you are no longer in", "Ekki sent, í samtali sem þú ert ekki lengur í";
    change_not_sent: "Change not sent", "Breyting ekki send";
    let_be: "Discard", "Henda";
    deleted: "Message deleted", "Skilaboðum eytt";
    file: "File", "Skrá";
    sound: "Voice message", "Hljóðskilaboð";
    video: "Video", "Myndband";
    picture: "Picture", "Mynd";
    play_later: "Cannot be played here yet. Save it to play it.", "Ekki er hægt að spila þetta hér enn. Vistaðu skrána til að spila hana.";
    zoom_in: "Zoom in", "Stækka";
    zoom_out: "Zoom out", "Minnka";
    zoom_fit: "Fit", "Passa í glugga";

    // Writing
    write: "Write a message…", "Skrifa skilaboð…";
    caption: "Add a caption…", "Skrifa texta með…";
    send: "Send", "Senda";
    attach: "Attach files", "Hengja við skrár";
    remove_file: "Remove", "Fjarlægja";
    drop_here: "Drop to attach", "Slepptu til að hengja við";
    pasted: "Pasted picture", "Mynd af klemmuspjaldi";
    emoji: "Emoji", "Tjákn";
    replying: "Reply", "Svar";
    editing: "Editing your message", "Breyta skilaboðum";

    // What can be done with a message
    reply: "Reply", "Svara";
    react: "React", "Bregðast við";
    copy_text: "Copy text", "Afrita texta";
    edit: "Edit", "Breyta";
    save_as: "Save as…", "Vista sem…";
    more: "More", "Meira";
    delete_message: "Delete this message?", "Eyða þessum skilaboðum?";
    delete_message_help: "It disappears for everyone in the chat.", "Þau hverfa hjá öllum í samtalinu.";

    // New chats and people
    private_chat: "Private chat", "Einkasamtal";
    group: "Group", "Hópur";
    find_people: "Name or @name:server", "Nafn eða @nafn:netþjónn";
    find_people_help: "Search for somebody by name.", "Leitaðu að fólki eftir nafni.";
    group_name: "Group name", "Heiti hópsins";
    create_group: "Create group", "Stofna hóp";
    searching: "Searching…", "Leita…";
    add_people: "Add people", "Bæta við fólki";
    add: "Add", "Bæta við";
    added: "Already here", "Þegar í hópnum";

    // Details
    members: "Members", "Meðlimir";
    admin: "Admin", "Stjórnandi";
    invited: "Invited", "Boð sent";
    checked: "Identity checked", "Auðkenni staðfest";
    unchecked: "Identity not checked", "Auðkenni óstaðfest";
    changed: "Identity has changed", "Auðkenni hefur breyst";
    changed_help: "They started over on a new device, or somebody is pretending to be them. Ask them another way before you trust this.", "Annaðhvort byrjaði viðkomandi upp á nýtt eða einhver annar villir á sér heimildir. Spurðu eftir öðrum leiðum áður en þú treystir þessu.";
    accept_change: "I know about this", "Ég veit af þessu";
    check: "Check", "Staðfesta";
    remove: "Remove from group", "Fjarlægja úr hópnum";
    remove_ask: "Remove from the group?", "Fjarlægja úr hópnum?";
    remove_yes: "Remove", "Fjarlægja";
    remove_help: "New messages can no longer be read by this person.", "Viðkomandi getur ekki lengur lesið ný skilaboð.";
    rename: "Rename", "Breyta heiti";
    notifications: "Notifications", "Tilkynningar";
    leave: "Leave chat", "Yfirgefa samtal";
    leave_ask: "Leave this chat?", "Yfirgefa þetta samtal?";
    leave_help: "You need a new invitation to come back.", "Þú þarft nýtt boð til að koma aftur.";
    leave_yes: "Leave", "Yfirgefa";

    // Settings
    your_name: "Your name", "Nafnið þitt";
    change_picture: "Change picture", "Skipta um mynd";
    safety: "Safety", "Öryggi";
    this_device: "This device", "Þetta tæki";
    device_trusted: "Confirmed. Others can see that it is yours.", "Staðfest. Aðrir sjá að það er þitt.";
    device_unconfirmed: "Not confirmed yet. Others see a warning, and older messages stay locked. Compare with another device of yours, or enter your recovery key.", "Ekki staðfest enn. Aðrir sjá viðvörun og eldri skilaboð eru læst. Berðu það saman við annað tæki sem þú átt eða sláðu inn endurheimtarlykilinn.";
    device_unknown: "Finding out…", "Athuga…";
    check_device: "Compare with another device", "Bera saman við annað tæki";
    recovery_key: "Recovery key", "Endurheimtarlykill";
    backup_on: "You have a recovery key. It opens your messages on a new device.", "Þú átt endurheimtarlykil. Hann opnar skilaboðin þín í nýju tæki.";
    backup_off: "You have no recovery key. If you lose your devices, your messages are lost too.", "Þú átt engan endurheimtarlykil. Ef þú týnir tækjunum þínum glatast skilaboðin líka.";
    backup_unconfirmed: "Confirm this device first. After that you can make a recovery key.", "Staðfestu þetta tæki fyrst. Að því loknu geturðu búið til endurheimtarlykil.";
    backup_locked: "Enter your recovery key to read older messages on this device.", "Sláðu inn endurheimtarlykilinn til að lesa eldri skilaboð í þessu tæki.";
    make_key: "Make a recovery key", "Búa til endurheimtarlykil";
    make_new_key: "Make a new one", "Búa til nýjan";
    enter_key: "Enter recovery key", "Slá inn endurheimtarlykil";
    use_key: "Unlock", "Opna";
    other_backup: "Replace the old backup?", "Skipta út gamla afritinu?";
    other_backup_help: "Another of your devices keeps a backup that this one cannot open. If you still have that device, make the recovery key there instead. If you replace the backup, messages that are only in the old one are lost for good.", "Annað tæki sem þú átt geymir afrit sem þetta tæki getur ekki opnað. Ef þú átt það tæki enn skaltu frekar búa endurheimtarlykilinn til þar. Ef þú skiptir afritinu út glatast endanlega þau skilaboð sem eru aðeins í því gamla.";
    other_backup_yes: "Replace it", "Skipta því út";
    key_title: "Your recovery key", "Endurheimtarlykillinn þinn";
    key_help: "Write it down and keep it somewhere safe, away from this device. It is shown only this once, and nobody can make it again for you. If you copy it, paste it within two minutes.", "Skrifaðu hann niður og geymdu á öruggum stað, annars staðar en í þessu tæki. Hann er aðeins sýndur í þetta eina skipti og enginn getur búið hann til aftur fyrir þig. Ef þú afritar hann skaltu líma hann innan tveggja mínútna.";
    key_written: "I have written it down", "Ég hef skrifað hann niður";
    devices: "Where you are signed in", "Þar sem þú ert skráð(ur) inn";
    device_not_confirmed: "Not confirmed", "Ekki staðfest";
    last_used: "Last used", "Síðast notað";
    device_remove: "Remove", "Fjarlægja";
    device_remove_ask: "Remove this device?", "Fjarlægja þetta tæki?";
    device_remove_help: "It is signed out, and Spjallapp’s messages and keys on it are erased the next time it is online. Do this if you have lost it, or do not know it.", "Tækið verður skráð út og skilaboðum og lyklum Spjallapps í því eytt næst þegar það tengist netinu. Gerðu þetta ef þú hefur týnt því eða kannast ekki við það.";
    start_over: "I have neither", "Ég á hvorugt";
    start_over_ask: "Start over?", "Byrja upp á nýtt?";
    start_over_help: "Only if you have lost every other device and your recovery key. Your older messages stay locked for good, and the people you chat with are warned that you may be somebody else.", "Aðeins ef þú hefur týnt öllum öðrum tækjum og endurheimtarlyklinum. Eldri skilaboð verða læst fyrir fullt og allt og fólkið sem þú spjallar við fær viðvörun um að þú gætir verið einhver annar.";
    start_over_yes: "Start over", "Byrja upp á nýtt";
    change_password: "Change password", "Skipta um lykilorð";
    password_now: "Password now", "Núverandi lykilorð";
    password_new: "New password", "Nýtt lykilorð";
    password_needed: "Your password", "Lykilorðið þitt";
    sign_out: "Sign out", "Skrá mig út";
    sign_out_ask: "Sign out of this device?", "Skrá þig út úr þessu tæki?";
    sign_out_safe: "Spjallapp’s messages and keys are removed from this device. You need your recovery key to read these messages again.", "Skilaboðum og lyklum Spjallapps í þessu tæki verður eytt. Þú þarft endurheimtarlykilinn til að lesa skilaboðin aftur.";
    sign_out_lost: "You have no recovery key, so your messages will be lost for good. Make one first.", "Þú átt engan endurheimtarlykil og skilaboðin glatast því endanlega. Búðu til lykil fyrst.";
    sign_out_locked: "This device has not used your recovery key. Without that key your older messages cannot be read again.", "Þetta tæki hefur ekki notað endurheimtarlykilinn. Án hans verður ekki hægt að lesa eldri skilaboð aftur.";
    sign_out_unsure: "It is not known whether your messages are kept anywhere else. They may be lost for good.", "Ekki er vitað hvort skilaboðin þín séu geymd annars staðar. Þau gætu glatast endanlega.";
    sign_out_drafts: "What you have begun to write and not sent goes too.", "Það sem þú hefur byrjað að skrifa en ekki sent hverfur líka.";
    sign_out_waiting: "Signing out …", "Skrái þig út …";
    sign_out_behind: "Some messages have not been sent or are not in the backup yet. They are lost if you sign out now.", "Sum skilaboð hafa ekki verið send eða eru ekki enn í afritinu. Þau glatast ef þú skráir þig út núna.";
    sign_out_anyway: "Sign out anyway", "Skrá mig samt út";

    // Checking
    check_own: "Compare your devices", "Bera saman tækin þín";
    check_person: "Check identity", "Staðfesta auðkenni";
    check_asked: "Both of you will see seven pictures. Compare them on a call or face to face.", "Þið sjáið sjö myndir hvort um sig. Berið þær saman í símtali eða augliti til auglitis.";
    check_asked_own: "Both devices will show seven pictures for you to compare.", "Bæði tækin sýna sjö myndir sem þú berð saman.";
    check_start: "Start", "Byrja";
    check_waiting: "Waiting for the other side…", "Bíð eftir hinum aðilanum…";
    check_waiting_own: "Waiting. Accept it on your other device.", "Bíð. Samþykktu á hinu tækinu.";
    check_compare: "Does the other person see the same pictures, in the same order?", "Sér hinn aðilinn sömu myndir í sömu röð?";
    check_compare_own: "Does your other device show the same pictures, in the same order?", "Sýnir hitt tækið sömu myndir í sömu röð?";
    check_same: "They are the same", "Þær eru eins";
    check_not_same: "They are not", "Þær eru ekki eins";
    check_done: "Checked. You are talking to the right person and to nobody else.", "Staðfest. Þú ert að tala við réttan aðila og engan annan.";
    check_done_own: "Checked. This device is yours, and others can see that.", "Staðfest. Þetta tæki er þitt og aðrir sjá það.";
    check_stopped: "The check was stopped", "Staðfesting var stöðvuð";

    // Calls
    join: "Join", "Taka þátt";
    answer: "Answer", "Svara";
    hang_up: "Decline", "Hafna";
    ringing: "Incoming call", "Símtal til þín";
    ringing_video: "Incoming video call", "Myndsímtal til þín";
    voice_call: "Voice call", "Símtal";
    video_call: "Video call", "Myndsímtal";
    mute: "Turn microphone off", "Slökkva á hljóðnema";
    unmute: "Turn microphone on", "Kveikja á hljóðnema";
    microphone_off: "Microphone is off", "Slökkt á hljóðnema";
    camera_on: "Turn camera on", "Kveikja á myndavél";
    camera_off: "Turn camera off", "Slökkva á myndavél";
    camera_turn: "Switch camera", "Skipta um myndavél";
    loud_on: "Turn loudspeaker on", "Kveikja á hátalara";
    loud_off: "Turn loudspeaker off", "Slökkva á hátalara";
    share: "Share screen", "Deila skjá";
    share_stop: "Stop sharing", "Hætta að deila skjá";
    end_call: "Leave call", "Leggja á";
    waiting_key: "Waiting for the key…", "Bíð eftir lyklinum…";
    untrusted_device: "Device not confirmed", "Óstaðfest tæki";
    screen: "Screen", "Skjár";
    alone: "Nobody else is here yet", "Enginn annar er kominn";
    bigger: "Fill the window", "Stækka símtalið";
    smaller: "Show the chat", "Sýna samtalið";
    full: "Full screen", "Fylla skjáinn";
    full_end: "Leave full screen", "Hætta að fylla skjáinn";
    show_controls: "Show the controls", "Sýna hnappana";
    own_window: "Open in its own window", "Opna í eigin glugga";
    in_own_window: "In its own window", "Í eigin glugga";
    take_in: "Bring back", "Sækja aftur";
    to_call: "Back to the call", "Aftur í símtalið";

    // What calls use
    call_devices: "Sound and camera", "Hljóð og myndavél";
    microphone: "Microphone", "Hljóðnemi";
    speaker: "Speaker", "Hátalari";
    camera: "Camera", "Myndavél";
    system_device: "Same as the system", "Sama og kerfið notar";
    unplugged: "not connected", "ekki tengt";

    // Calls by link
    call_link: "Call with a link", "Símtal með hlekk";
    call_link_help: "Anyone who has the link can join, in Spjallapp or in a browser, without an account.", "Allir sem hafa hlekkinn geta verið með, í Spjallappi eða í vafra, án aðgangs.";
    make_link: "Make a link", "Búa til hlekk";
    making_link: "Making a link…", "Bý til hlekk…";
    copy_link: "Copy link", "Afrita hlekk";
    join_own: "Go into the call", "Fara í símtalið";
    welcome: "Welcome to Spjallapp", "Velkomin í Spjallapp";
    welcome_help: "Allow what you want to use. You can skip this and change it later in the settings.", "Leyfðu það sem þú vilt nota. Þú getur sleppt þessu og breytt því síðar í stillingum.";
    all_allowed: "Everything is ready.", "Allt er tilbúið.";
    permissions: "Permissions", "Heimildir";
    check_updates: "Check for updates", "Leita að uppfærslum";
    need_microphone: "So that others hear you in calls.", "Svo að aðrir heyri í þér í símtölum.";
    need_camera: "So that others see you in calls.", "Svo að aðrir sjái þig í símtölum.";
    need_notices: "So that you know of new messages and calls.", "Svo að þú vitir af nýjum skilaboðum og símtölum.";
    screen_sharing: "Screen sharing", "Skjádeiling";
    need_screen: "You choose a screen, a window or an app each time.", "Þú velur skjá, glugga eða forrit í hvert skipti.";
    allow: "Allow", "Leyfa";
    allowed: "Allowed", "Leyft";
    not_allowed: "Turned off in the system’s settings.", "Slökkt í stillingum kerfisins.";
    open_settings: "Open settings", "Opna stillingar";
    go_on: "Continue", "Halda áfram";
    paste_link: "Paste a link", "Límdu inn hlekk";
    not_a_link: "This is not a whole call link.", "Þetta er ekki heill símtalshlekkur.";
    end_links: "End all my links", "Loka öllum mínum hlekkjum";
    end_links_help: "Calls that are on with them end too.", "Símtöl sem eru í gangi með þeim enda líka.";
    join_ask: "Join the call?", "Fara í símtalið?";
    join_help: "Your microphone will be on. Anyone who has the link can be in the call, and nobody has checked their names.", "Kveikt verður á hljóðnemanum. Allir sem hafa hlekkinn geta verið í símtalinu og enginn hefur staðfest nöfnin þeirra.";
    link_open: "Anyone with the link can join. Names are not checked.", "Allir með hlekkinn geta verið með. Nöfn eru óstaðfest.";
}

impl Words {
    fn pick(&self, en: String, is: String) -> String {
        match self.lang {
            Lang::En => en,
            Lang::Is => is,
        }
    }

    pub fn date(&self, weekday: usize, day: u32, month: u32, year: Option<i32>) -> String {
        let (weekday, month) = (self.weekdays[weekday], self.months[month as usize - 1]);
        let year = year.map(|y| format!(" {y}")).unwrap_or_default();
        self.pick(
            format!("{weekday} {day} {month}{year}"),
            format!("{weekday} {day}. {month}{year}"),
        )
    }

    pub fn short_date(&self, day: u32, month: u32, year: i32) -> String {
        self.pick(format!("{day}/{month}/{:02}", year % 100), format!("{day}.{month}.{year}"))
    }

    pub fn members(&self, n: usize) -> String {
        self.pick(
            if n == 1 { "1 member".into() } else { format!("{n} members") },
            if one(n) { format!("{n} meðlimur") } else { format!("{n} meðlimir") },
        )
    }

    /// For a screen reader: the badge itself is only a number.
    pub fn unread(&self, n: u32) -> String {
        self.pick(format!("{n} unread"), format!("{n} ólesin skilaboð"))
    }

    pub fn typing(&self, who: &[Arc<str>]) -> String {
        match who {
            [] => String::new(),
            [a] => self.pick(format!("{a} is typing…"), format!("{a} er að skrifa…")),
            [a, b] => {
                self.pick(format!("{a} and {b} are typing…"), format!("{a} og {b} eru að skrifa…"))
            }
            _ => self.pick("Several people are typing…".into(), "Nokkrir eru að skrifa…".into()),
        }
    }

    /// "Anna, Bjorn and Dora".
    pub fn list(&self, names: &[Arc<str>]) -> String {
        match names {
            [] => String::new(),
            [one] => one.to_string(),
            [first @ .., last] => format!("{} {} {last}", first.join(", "), self.and()),
        }
    }

    fn and(&self) -> &'static str {
        match self.lang {
            Lang::En => "and",
            Lang::Is => "og",
        }
    }

    pub fn seen(&self, names: &[Arc<str>]) -> String {
        let who = self.list(names);
        let have = if names.len() == 1 { "hefur" } else { "hafa" };
        self.pick(format!("Seen by {who}"), format!("{who} {have} séð þetta"))
    }

    pub fn invites_you(&self, who: Option<&str>) -> String {
        match who {
            Some(who) => self.pick(format!("{who} invites you"), format!("{who} býður þér")),
            None => self.pick("You are invited".into(), "Þér er boðið".into()),
        }
    }

    pub fn reacted(&self, key: &str, names: &[Arc<str>]) -> String {
        format!("{key} {}", self.list(names))
    }

    pub fn in_call(&self, names: &[Arc<str>]) -> String {
        let who = self.list(names);
        let are = if names.len() == 1 { "er" } else { "eru" };
        let is = if names.len() == 1 { "is" } else { "are" };
        self.pick(format!("{who} {is} in a call"), format!("{who} {are} í símtali"))
    }

    pub fn link_until(&self, when: &str) -> String {
        self.pick(format!("Works until {when}"), format!("Gildir til {when}"))
    }

    pub fn call_on(&self, server: &str) -> String {
        self.pick(format!("On {server}"), format!("Á {server}"))
    }

    pub fn bytes(&self, bytes: u64) -> String {
        const UNITS: [&str; 4] = ["B", "kB", "MB", "GB"];
        let (mut n, mut unit) = (bytes as f64, 0);
        while n >= 999.5 && unit < UNITS.len() - 1 {
            n /= 1000.0;
            unit += 1;
        }
        let digits = if unit > 0 && n < 9.95 { 1 } else { 0 };
        let number = format!("{n:.digits$}");
        self.pick(number.clone(), number.replace('.', ",")) + " " + UNITS[unit]
    }
}

/// Icelandic counts 1, 21, 31 and so on as one, but not 11.
fn one(n: usize) -> bool {
    n % 10 == 1 && n % 100 != 11
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_language_we_speak_wins() {
        let pick = |tags: &[&str]| {
            Lang::from_system(&tags.iter().map(|t| t.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(pick(&["is-IS", "en-US"]), Lang::Is);
        assert_eq!(pick(&["de-DE", "is"]), Lang::Is);
        assert_eq!(pick(&["en-GB", "is-IS"]), Lang::En);
        assert_eq!(pick(&["de-DE"]), Lang::En);
        assert_eq!(pick(&[]), Lang::En);
    }

    #[test]
    fn numbers_and_names_read_right() {
        let (en, is) = (Lang::En.words(), Lang::Is.words());
        assert_eq!(en.members(1), "1 member");
        assert_eq!(is.members(21), "21 meðlimur");
        assert_eq!(is.members(11), "11 meðlimir");
        assert_eq!(is.list(&["Anna".into(), "Bjorn".into(), "Dora".into()]), "Anna, Bjorn og Dora");
        assert_eq!(en.bytes(2_400_000), "2.4 MB");
        assert_eq!(is.bytes(2_400_000), "2,4 MB");
        assert_eq!(en.bytes(48_200), "48 kB");
        assert_eq!(en.bytes(12), "12 B");
    }
}
