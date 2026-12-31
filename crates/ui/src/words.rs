//! Every word a person reads, so that none are scattered over the views.

use std::sync::Arc;

use spjallapp_model::{Album, Body};

macro_rules! words {
    ($($name:ident: $word:literal;)*) => {
        pub struct Words {
            pub weekdays: [&'static str; 7],
            pub weekdays_short: [&'static str; 7],
            pub months: [&'static str; 12],
            $(pub $name: &'static str,)*
        }

        pub static WORDS: Words = Words {
            weekdays: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
            weekdays_short: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
            months: [
                "January", "February", "March", "April", "May", "June", "July", "August",
                "September", "October", "November", "December",
            ],
            $($name: $word,)*
        };
    };
}

words! {
    today: "Today";
    yesterday: "Yesterday";

    // Anywhere
    cancel: "Cancel";
    clear: "Clear";
    close: "Close";
    done: "Done";
    save: "Save";
    delete: "Delete";
    again: "Try again";
    back: "Back";
    copy: "Copy";
    you: "You";

    // Signing in
    tagline: "Encrypted chats and calls";
    sign_in: "Sign in";
    create_account: "Create account";
    server: "Server";
    user_name: "Username";
    password: "Password";
    show_password: "Show password";
    hide_password: "Hide password";
    invite_code: "Invite code";
    invite_code_help: "You get it from whoever runs the server.";
    no_account_yet: "New here?";
    have_account: "Already have an account?";
    signing_in: "Signing in…";
    creating_account: "Creating your account…";
    starting: "Starting…";

    // The list
    chats: "Chats";
    find_chat: "Search";
    new_chat: "New chat";
    show_sidebar: "Show sidebar";
    hide_sidebar: "Hide sidebar";
    sidebar_width: "Width of the sidebar";
    no_chats: "No chats yet";
    no_chats_help: "Start one with somebody you know.";
    nothing_found: "Nothing found";
    muted: "Notifications are off";
    invitation: "Invitation";
    accept: "Accept";
    decline: "Decline";
    in_call: "Call in progress";
    names_you: "Mentions you";
    settings: "Settings";
    pin_chat: "Pin";
    unpin: "Unpin";
    pinned: "Pinned";
    archive: "Archive";
    unarchive: "Unarchive";
    archived: "Archived";
    no_archived: "No archived chats";
    choose_chat: "Choose a chat to read it here.";

    // Connection
    connecting: "Connecting…";
    offline: "No connection. Trying again…";

    // A chat
    details: "Details";
    call: "Call";
    opening: "Opening…";
    encrypted: "End-to-end encrypted";
    encrypted_short: "Encrypted";
    encrypted_help: "Only the people in this chat can read it. The server cannot.";
    not_encrypted: "This chat is not encrypted. Whoever runs the server can read it.";
    beginning: "The chat begins here";
    load_older: "Load older messages";
    loading_older: "Loading older messages…";
    new: "New";
    to_newest: "To the newest message";
    messages: "Messages";
    edited: "edited";
    sending: "Sending…";
    not_sent: "Not sent";
    sent: "Sent";
    read: "Read";
    read_by_all: "Read by everybody";
    read_so_far: "Read this far";
    received: "Received";
    received_by_all: "Received by everybody";
    chat_gone_not_sent: "Not sent, in a chat that you are no longer in";
    change_not_sent: "Change not sent";
    let_be: "Discard";
    deleted: "Message deleted";
    file: "File";
    sound: "Voice message";
    video: "Video";
    picture: "Picture";
    previous: "Previous";
    next: "Next";
    play: "Play";
    pause: "Pause";
    play_at: "Position";
    loading: "Loading…";
    cannot_show: "This file cannot be shown here. Save it to open it in another app.";
    open_file: "Open";
    read_here: "Open documents in Spjallapp";
    read_here_help: "PDF, Word, Excel, web pages and text. When this is off, a press saves the file.";
    cannot_play: "This cannot be played here. Save it to open it in another app.";
    not_in_call: "Not during a call";
    zoom_in: "Zoom in";
    zoom_out: "Zoom out";
    zoom_fit: "Fit";

    // Writing
    write: "Write a message…";
    caption: "Add a caption…";
    send: "Send";
    attach: "Attach files";
    photo_library: "Photos";
    take_photo: "Camera";
    take_film: "Video";
    from_files: "Files";
    not_kept: "This could not be saved, so it stays as it was.";
    not_saved: "The file could not be saved.";
    no_dialog: "The window for choosing a file could not be opened.";
    no_photo: "The photo could not be read.";
    remove_file: "Remove";
    drop_here: "Drop to attach";
    pasted: "Pasted picture";
    emoji: "Emoji";
    replying: "Reply";
    editing: "Editing your message";

    // What can be done with a message
    reply: "Reply";
    react: "React";
    copy_text: "Copy text";
    edit: "Edit";
    save_as: "Save as…";
    more: "More";
    forward: "Forward";
    forward_to: "Forward to";
    forwarded: "Forwarded";
    star: "Star";
    starred_one: "Starred";
    unstar: "Remove star";
    starred: "Starred messages";
    no_starred: "No starred messages";
    no_starred_help: "Open the menu of a message and choose Star. Only you see it.";
    pin_message: "Pin for everybody";
    pinned_message: "Pinned message";
    delete_message: "Delete this message?";
    delete_message_help: "It disappears for everyone in the chat.";

    // New chats and people
    private_chat: "Private chat";
    group: "Group";
    find_people: "Name or @name:server";
    find_people_help: "Search for somebody by name.";
    group_name: "Group name";
    create_group: "Create group";
    searching: "Searching…";
    add_people: "Add people";
    add: "Add";
    added: "Already here";

    // Details
    members: "Members";
    admin: "Admin";
    invited: "Invited";
    checked: "Identity checked";
    unchecked: "Identity not checked";
    changed: "Identity has changed";
    changed_help: "They started over on a new device, or somebody is pretending to be them. Ask them another way before you trust this.";
    accept_change: "I know about this";
    check: "Check";
    remove: "Remove from group";
    remove_ask: "Remove from the group?";
    remove_yes: "Remove";
    remove_help: "New messages can no longer be read by this person.";
    rename: "Edit group";
    about: "Description";
    make_admin: "Make admin";
    no_admin: "Remove as admin";
    shared: "Photos, files and links";
    photos: "Photos";
    files: "Files";
    links: "Links";
    no_photos: "No photos or videos yet";
    no_files: "No files yet";
    no_links: "No links yet";
    older: "Look further back";
    show_in_chat: "Show in chat";
    notifications: "Notifications";
    on: "On";
    off: "Off";
    mute_no: "On";
    mute_hour: "Off for 1 hour";
    mute_day: "Off for 8 hours";
    mute_week: "Off for a week";
    mute_always: "Always off";
    leave: "Leave chat";
    leave_ask: "Leave this chat?";
    leave_help: "You need a new invitation to come back.";
    leave_yes: "Leave";

    // Blocking and reporting
    block: "Block";
    block_ask: "Block";
    block_help: "You no longer see what they write, and their calls do not ring. They are not told.";
    unblock: "Unblock";
    unblock_ask: "Unblock";
    unblock_help: "You see what they write again, and they can call you.";
    blocked: "Blocked people";
    blocked_here: "You have blocked this person.";
    nobody_blocked: "Nobody is blocked";
    report: "Report";
    report_this: "Report this message?";
    report_help: "This goes to whoever runs the server. They cannot read your messages, so say what happened.";
    report_message_help: "This message goes to whoever runs the server, who cannot read it otherwise.";
    report_why: "What is wrong?";
    reported: "Report sent";
    reported_help: "Whoever runs the server has it now.";

    // Settings
    message_words: "Show message text";
    message_words_help: "Turn it off and a notification only says who a message is from.";
    message_sound: "Sound";
    app_lock: "App lock";
    app_lock_help: "Open Spjallapp with your face, your finger or the code of this device.";
    app_lock_password: "Open Spjallapp with the password of this computer.";
    turn_on: "Turn on";
    computer_password: "Password of this computer";
    checking_password: "Checking…";
    not_that_password: "That is not the password";
    lock_after: "Lock after";
    lock_now: "Now";
    lock_minute: "1 min";
    lock_quarter: "15 min";
    lock_hour: "1 h";
    app_locked: "Spjallapp is locked";
    unlock: "Unlock";
    about_app: "About";
    version: "Version";
    privacy_policy: "Privacy policy";
    licences: "Licences";
    delete_account: "Delete account";
    delete_account_ask: "Delete your account?";
    delete_account_help: "Your account is closed for good, and Spjallapp’s messages and keys are removed from all your devices. Others keep the messages you have sent them.";
    account: "Account";
    privacy: "Privacy";
    my_devices: "Devices";
    calls: "Calls";
    theme: "Theme";
    theme_system: "System";
    theme_light: "Light";
    theme_dark: "Dark";
    dye: "Colour";
    ground: "Chat background";
    bilberry: "Bilberry";
    coral: "Coral";
    amber: "Amber";
    moss: "Moss";
    teal: "Teal";
    blue: "Blue";
    violet: "Violet";
    grey: "Grey";
    plain: "Plain";
    rose: "Rose";
    sand: "Sand";
    mint: "Mint";
    sky: "Sky";
    lilac: "Lilac";
    white: "White";
    black: "Black";
    preview_theirs: "See you at eight?";
    preview_mine: "Yes, see you there";
    show_read: "Show when messages are read";
    show_read_help: "Others see when you have read what they wrote, and you see when they have. Turn it off and neither is shown.";
    no_key: "No recovery key";
    not_confirmed: "Not confirmed";
    your_name: "Your name";
    change_picture: "Change picture";
    safety: "Safety";
    this_device: "This device";
    device_trusted: "Confirmed. Others can see that it is yours.";
    device_unconfirmed: "Not confirmed yet. Until it is, you cannot send messages, make calls or read older messages.";
    device_unknown: "Finding out…";
    confirm: "Confirm";
    confirm_device: "Confirm this device";
    confirm_first: "Confirm this device to send messages and make calls.";
    confirm_help: "Your account needs to know that this device is yours. Until then you cannot send messages, make calls or read older messages.";
    confirm_alone: "Your password confirms it, because you have no other device and no recovery key. Older messages stay locked for good, and people you chat with are told that your identity has changed.";
    by_key: "Enter recovery key";
    by_key_help: "Also opens your older messages";
    by_device: "Compare with another device";
    by_device_help: "Open Spjallapp there too. Both show the same pictures.";
    by_password: "Start over";
    by_password_help: "Only if you have nothing else. Older messages stay locked for good.";
    recovery_key: "Recovery key";
    backup_on: "You have a recovery key. It opens your messages on a new device.";
    backup_off: "You have no recovery key. If you lose your devices, your messages are lost too.";
    backup_unconfirmed: "Confirm this device first. After that you can make a recovery key.";
    backup_locked: "Enter your recovery key to read older messages on this device.";
    make_key: "Make a recovery key";
    make_new_key: "Make a new one";
    enter_key: "Enter recovery key";
    use_key: "Unlock";
    other_backup: "Replace the old backup?";
    other_backup_help: "Another of your devices keeps a backup that this one cannot open. If you still have that device, make the recovery key there instead. If you replace the backup, messages that are only in the old one are lost for good.";
    other_backup_yes: "Replace it";
    key_title: "Your recovery key";
    key_help: "Write it down and keep it somewhere safe, away from this device. It is shown only this once, and nobody can make it again for you. If you copy it, paste it within two minutes.";
    key_written: "I have written it down";
    devices: "Where you are signed in";
    device_not_confirmed: "Not confirmed";
    last_used: "Last used";
    device_remove: "Remove";
    device_remove_ask: "Remove this device?";
    device_remove_help: "It is signed out, and Spjallapp’s messages and keys on it are erased the next time it is online. Do this if you have lost it, or do not know it.";
    start_over_ask: "Start over?";
    start_over_help: "Only if you have lost every other device and your recovery key. Your older messages stay locked for good, and the people you chat with are warned that you may be somebody else.";
    start_over_yes: "Start over";
    change_password: "Change password";
    password_now: "Password now";
    password_new: "New password";
    password_needed: "Your password";
    sign_out: "Sign out";
    sign_out_ask: "Sign out of this device?";
    sign_out_safe: "Spjallapp’s messages and keys are removed from this device. You need your recovery key to read these messages again.";
    sign_out_lost: "You have no recovery key, so your messages will be lost for good. Make one first.";
    sign_out_locked: "This device has not used your recovery key. Without that key your older messages cannot be read again.";
    sign_out_unsure: "It is not known whether your messages are kept anywhere else. They may be lost for good.";
    sign_out_drafts: "What you have begun to write and not sent goes too.";
    sign_out_waiting: "Signing out …";
    sign_out_behind: "Some messages have not been sent or are not in the backup yet. They are lost if you sign out now.";
    sign_out_anyway: "Sign out anyway";

    // Checking
    check_own: "Compare your devices";
    check_person: "Check identity";
    check_asked: "Both of you will see seven pictures. Compare them on a call or face to face.";
    check_asked_own: "Both devices will show seven pictures for you to compare.";
    check_start: "Start";
    check_waiting: "Waiting for the other side…";
    check_waiting_own: "Waiting. Accept it on your other device.";
    check_compare: "Does the other person see the same pictures, in the same order?";
    check_compare_own: "Does your other device show the same pictures, in the same order?";
    check_same: "They are the same";
    check_not_same: "They are not";
    check_done: "Checked. You are talking to the right person and to nobody else.";
    check_done_own: "Checked. This device is yours, and others can see that.";
    check_stopped: "The check was stopped";

    // Calls
    join: "Join";
    answer: "Answer";
    hang_up: "Decline";
    ringing: "Incoming call";
    ringing_video: "Incoming video call";
    voice_call: "Voice call";
    video_call: "Video call";
    mute: "Turn microphone off";
    unmute: "Turn microphone on";
    microphone_off: "Microphone is off";
    camera_on: "Turn camera on";
    camera_off: "Turn camera off";
    camera_turn: "Switch camera";
    loud_on: "Turn loudspeaker on";
    loud_off: "Turn loudspeaker off";
    share: "Share screen";
    share_stop: "Stop sharing";
    end_call: "Leave call";
    waiting_key: "Waiting for the key…";
    untrusted_device: "Device not confirmed";
    screen: "Screen";
    alone: "Nobody else is here yet";
    bigger: "Fill the window";
    smaller: "Show the chat";
    full: "Full screen";
    full_end: "Leave full screen";
    show_controls: "Show the controls";
    own_window: "Open in its own window";
    in_own_window: "In its own window";
    take_in: "Bring back";
    to_call: "Back to the call";

    // The calls there were
    call_rings: "Ringing";
    call_out: "Outgoing call";
    call_in: "Incoming call";
    call_missed: "Missed call";
    call_declined: "Declined";
    call_unanswered: "No answer";
    call_again: "Call again";
    no_calls: "No calls yet";
    seconds: "sec";
    minutes: "min";
    hours: "h";

    // What calls use
    call_devices: "Sound and camera";
    microphone: "Microphone";
    speaker: "Speaker";
    camera: "Camera";
    system_device: "Same as the system";
    unplugged: "not connected";

    // Calls by link
    call_link: "Call with a link";
    call_link_help: "Anyone who has the link can join, in Spjallapp or in a browser, without an account.";
    make_link: "Make a link";
    making_link: "Making a link…";
    copy_link: "Copy link";
    join_own: "Go into the call";
    welcome: "Welcome to Spjallapp";
    welcome_help: "Allow what you want to use. You can skip this and change it later in the settings.";
    all_allowed: "Everything is ready.";
    permissions: "Permissions";
    check_updates: "Check for updates";
    newer: "New version";
    looking_for_newer: "Looking for a new version…";
    is_newest: "You have the newest version:";
    newer_comes: "Downloading…";
    newer_failed: "The new version did not arrive. Try again later.";
    newer_after_call: "You can update when the call is over.";
    update_now: "Update";
    later: "Later";
    need_microphone: "So that others hear you in calls.";
    need_camera: "So that others see you in calls.";
    need_notices: "So that you know of new messages and calls.";
    screen_sharing: "Screen sharing";
    need_screen: "You choose a screen, a window or an app each time.";
    while_closed: "While the app is closed";
    need_closed: "So that messages and calls come also then.";
    closed_help: "Messages and calls come also then. Android shows that Spjallapp runs.";
    allow: "Allow";
    allowed: "Allowed";
    not_allowed: "Turned off in the system’s settings.";
    open_settings: "Open settings";
    go_on: "Continue";
    paste_link: "Paste a link";
    not_a_link: "This is not a whole call link.";
    end_links: "End all my links";
    end_links_help: "Calls that are on with them end too.";
    join_ask: "Join the call?";
    join_help: "Your microphone will be on. Anyone who has the link can be in the call, and nobody has checked their names.";
    link_open: "Anyone with the link can join. Names are not checked.";
}

impl Words {
    pub fn date(&self, weekday: usize, day: u32, month: u32, year: Option<i32>) -> String {
        let (weekday, month) = (self.weekdays[weekday], self.months[month as usize - 1]);
        let year = year.map(|y| format!(" {y}")).unwrap_or_default();
        format!("{weekday} {day} {month}{year}")
    }

    pub fn short_date(&self, day: u32, month: u32, year: i32) -> String {
        format!("{day}/{month}/{:02}", year % 100)
    }

    pub fn locked(&self, n: usize) -> String {
        format!("{n} locked messages")
    }

    pub fn members(&self, n: usize) -> String {
        if n == 1 { "1 member".into() } else { format!("{n} members") }
    }

    /// For a screen reader: the badge itself is only a number.
    pub fn unread(&self, n: u32) -> String {
        format!("{n} unread")
    }

    pub fn missed(&self, n: u32) -> String {
        if n == 1 { "1 missed".into() } else { format!("{n} missed") }
    }

    pub fn off_until(&self, when: &str) -> String {
        format!("Off until {when}")
    }

    pub fn typing(&self, who: &[Arc<str>]) -> String {
        match who {
            [] => String::new(),
            [a] => format!("{a} is typing…"),
            [a, b] => format!("{a} and {b} are typing…"),
            _ => "Several people are typing…".into(),
        }
    }

    /// "Anna, Bjorn and Dora".
    pub fn list(&self, names: &[Arc<str>]) -> String {
        match names {
            [] => String::new(),
            [one] => one.to_string(),
            [first @ .., last] => format!("{} and {last}", first.join(", ")),
        }
    }

    pub fn read_by(&self, names: &[Arc<str>]) -> String {
        format!("Read by {}", self.list(names))
    }

    pub fn received_by(&self, names: &[Arc<str>]) -> String {
        format!("Received by {}", self.list(names))
    }

    pub fn invites_you(&self, who: Option<&str>) -> String {
        match who {
            Some(who) => format!("{who} invites you"),
            None => "You are invited".into(),
        }
    }

    pub fn reacted(&self, key: &str, names: &[Arc<str>]) -> String {
        format!("{key} {}", self.list(names))
    }

    pub fn in_call(&self, names: &[Arc<str>]) -> String {
        let who = self.list(names);
        let is = if names.len() == 1 { "is" } else { "are" };
        format!("{who} {is} in a call")
    }

    pub fn link_until(&self, when: &str) -> String {
        format!("Works until {when}")
    }

    pub fn call_on(&self, server: &str) -> String {
        format!("On {server}")
    }

    /// What an album is called when nothing was said with it.
    pub fn album(&self, album: &Album) -> String {
        let count = |of: fn(&Body) -> bool| album.all.iter().filter(|one| of(one)).count();
        let photos = count(|one| matches!(one, Body::Picture(_)));
        let videos = count(|one| matches!(one, Body::Video(_)));
        match (photos, videos, album.all.len()) {
            (1, 0, 1) => self.picture.into(),
            (0, 1, 1) => self.video.into(),
            (n, 0, all) if n == all => format!("{n} photos"),
            (0, n, all) if n == all => format!("{n} videos"),
            (n, m, all) if n + m == all => format!("{all} photos and videos"),
            (_, _, all) => format!("{all} files"),
        }
    }

    pub fn show_all(&self, all: usize) -> String {
        format!("Show all {all}")
    }

    /// Which picture of how many.
    pub fn of(&self, at: usize, all: usize) -> String {
        format!("{at} of {all}")
    }

    pub fn bytes(&self, bytes: u64) -> String {
        const UNITS: [&str; 4] = ["B", "kB", "MB", "GB"];
        let (mut n, mut unit) = (bytes as f64, 0);
        while n >= 999.5 && unit < UNITS.len() - 1 {
            n /= 1000.0;
            unit += 1;
        }
        let digits = if unit > 0 && n < 9.95 { 1 } else { 0 };
        format!("{n:.digits$} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_names_read_right() {
        let en = &WORDS;
        assert_eq!(en.members(1), "1 member");
        assert_eq!(
            en.list(&["Anna".into(), "Bjorn".into(), "Dora".into()]),
            "Anna, Bjorn and Dora"
        );
        assert_eq!(en.bytes(2_400_000), "2.4 MB");
        assert_eq!(en.bytes(48_200), "48 kB");
        assert_eq!(en.bytes(12), "12 B");
    }
}
