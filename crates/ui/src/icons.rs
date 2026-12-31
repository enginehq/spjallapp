//! Line icons, all on a 20-point square with a 1.5-point line, so that they sit together.

use rune::Icon;

macro_rules! icons {
    ($($name:ident $id:literal $body:literal;)*) => { $(
        pub static $name: Icon = Icon { name: concat!("spjallapp-", $id), view: 20.0, body: $body };
    )* };
}

icons! {
    BACK "back" r#"<path d="M12 4.5L6.5 10L12 15.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#;
    FORWARD "forward" r#"<path d="M8 4.5L13.5 10L8 15.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#;
    SIDEBAR "sidebar" r#"<rect x="3.5" y="4.5" width="13" height="11" rx="2" stroke="currentColor" stroke-width="1.5"/><path d="M8 4.5V15.5" stroke="currentColor" stroke-width="1.5"/>"#;
    CLOSE "close" r#"<path d="M5.5 5.5L14.5 14.5M14.5 5.5L5.5 14.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    PLUS "plus" r#"<path d="M10 4.5V15.5M4.5 10H15.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    MINUS "minus" r#"<path d="M4.5 10H15.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    SEARCH "search" r#"<circle cx="9" cy="9" r="5" stroke="currentColor" stroke-width="1.5"/><path d="M12.8 12.8L16 16" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    PEN "pen" r#"<path d="M4.5 15.5L5.2 12.3L13 4.5L15.5 7L7.7 14.8L4.5 15.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    COMPOSE "compose" r#"<path d="M9.5 4.5H6A1.5 1.5 0 0 0 4.5 6V14A1.5 1.5 0 0 0 6 15.5H14A1.5 1.5 0 0 0 15.5 14V10.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="M8.5 11.5L9 9.2L14.2 4L16 5.8L10.8 11L8.5 11.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    PHONE "phone" r#"<path d="M7.4 4.2L8.7 7.3L7.2 8.6C7.9 10.4 9.6 12.1 11.4 12.8L12.7 11.3L15.8 12.6V14.6C15.8 15.3 15.2 15.9 14.5 15.8C9 15.3 4.7 11 4.2 5.5C4.1 4.8 4.7 4.2 5.4 4.2H7.4Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    HANG_UP "hang-up" r#"<path d="M3.5 11.6C3.5 8.9 6.4 7.2 10 7.2C13.6 7.2 16.5 8.9 16.5 11.6V12.4C16.5 12.9 16 13.2 15.6 13.1L13.2 12.5C12.9 12.4 12.6 12.1 12.6 11.7V10.3C11 9.8 9 9.8 7.4 10.3V11.7C7.4 12.1 7.1 12.4 6.8 12.5L4.4 13.1C4 13.2 3.5 12.9 3.5 12.4V11.6Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    INFO "info" r#"<circle cx="10" cy="10" r="6.2" stroke="currentColor" stroke-width="1.5"/><path d="M10 9.4V13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><circle cx="10" cy="7.1" r="0.9" fill="currentColor"/>"#;
    REPLY "reply" r#"<path d="M8 5L4 9L8 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="M4.5 9H11.5A4 4 0 0 1 15.5 13V15" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    SMILE "smile" r#"<circle cx="10" cy="10" r="6.2" stroke="currentColor" stroke-width="1.5"/><path d="M7.3 11.6C7.9 12.6 8.9 13.1 10 13.1C11.1 13.1 12.1 12.6 12.7 11.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><circle cx="7.9" cy="8.3" r="0.95" fill="currentColor"/><circle cx="12.1" cy="8.3" r="0.95" fill="currentColor"/>"#;
    MORE "more" r#"<circle cx="5.2" cy="10" r="1.3" fill="currentColor"/><circle cx="10" cy="10" r="1.3" fill="currentColor"/><circle cx="14.8" cy="10" r="1.3" fill="currentColor"/>"#;
    BIN "bin" r#"<path d="M4.5 6H15.5M8 6V4.5H12V6M6 6L6.6 15.5H13.4L14 6M8.7 8.7V12.8M11.3 8.7V12.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    COPY "copy" r#"<rect x="7.5" y="7.5" width="8" height="8" rx="1.5" stroke="currentColor" stroke-width="1.5"/><path d="M12.5 5V4.8A1.3 1.3 0 0 0 11.2 3.5H5.8A1.3 1.3 0 0 0 4.5 4.8V11.2A1.3 1.3 0 0 0 5.8 12.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    SAVE "save" r#"<path d="M10 4V12M6.8 9L10 12.2L13.2 9M4.5 15.5H15.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    CLIP "clip" r#"<path d="M14.8 9.2L9.6 14.4A3.1 3.1 0 0 1 5.2 10L11 4.2A2.1 2.1 0 0 1 14 7.2L8.4 12.8A1 1 0 0 1 7 11.4L11.8 6.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    SEND "send" r#"<path d="M10 15.5V4.8M5.5 9.2L10 4.7L14.5 9.2" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#;
    DOWN "down" r#"<path d="M10 4.5V15.2M5.5 10.8L10 15.3L14.5 10.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#;
    MIC "mic" r#"<rect x="7.7" y="3.5" width="4.6" height="8" rx="2.3" stroke="currentColor" stroke-width="1.5"/><path d="M5 9.5A5 5 0 0 0 15 9.5M10 14.5V16.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    MIC_OFF "mic-off" r#"<path d="M7.7 7.7V9.2A2.3 2.3 0 0 0 11.2 11.2M12.3 9V5.8A2.3 2.3 0 0 0 7.9 4.9M5 9.5A5 5 0 0 0 12.8 13.6M14.6 11.4A5 5 0 0 0 15 9.5M10 14.5V16.5M4 4L16 16" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    CAMERA "camera" r#"<rect x="3.5" y="6" width="9" height="8" rx="1.8" stroke="currentColor" stroke-width="1.5"/><path d="M12.5 9L16.5 6.8V13.2L12.5 11" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    CAMERA_TURN "camera-turn" r#"<path d="M4.4 9.2A5.7 5.7 0 0 1 14.8 6.9M15.6 10.8A5.7 5.7 0 0 1 5.2 13.1" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><path d="M15.2 3.7V7.2H11.7M4.8 16.3V12.8H8.3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    LOUD "loud" r#"<path d="M3.8 8H6.4L10 5V15L6.4 12H3.8V8Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M12.6 7.7A3.2 3.2 0 0 1 12.6 12.3M14.5 5.6A6.2 6.2 0 0 1 14.5 14.4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    CAMERA_OFF "camera-off" r#"<path d="M9 6H10.7A1.8 1.8 0 0 1 12.5 7.8V9L16.5 6.8V13.2L14 11.8M12.4 12.6A1.8 1.8 0 0 1 10.7 14H5.3A1.8 1.8 0 0 1 3.5 12.2V7.8A1.8 1.8 0 0 1 5.3 6M4 4L16 16" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    SCREEN "screen" r#"<rect x="3.5" y="4.5" width="13" height="8.8" rx="1.5" stroke="currentColor" stroke-width="1.5"/><path d="M7.5 16H12.5M10 11V7.2M8.2 8.8L10 7L11.8 8.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    LOCK "lock" r#"<rect x="5" y="9" width="10" height="7" rx="1.6" stroke="currentColor" stroke-width="1.5"/><path d="M7 9V6.8A3 3 0 0 1 13 6.8V9" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    LOCK_OPEN "lock-open" r#"<rect x="5" y="9" width="10" height="7" rx="1.6" stroke="currentColor" stroke-width="1.5"/><path d="M7 9V6.8A3 3 0 0 1 12.6 5.3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    SHIELD "shield" r#"<path d="M10 3.6L15.5 5.6V9.6C15.5 13 13.3 15.4 10 16.5C6.7 15.4 4.5 13 4.5 9.6V5.6L10 3.6Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    SHIELD_CHECK "shield-check" r#"<path d="M10 3.6L15.5 5.6V9.6C15.5 13 13.3 15.4 10 16.5C6.7 15.4 4.5 13 4.5 9.6V5.6L10 3.6Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M7.6 10L9.3 11.7L12.5 8.3" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    WARNING "warning" r#"<path d="M10 4L16.5 15.5H3.5L10 4Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M10 8.6V11.4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><circle cx="10" cy="13.4" r="0.85" fill="currentColor"/>"#;
    PERSON "person" r#"<circle cx="10" cy="7.2" r="2.9" stroke="currentColor" stroke-width="1.5"/><path d="M4.6 15.8C5 13.2 7.2 11.9 10 11.9C12.8 11.9 15 13.2 15.4 15.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    DEVICES "devices" r#"<path d="M9.5 13.5H4.8A1.3 1.3 0 0 1 3.5 12.2V5.8A1.3 1.3 0 0 1 4.8 4.5H13.7A1.3 1.3 0 0 1 15 5.8V6.3M6.5 16H9.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><rect x="11.7" y="8.2" width="4.8" height="7.8" rx="1.2" stroke="currentColor" stroke-width="1.5"/>"#;
    MOON "moon" r#"<path d="M15.6 11.7A6.2 6.2 0 1 1 8.3 4.4A5 5 0 0 0 15.6 11.7Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    BELL "bell" r#"<path d="M10 4.1A3.7 3.7 0 0 0 6.3 7.8C6.2 10.6 5.6 11.8 4.7 13.2H15.3C14.4 11.8 13.8 10.6 13.7 7.8A3.7 3.7 0 0 0 10 4.1ZM8.6 15.6C9.4 16.3 10.6 16.3 11.4 15.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    BELL_OFF "bell-off" r#"<path d="M6.3 7.6C6.1 10.6 5.6 11.8 4.7 13.2H13.2M14.6 11.6C14 10.4 13.8 9 13.7 7.8A3.7 3.7 0 0 0 8 4.8M8.6 15.6C9.4 16.3 10.6 16.3 11.4 15.6M4 4L16 16" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    CHECK "check" r#"<path d="M4.8 10.4L8.3 13.9L15.2 6.3" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#;
    TICK "tick" r#"<path d="M7.6 10.7L11.4 14.5L18.7 5.7" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#;
    TICKS "ticks" r#"<path d="M1.2 10.7L5 14.5L12.3 5.7M10.2 13.3L11.4 14.5L18.7 5.7" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>"#;
    FILE "file" r#"<path d="M6 3.5H11.5L15 7V15A1.5 1.5 0 0 1 13.5 16.5H6.5A1.5 1.5 0 0 1 5 15V4.5A1 1 0 0 1 6 3.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M11.3 3.8V7.2H14.7" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    PLAY "play" r#"<path d="M7 5.2L14.8 10L7 14.8V5.2Z" fill="currentColor" stroke="currentColor" stroke-width="1.4" stroke-linejoin="round"/>"#;
    SETTINGS "settings" r#"<path d="M4 6.5H9.2M13.8 6.5H16M4 13.5H6.2M10.8 13.5H16" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/><circle cx="11.5" cy="6.5" r="2.1" stroke="currentColor" stroke-width="1.5"/><circle cx="8.5" cy="13.5" r="2.1" stroke="currentColor" stroke-width="1.5"/>"#;
    LINK "link" r#"<path d="M8.6 11.4A2.9 2.9 0 0 0 12.7 11.4L15.3 8.8A2.9 2.9 0 0 0 11.2 4.7L10 5.9M11.4 8.6A2.9 2.9 0 0 0 7.3 8.6L4.7 11.2A2.9 2.9 0 0 0 8.8 15.3L10 14.1" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    LEAVE "leave" r#"<path d="M8.5 4H6A1.5 1.5 0 0 0 4.5 5.5V14.5A1.5 1.5 0 0 0 6 16H8.5M8.5 10H16M13 7L16 10L13 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    PAUSE "pause" r#"<path d="M7.2 5V15M12.8 5V15" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"/>"#;
    PIN "pin" r#"<path d="M7.6 3.8H12.4L11.8 8.6L14.4 11.4V12.6H5.6V11.4L8.2 8.6L7.6 3.8Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><path d="M10 12.8V16.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    STAR "star" r#"<path d="M10 3.8L11.9 7.9L16.3 8.4L13 11.4L13.9 15.8L10 13.6L6.1 15.8L7 11.4L3.7 8.4L8.1 7.9L10 3.8Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    STARRED "starred" r#"<path d="M10 3.8L11.9 7.9L16.3 8.4L13 11.4L13.9 15.8L10 13.6L6.1 15.8L7 11.4L3.7 8.4L8.1 7.9L10 3.8Z" fill="currentColor" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    ARCHIVE "archive" r#"<rect x="3.8" y="4.5" width="12.4" height="3.4" rx="1" stroke="currentColor" stroke-width="1.5"/><path d="M5 8V14.2A1.3 1.3 0 0 0 6.3 15.5H13.7A1.3 1.3 0 0 0 15 14.2V8M8.2 10.8H11.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    PASS_ON "pass-on" r#"<path d="M12 5L16 9L12 13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/><path d="M15.5 9H8.5A4 4 0 0 0 4.5 13V15" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>"#;
    CALL_IN "call-in" r#"<path d="M15 5L5.5 14.5M5.5 7.5V14.5H12.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#;
    CALL_OUT "call-out" r#"<path d="M5 15L14.5 5.5M7.5 5.5H14.5V12.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>"#;
    BLOCK "block" r#"<circle cx="10" cy="10" r="6.2" stroke="currentColor" stroke-width="1.5"/><path d="M5.8 5.8L14.2 14.2" stroke="currentColor" stroke-width="1.5"/>"#;
    FLAG "flag" r#"<path d="M5.5 16.5V4.5H14.5L12.5 7.8L14.5 11H5.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    CHAT "chat" r#"<path d="M10 4.5C6.4 4.5 3.8 6.7 3.8 9.6C3.8 11.2 4.6 12.6 5.9 13.5C5.9 14.4 5.5 15.2 4.8 15.8C6.3 15.8 7.6 15.3 8.5 14.6C9 14.7 9.5 14.7 10 14.7C13.6 14.7 16.2 12.5 16.2 9.6C16.2 6.7 13.6 4.5 10 4.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/>"#;
    PHOTO "photo" r#"<path d="M7.6 5.2L6.6 6.8H4.8A1.3 1.3 0 0 0 3.5 8.1V14.2A1.3 1.3 0 0 0 4.8 15.5H15.2A1.3 1.3 0 0 0 16.5 14.2V8.1A1.3 1.3 0 0 0 15.2 6.8H13.4L12.4 5.2H7.6Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/><circle cx="10" cy="11" r="2.4" stroke="currentColor" stroke-width="1.5"/>"#;
    PICTURE "picture" r#"<rect x="3.5" y="4.5" width="13" height="11" rx="1.8" stroke="currentColor" stroke-width="1.5"/><circle cx="7.4" cy="8.2" r="1.2" stroke="currentColor" stroke-width="1.3"/><path d="M4 14L8.3 10.8L10.6 12.6L13.2 9.8L16.2 12.6" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    BIGGER "bigger" r#"<path d="M11.5 4.5H15.5V8.5M8.5 15.5H4.5V11.5M15 5L11.4 8.6M5 15L8.6 11.4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    OWN_WINDOW "own-window" r#"<path d="M9 4.5H5.5A1.5 1.5 0 0 0 4 6V14.5A1.5 1.5 0 0 0 5.5 16H14A1.5 1.5 0 0 0 15.5 14.5V11M12 4.2H15.8V8M15.4 4.6L9.8 10.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    FULL "full" r#"<path d="M4.2 8V4.2H8M12 4.2H15.8V8M15.8 12V15.8H12M8 15.8H4.2V12" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    FULL_END "full-end" r#"<path d="M8 4.2V8H4.2M15.8 8H12V4.2M12 15.8V12H15.8M4.2 12H8V15.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
    SMALLER "smaller" r#"<path d="M15.5 8.5H11.5V4.5M4.5 11.5H8.5V15.5M11.8 8.2L15.5 4.5M8.2 11.8L4.5 15.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/>"#;
}
