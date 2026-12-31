//! Videos and voice messages, played where they are. One at a time.

use std::sync::Arc;
use std::time::Duration;

use rune::media::{MediaStream, Player, PlayerState};
use rune::{Color, El, Key, KeyEvent, SurfaceFit, Tx, WakeKey, col, el, row};
use rune_kit::{ControlSize, Kit, Slider, Spinner, headless};
use spjallapp_model::{Ask, File, Media, MediaId};

use crate::icons;
use crate::style::Look;
use crate::time;
use crate::window::{Sheet, Window};

const PLAY: WakeKey = WakeKey::new(6);
/// How often it is drawn how far it has come, in seconds.
const LOOKS: f64 = 0.2;

pub struct Playing {
    pub media: MediaId,
    name: Arc<str>,
    pub video: bool,
    /// Nothing until it has been fetched.
    player: Option<Player>,
    /// Nobody can play it.
    spoilt: bool,
    drawn: f64,
}

impl Playing {
    fn on(&self) -> bool {
        self.player.as_ref().is_some_and(|player| player.is_playing())
    }

    fn time(&self) -> f64 {
        self.player.as_ref().map_or(0.0, Player::time).max(0.0)
    }

    fn length(&self) -> Option<f64> {
        self.player.as_ref()?.duration().filter(|long| *long > 0.0)
    }
}

/// How such a file is called on the web, and what its name ends with.
fn sort(name: &str, bytes: &[u8], video: bool) -> (&'static str, &'static str) {
    // Its first bytes know better than its name.
    match bytes {
        [_, _, _, _, b'f', b't', b'y', b'p', b'q', b't', ..] => return ("video/quicktime", "mov"),
        [_, _, _, _, b'f', b't', b'y', b'p', ..] => {
            return if video { ("video/mp4", "mp4") } else { ("audio/mp4", "m4a") };
        }
        [b'O', b'g', b'g', b'S', ..] => return ("audio/ogg", "ogg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'A', b'V', b'E', ..] => {
            return ("audio/wav", "wav");
        }
        [b'I', b'D', b'3', ..] => return ("audio/mpeg", "mp3"),
        [b'f', b'L', b'a', b'C', ..] => return ("audio/flac", "flac"),
        [0x1A, 0x45, 0xDF, 0xA3, ..] => return ("video/webm", "webm"),
        _ => {}
    }
    match name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "mov" => ("video/quicktime", "mov"),
        "webm" => ("video/webm", "webm"),
        "wav" => ("audio/wav", "wav"),
        "ogg" | "oga" | "opus" => ("audio/ogg", "ogg"),
        "aac" => ("audio/aac", "aac"),
        "flac" => ("audio/flac", "flac"),
        "mp3" => ("audio/mpeg", "mp3"),
        _ if video => ("video/mp4", "mp4"),
        _ => ("audio/mpeg", "mp3"),
    }
}

impl Window {
    /// Called when a video begins to be heard, and when it does not any more.
    pub fn on_sound(mut self, tell: impl Fn(bool) + 'static) -> Self {
        self.on_sound = Box::new(tell);
        self
    }

    /// Whether something may be heard now: not over a call, and not while the app is locked.
    pub(crate) fn may_play(&self) -> bool {
        !self.is_locked() && !self.calls.busy()
    }

    /// Plays it, or goes on with it, or stops it for now.
    pub(crate) fn play(&mut self, file: &File, video: bool) {
        if !self.may_play() {
            return;
        }
        // One that did not come is begun anew.
        let there = |playing: &Playing| playing.media == file.media && !self.is_spoilt(playing);
        if self.playing.as_ref().is_some_and(there) {
            return self.go_on();
        }
        self.stop_playing();
        self.playing = Some(Playing {
            media: file.media.clone(),
            name: file.name.clone(),
            video,
            player: None,
            spoilt: false,
            drawn: 0.0,
        });
        match self.view.media.get(&file.media) {
            Some(Media::Ready(_) | Media::Loading) => {}
            Some(Media::Failed(_)) => self.ask(Ask::FetchAgain(file.media.clone())),
            None => self.ask(Ask::Fetch(file.media.clone())),
        }
        if video {
            self.show(Sheet::Video { media: file.media.clone(), name: file.name.clone() });
        }
        self.play_when_there();
    }

    /// From stopped to playing, or the other way.
    pub(crate) fn go_on(&mut self) {
        let may = self.may_play();
        let Some(player) = self.playing.as_ref().and_then(|playing| playing.player.as_ref()) else {
            return;
        };
        if player.is_playing() {
            player.pause();
        } else if may {
            player.play();
        }
    }

    pub(crate) fn pause(&mut self) {
        if let Some(player) = self.playing.as_ref().and_then(|playing| playing.player.as_ref()) {
            player.pause();
        }
    }

    pub(crate) fn stop_playing(&mut self) {
        if self.playing.take().is_some_and(|playing| playing.video && playing.player.is_some()) {
            (self.on_sound)(false);
        }
    }

    /// What was asked for may have been fetched.
    pub(crate) fn play_when_there(&mut self) {
        let may = self.may_play();
        let Some(playing) = self.playing.as_mut().filter(|playing| playing.player.is_none()) else {
            return;
        };
        let bytes = match self.view.media.get(&playing.media) {
            Some(Media::Ready(bytes)) => bytes.clone(),
            _ => return,
        };
        let (mime, ending) = sort(&playing.name, &bytes, playing.video);
        let stream = MediaStream::from_bytes(bytes, mime, ending);
        let player = if playing.video {
            (self.on_sound)(true);
            let player = Player::stream(stream);
            player.set_muted(false);
            player
        } else {
            Player::audio_stream(stream)
        };
        if let Some(waker) = &self.waker {
            player.set_waker(waker.clone());
        }
        if may {
            player.play();
        }
        playing.player = Some(player);
    }

    /// A video is only heard while it is in front.
    pub(crate) fn stop_unseen(&mut self) {
        let video = self.playing.as_ref().filter(|playing| playing.video);
        let seen = |media: &MediaId| matches!(&self.sheet, Some(Sheet::Video { media: shown, .. }) if shown == media);
        if video.is_some_and(|playing| !seen(&playing.media)) {
            self.stop_playing();
        }
    }

    /// Whether it is to be drawn again, for how far it has come.
    pub(crate) fn look_at_player(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Some(playing) = &mut self.playing else { return false };
        let Some(player) = &playing.player else { return false };
        match player.state() {
            PlayerState::Failed(_) if !playing.spoilt => {
                playing.spoilt = true;
                return true;
            }
            // A voice message is as it was. A video waits for somebody to close it.
            PlayerState::Ended if !playing.video => {
                self.stop_playing();
                return true;
            }
            _ => {}
        }
        if !player.is_playing() {
            return false;
        }
        tx.wake_after_key(PLAY, Duration::from_secs_f64(LOOKS));
        let draws = now - playing.drawn >= LOOKS * 0.9 || now < playing.drawn;
        if draws {
            playing.drawn = now;
        }
        draws
    }

    pub(crate) fn seek(&mut self, to: f32, done: bool) {
        let Some(player) = self.playing.as_ref().and_then(|playing| playing.player.as_ref()) else {
            return;
        };
        if done { player.seek(to as f64) } else { player.seek_fast(to as f64) }
    }

    /// Of these, the one that is playing.
    pub(crate) fn plays(&self, media: &MediaId) -> Option<&Playing> {
        self.playing.as_ref().filter(|playing| playing.media == *media)
    }

    /// The file did not come, or nobody can play it.
    pub(crate) fn is_spoilt(&self, playing: &Playing) -> bool {
        let failed = matches!(self.view.media.get(&playing.media), Some(Media::Failed(_)));
        playing.spoilt || playing.player.is_none() && failed
    }
}

/// What starts and stops it.
pub fn button(s: &Window, look: &Look, file: &File, video: bool) -> El {
    let (w, c) = (look.w, &look.k.c);
    let now = s.plays(&file.media);
    let may = s.may_play();
    let size = if look.touch { 44.0 } else { 38.0 };
    let button = el().key("play").size(size, size).center().radius(size / 2.0);
    let button = button.fill(c.bg_base.alpha(0.65));
    if let Some(now) = now
        && now.player.is_none()
        && !s.is_spoilt(now)
    {
        return button
            .role("status")
            .label(w.loading)
            .child(Spinner::new().size(18.0).build(&look.k));
    }
    let on = now.is_some_and(Playing::on);
    let (icon, label) = if on { (&icons::PAUSE, w.pause) } else { (&icons::PLAY, w.play) };
    let button = button
        .role("button")
        .label(label)
        .help(if may { label } else { w.not_in_call })
        .child(look.icon(icon, 20.0, if may { c.text_accent } else { c.icon_faint }));
    if !may {
        return button;
    }
    let file = file.clone();
    button
        .focusable(true)
        .press_on_return()
        .hover(c.hover)
        .press(c.pressed)
        .on_press(move |s: &mut Window| s.play(&file, video))
}

/// How far it has come, to be pulled elsewhere. Nothing before it is known how long it is.
pub fn progress(s: &Window, look: &Look, k: &Kit, media: &MediaId, width: f32) -> Option<El> {
    let playing = s.plays(media).filter(|playing| !s.is_spoilt(playing))?;
    let long = playing.length()? as f32;
    let at = (playing.time() as f32).min(long);
    let slider = Slider::new("play-at", at)
        .label(look.w.play_at)
        .hide_label()
        .range(0.0..=long)
        .step(0.1)
        .keyboard_step(5.0)
        .width(width)
        .control_size(ControlSize::Small)
        .value_text(time::length((at * 1000.0) as u64))
        .on_change(|s: &mut Window, to, done| s.seek(to, done))
        .build(k);
    Some(slider)
}

pub fn so_far(s: &Window, media: &MediaId) -> Option<String> {
    let playing = s.plays(media)?;
    let long = playing.length()?;
    let words = |seconds: f64| time::length((seconds * 1000.0) as u64);
    Some(format!("{} / {}", words(playing.time().min(long)), words(long)))
}

/// A video on the whole window.
pub fn viewer(s: &Window, look: &Look, media: &MediaId, name: &str, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let (width, height) = look.window;
    let ink = Color::srgb(0xF2F4F3);
    let playing = s.plays(media);
    let round = |key: &'static str, icon: &'static rune::Icon, label: &str| {
        el().key(key)
            .role("button")
            .label(label)
            .help(label)
            .focusable(true)
            .press_on_return()
            .size(44.0, 44.0)
            .center()
            .radius(22.0)
            .fill(Color::BLACK.alpha(0.5))
            .hover(Color::WHITE.alpha(0.16))
            .child(look.icon(icon, 22.0, ink))
    };
    let (id, file) = (media.clone(), name.to_string());
    let top = row()
        .w_full()
        .pt(look.high.max(10.0))
        .px(12.0)
        .pb(6.0)
        .gap(8.0)
        .items_center()
        .child(round("sheet-close", &icons::CLOSE, w.close).on_press(|s: &mut Window| s.back()))
        .child(look.strong(name).color(ink).truncate_middle().grow(1.0).shrink())
        .child(
            round("save-video", &icons::SAVE, look.save())
                .on_press(move |s: &mut Window, tx: &mut Tx| s.save_file(&id, &file, tx)),
        );
    let picture = col().key("video").w_full().grow(1.0).min_h(0.0).center();
    let spoilt = playing.is_none_or(|playing| s.is_spoilt(playing));
    let player = playing.and_then(|playing| playing.player.as_ref()).filter(|_| !spoilt);
    let picture = match player {
        Some(player) => {
            let shown = el().w_full().h_full().video(player, SurfaceFit::Fit);
            picture.child(shown.on_press(|s: &mut Window| s.go_on()))
        }
        None if spoilt => picture
            .px(24.0)
            .child(look.body(w.cannot_play).color(ink).wrap().align(rune::Align::Center)),
        None => picture.child(Spinner::new().size(28.0).color(ink).build(k)),
    };
    let mut on_black = Kit::clone(k);
    (on_black.c.bg_accent, on_black.c.layer_03) = (ink, ink.alpha(0.3));
    let foot = player.map(|_| {
        let on = playing.is_some_and(Playing::on);
        let (icon, label) = if on { (&icons::PAUSE, w.pause) } else { (&icons::PLAY, w.play) };
        let play = round("play", icon, label).on_press(|s: &mut Window| s.go_on());
        let words = so_far(s, media).unwrap_or_default();
        let bar = (width - 12.0 * 2.0 - 44.0 - k.text_size(96.0) - 24.0).clamp(60.0, 640.0);
        row()
            .key("video-controls")
            .w_full()
            .px(12.0)
            .pt(6.0)
            .pb(look.low.max(12.0))
            .gap(12.0)
            .items_center()
            .justify_center()
            .child(play)
            .children(progress(s, look, &on_black, media, bar))
            .child(look.small(words).color(ink))
    });
    let all = col()
        .size(width, height)
        .fill(Color::BLACK)
        .on_key(|s: &mut Window, key: &KeyEvent, _: &mut Tx| {
            let space = key.key == Key::Text(" ".into());
            if space {
                s.go_on();
            }
            space
        })
        .child(top)
        .child(picture)
        .children(foot);
    headless::Dialog::new("video-viewer")
        .open(true)
        .label(name)
        .scrim(el().fill(Color::BLACK))
        .layer_box(col())
        .content(all)
        .on_close(Window::back)
        .build(over);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_known_by_what_is_in_it() {
        assert_eq!(sort("a.mp4", b"\0\0\0\x18ftypqt  ", true).1, "mov");
        assert_eq!(sort("a", b"\0\0\0\x18ftypM4A ", false), ("audio/mp4", "m4a"));
        assert_eq!(sort("voice.ogg", b"", false).1, "ogg");
        assert_eq!(sort("film", b"", true).1, "mp4");
    }
}
