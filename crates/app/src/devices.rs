//! Which microphone, speaker and camera calls use. The choice is kept beside the account, with the
//! names of the devices, so that one that is unplugged can still be named.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};

use spjallapp_meet::{self as meet, Media};
use spjallapp_ui::call::{AllDevices, Device, DeviceKind, Devices};

pub struct Chosen {
    now: Arc<Mutex<Arc<AllDevices>>>,
    work: mpsc::Sender<Work>,
}

enum Work {
    Find,
    Use(DeviceKind, Option<Device>),
}

impl Chosen {
    /// `changed` is called when there is something new to see, `other_camera` when a camera that is
    /// on is to be opened anew.
    pub fn new(
        media: Arc<dyn Media>,
        file: PathBuf,
        changed: impl Fn() + Send + 'static,
        other_camera: impl Fn() + Send + 'static,
    ) -> Self {
        let kept = std::fs::read_to_string(&file).map(|text| read(&text));
        let now = Arc::new(Mutex::new(Arc::new(kept.unwrap_or_default())));
        let (work, works) = mpsc::channel();
        let shared = now.clone();
        // Sound systems take their time, and are asked for one thing after the other.
        std::thread::spawn(move || {
            // Not while it is locked: it may take long.
            let first = shared.lock().unwrap().clone();
            media.choose(chosen(&first));
            for work in works {
                let (all, camera) = match work {
                    Work::Find => {
                        let found = media.found();
                        let mut now = shared.lock().unwrap();
                        let all = Arc::make_mut(&mut now);
                        all.microphones.all = shown(&found.microphones);
                        all.speakers.all = shown(&found.speakers);
                        all.cameras.all = shown(&found.cameras);
                        // A phone goes its own way when headphones come, and says first which.
                        if cfg!(any(target_os = "ios", target_os = "android")) {
                            all.speakers.chosen = None;
                        }
                        drop(now);
                        changed();
                        continue;
                    }
                    Work::Use(kind, device) => {
                        let mut now = shared.lock().unwrap();
                        of(Arc::make_mut(&mut now), kind).chosen = device;
                        (now.clone(), kind == DeviceKind::Camera)
                    }
                };
                changed();
                media.choose(chosen(&all));
                if camera {
                    other_camera();
                }
                // On a phone it is for one call only.
                if cfg!(any(target_os = "ios", target_os = "android")) {
                    continue;
                }
                if let Err(error) = keep(&file, &all) {
                    log::warn!("the choice of devices is not kept: {error}");
                }
            }
        });
        Self { now, work }
    }

    pub fn now(&self) -> Arc<AllDevices> {
        self.now.lock().unwrap().clone()
    }

    pub fn find(&self) {
        let _ = self.work.send(Work::Find);
    }

    pub fn choose(&self, kind: DeviceKind, device: Option<Device>) {
        let _ = self.work.send(Work::Use(kind, device));
    }
}

fn of(all: &mut AllDevices, kind: DeviceKind) -> &mut Devices {
    match kind {
        DeviceKind::Microphone => &mut all.microphones,
        DeviceKind::Speaker => &mut all.speakers,
        DeviceKind::Camera => &mut all.cameras,
    }
}

fn shown(found: &[meet::Device]) -> Vec<Device> {
    let device =
        |device: &meet::Device| Device { id: device.id.clone(), name: device.name.clone() };
    found.iter().map(device).collect()
}

fn chosen(all: &AllDevices) -> meet::Chosen {
    let id = |devices: &Devices| devices.chosen.as_ref().map(|device| device.id.clone());
    meet::Chosen {
        microphone: id(&all.microphones),
        speaker: id(&all.speakers),
        camera: id(&all.cameras),
    }
}

const KINDS: [(&str, DeviceKind); 3] = [
    ("microphone", DeviceKind::Microphone),
    ("speaker", DeviceKind::Speaker),
    ("camera", DeviceKind::Camera),
];

/// A line for each: what it is, its id and its name, with tabs between them.
fn keep(file: &Path, all: &AllDevices) -> std::io::Result<()> {
    let mut all = all.clone();
    let lines = KINDS.iter().filter_map(|(word, kind)| {
        let device = of(&mut all, *kind).chosen.take()?;
        let name = device.name.replace(char::is_control, " ");
        Some(format!("{word}\t{}\t{name}\n", device.id))
    });
    std::fs::write(file, lines.collect::<String>())
}

fn read(text: &str) -> AllDevices {
    let mut all = AllDevices::default();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(word), Some(id), Some(name)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if let Some((_, kind)) = KINDS.iter().find(|(kind, _)| *kind == word) {
            of(&mut all, *kind).chosen = Some(Device { id: id.into(), name: name.into() });
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("devices");
        let mut all = AllDevices::default();
        for (kind, name) in [(DeviceKind::Speaker, "Hljómtæki\tí stofu"), (DeviceKind::Camera, "C")]
        {
            of(&mut all, kind).chosen = Some(Device {
                id: format!("id of {name}").replace('\t', "").as_str().into(),
                name: name.into(),
            });
        }
        keep(&file, &all).unwrap();
        let back = read(&std::fs::read_to_string(&file).unwrap());
        assert_eq!(back.microphones, Devices::default());
        assert_eq!(&*back.speakers.chosen.unwrap().name, "Hljómtæki í stofu");
        assert_eq!(back.cameras, all.cameras);
        assert_eq!(read("nonsense\nspeaker\t1"), AllDevices::default());
    }

    #[derive(Default)]
    struct Noted {
        made_up: meet::MadeUp,
        chosen: Mutex<meet::Chosen>,
    }

    impl Media for Noted {
        fn sound(&self) -> anyhow::Result<meet::Sound> {
            unreachable!()
        }

        fn video(&self, _: meet::call::VideoKind) -> anyhow::Result<meet::Captured> {
            unreachable!()
        }

        fn found(&self) -> meet::Found {
            self.made_up.found()
        }

        fn choose(&self, chosen: meet::Chosen) {
            *self.chosen.lock().unwrap() = chosen;
        }
    }

    #[test]
    fn what_is_chosen_is_used_and_shown() {
        let folder = tempfile::tempdir().unwrap();
        let (tell, told) = mpsc::channel();
        let camera = tell.clone();
        let made_up = Arc::new(Noted::default());
        let start = |tell: mpsc::Sender<&'static str>, camera: mpsc::Sender<&'static str>| {
            Chosen::new(
                made_up.clone(),
                folder.path().join("devices"),
                move || tell.send("changed").unwrap_or_default(),
                move || camera.send("camera").unwrap_or_default(),
            )
        };
        let devices = start(tell, camera);
        devices.find();
        assert_eq!(told.recv().unwrap(), "changed");
        let second = devices.now().cameras.all[1].clone();
        devices.choose(DeviceKind::Camera, Some(second.clone()));
        assert_eq!(told.recv().unwrap(), "changed");
        assert_eq!(told.recv().unwrap(), "camera");
        // Written down before the next one is looked at.
        devices.find();
        assert_eq!(told.recv().unwrap(), "changed");
        assert_eq!(made_up.chosen.lock().unwrap().camera, Some(second.id.clone()));
        *made_up.chosen.lock().unwrap() = Default::default();
        let (tell, told) = mpsc::channel();
        let devices = start(tell.clone(), tell);
        assert_eq!(devices.now().cameras.chosen, Some(second.clone()));
        // Also what is used, before anything else is done.
        devices.find();
        assert_eq!(told.recv().unwrap(), "changed");
        assert_eq!(made_up.chosen.lock().unwrap().camera, Some(second.id));
    }
}
