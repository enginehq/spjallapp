//! The little that is read of what a client offers, and changed in what it is answered: which
//! section of the connection has which voice or video in it.

use std::collections::HashSet;

use anyhow::{Result, ensure};

use crate::limits::{LINES, SECTIONS, STREAMS};

/// A section of an offer for sound or video.
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub mid: String,
    pub audio: bool,
    /// The client sends in it.
    pub sends: bool,
    pub receives: bool,
    /// What the client calls that which it sends.
    pub track: Option<String>,
    /// The numbers and the names of the streams that it sends it as.
    pub ssrcs: Vec<u32>,
    pub rids: Vec<String>,
}

/// Also sees to it that nobody is kept busy by an offer. Reading one takes far longer when there is
/// very much of the same thing in it.
pub fn sections(offer: &str) -> Result<Vec<Section>> {
    let mut all: Vec<Section> = Vec::new();
    let mut inside = false;
    let (mut many, mut lines) = (0, 0);
    for line in offer.lines() {
        lines += 1;
        ensure!(lines <= LINES, "a section is too long");
        if let Some(rest) = line.strip_prefix("m=") {
            (many, lines) = (many + 1, 0);
            ensure!(many <= SECTIONS, "there are too many sections");
            let audio = rest.starts_with("audio ");
            inside = audio || rest.starts_with("video ");
            if inside {
                all.push(Section {
                    mid: String::new(),
                    audio,
                    sends: true,
                    receives: true,
                    track: None,
                    ssrcs: Vec::new(),
                    rids: Vec::new(),
                });
            }
            continue;
        }
        let Some(section) = all.last_mut().filter(|_| inside) else { continue };
        match line {
            "a=sendonly" => section.receives = false,
            "a=recvonly" => section.sends = false,
            "a=inactive" => (section.sends, section.receives) = (false, false),
            _ => {
                if let Some(mid) = line.strip_prefix("a=mid:") {
                    section.mid = mid.into();
                } else if let Some(msid) = line.strip_prefix("a=msid:") {
                    section.track = msid.split_whitespace().nth(1).map(str::to_owned);
                } else if let Some(ssrc) = line.strip_prefix("a=ssrc:") {
                    let ssrc = ssrc.split(' ').next().and_then(|ssrc| ssrc.parse().ok());
                    section.ssrcs.extend(ssrc.filter(|ssrc| !section.ssrcs.contains(ssrc)));
                    ensure!(section.ssrcs.len() <= STREAMS, "a section has too many streams");
                } else if let Some(rid) = line.strip_prefix("a=rid:")
                    && let Some((rid, "send")) = rid.split_once(' ')
                {
                    section.rids.push(rid.into());
                    ensure!(section.rids.len() <= STREAMS, "a section has too many streams");
                }
            }
        }
    }
    Ok(all)
}

/// An offer without what this server does not go by. That is the addresses of whoever makes it, as
/// it waits until it is called, and the streams for repairing others (FEC), which it never takes.
/// With those left in, str0m may say in its reports of what arrived that they are on such a stream,
/// and the client, which never sent it, leaves the reports unread and thinks that its line is dead.
pub fn readable(offer: &str) -> String {
    let repairs: HashSet<&str> = offer
        .lines()
        .filter_map(|line| line.strip_prefix("a=ssrc-group:FEC"))
        .filter_map(|group| group.split_whitespace().nth(2))
        .collect();
    let mut all = String::with_capacity(offer.len());
    for line in offer.lines() {
        let ssrc = line.strip_prefix("a=ssrc:").and_then(|rest| rest.split(' ').next());
        if line.starts_with("a=candidate:")
            || line.starts_with("a=ssrc-group:FEC")
            || ssrc.is_some_and(|ssrc| repairs.contains(ssrc))
        {
            continue;
        }
        all += line;
        all += "\r\n";
    }
    all
}

/// What is sent to the client in one section, or nothing yet.
pub struct Filled {
    pub mid: String,
    pub with: Option<Named>,
}

pub struct Named {
    pub who: String,
    /// What they send together, like a voice and a camera, has one name, and is played in step.
    pub group: String,
    pub track: String,
}

/// The answer with those names in it, which tell the client what it gets where. A section that is
/// only kept for later says that nothing comes.
pub fn fill(answer: &str, filled: &[Filled]) -> String {
    let (head, sections) = split(answer);
    let mut out = String::with_capacity(answer.len() + 256);
    for line in head {
        out += if line.starts_with("a=msid-semantic:") { "a=msid-semantic: WMS *" } else { line };
        out += "\r\n";
    }
    for section in sections {
        let mid = section.iter().find_map(|line| line.strip_prefix("a=mid:"));
        let ours = filled.iter().find(|one| Some(one.mid.as_str()) == mid);
        for line in section {
            let Some(ours) = ours else {
                out += line;
                out += "\r\n";
                continue;
            };
            let names = line.starts_with("a=msid:") || line.contains(" msid:");
            match &ours.with {
                None if names || line.starts_with("a=ssrc") => continue,
                None if line == "a=sendonly" || line == "a=sendrecv" => out += "a=inactive",
                Some(Named { who, group, track }) if names => {
                    let start = line.find("msid:").expect("it has one") + "msid:".len();
                    out += &line[..start];
                    out += &format!("{who}|{group} {track}");
                }
                Some(Named { who, .. })
                    if line.starts_with("a=ssrc:") && line.contains(" cname:") =>
                {
                    let start = line.find(" cname:").expect("it has one") + " cname:".len();
                    out += &line[..start];
                    out += who;
                }
                _ => out += line,
            }
            out += "\r\n";
        }
    }
    out
}

fn split(sdp: &str) -> (Vec<&str>, Vec<Vec<&str>>) {
    let (mut head, mut sections) = (Vec::new(), Vec::<Vec<&str>>::new());
    for line in sdp.lines().filter(|line| !line.is_empty()) {
        if line.starts_with("m=") {
            sections.push(Vec::new());
        }
        sections.last_mut().unwrap_or(&mut head).push(line);
    }
    (head, sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFER: &str = "v=0\r\na=msid-semantic: WMS\r\n\
        m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=mid:0\r\n\
        m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=candidate:1 1 udp 1 10.0.0.1 5 typ host\r\n\
        a=mid:1\r\na=recvonly\r\n\
        m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=mid:2\r\na=sendonly\r\na=msid:stream mine\r\n\
        a=ssrc-group:FID 7 8\r\na=ssrc-group:FEC-FR 7 9\r\na=ssrc:7 cname:x\r\na=ssrc:7 msid:a b\r\n\
        a=ssrc:8 cname:x\r\na=ssrc:9 cname:x\r\n\
        m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=mid:3\r\na=inactive\r\n";

    #[test]
    fn sections_say_who_sends() {
        let section = |mid: &str, audio, sends, receives, track: Option<&str>| Section {
            mid: mid.into(),
            audio,
            sends,
            receives,
            track: track.map(str::to_owned),
            ssrcs: Vec::new(),
            rids: Vec::new(),
        };
        let mut all = [
            section("1", true, false, true, None),
            section("2", false, true, false, Some("mine")),
            section("3", false, false, false, None),
        ];
        all[1].ssrcs = vec![7, 8, 9];
        assert_eq!(sections(OFFER).unwrap(), all);
        let readable = readable(OFFER);
        assert!(!readable.contains("10.0.0.1") && !readable.contains("FEC"));
        all[1].ssrcs = vec![7, 8];
        assert_eq!(sections(&readable).unwrap(), all);
    }

    #[test]
    fn layers_have_names() {
        let offer = "m=video 9 X 96\r\na=mid:0\r\na=sendonly\r\na=rid:q send\r\na=rid:h send\r\n";
        assert_eq!(sections(offer).unwrap()[0].rids, ["q", "h"]);
    }

    #[test]
    fn an_offer_cannot_be_endless() {
        let video = "m=video 9 X 96\r\n";
        let many = |what: &str, times| what.repeat(times);
        assert_eq!(sections(&many(video, SECTIONS)).unwrap().len(), SECTIONS);
        assert!(sections(&many(video, SECTIONS + 1)).is_err());
        assert!(sections(&many("m=application 9 X y\r\n", SECTIONS + 1)).is_err());
        assert!(sections(&many("a=x\r\n", LINES + 1)).is_err());
        let streams =
            |many| (0..many).map(|n| format!("a=ssrc:{n} cname:x\r\n")).collect::<String>();
        assert!(sections(&format!("{video}{}", streams(STREAMS))).is_ok());
        assert!(sections(&format!("{video}{}", streams(STREAMS + 1))).is_err());
    }

    #[test]
    fn an_answer_names_what_is_in_it() {
        let answer = "v=0\r\na=msid-semantic: WMS x\r\n\
            m=audio 9 X 111\r\na=mid:1\r\na=sendonly\r\na=msid:x y\r\n\
            a=ssrc-group:FID 1 2\r\na=ssrc:1 cname:x\r\na=ssrc:1 msid:x y\r\n\
            m=video 9 X 96\r\na=mid:2\r\na=recvonly\r\n\
            m=video 9 X 96\r\na=mid:3\r\na=sendonly\r\na=msid:x z\r\na=ssrc:3 cname:x\r\n";
        let named = Named { who: "PA_a".into(), group: "camera".into(), track: "TR_b".into() };
        let filled = fill(
            answer,
            &[
                Filled { mid: "1".into(), with: Some(named) },
                Filled { mid: "3".into(), with: None },
            ],
        );
        assert_eq!(
            filled,
            "v=0\r\na=msid-semantic: WMS *\r\n\
            m=audio 9 X 111\r\na=mid:1\r\na=sendonly\r\na=msid:PA_a|camera TR_b\r\n\
            a=ssrc-group:FID 1 2\r\na=ssrc:1 cname:PA_a\r\na=ssrc:1 msid:PA_a|camera TR_b\r\n\
            m=video 9 X 96\r\na=mid:2\r\na=recvonly\r\n\
            m=video 9 X 96\r\na=mid:3\r\na=inactive\r\n"
        );
    }
}
