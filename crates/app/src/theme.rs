//! Light, dark or as the system is: what somebody chose in the settings, on this device.

use std::path::PathBuf;

use rune::ColorScheme;

pub struct Chosen {
    file: PathBuf,
    pub first: ColorScheme,
}

impl Chosen {
    pub fn new(file: PathBuf) -> Self {
        let first = match std::fs::read_to_string(&file).as_deref().map(str::trim) {
            Ok("light") => ColorScheme::Light,
            Ok("dark") => ColorScheme::Dark,
            _ => ColorScheme::System,
        };
        Self { file, first }
    }

    pub fn keep(&self, scheme: ColorScheme) {
        let word = match scheme {
            ColorScheme::System => "system",
            ColorScheme::Light => "light",
            ColorScheme::Dark => "dark",
        };
        // Only when something is chosen, so it may be the first thing in the folder.
        let kept = self.file.parent().map_or(Ok(()), std::fs::create_dir_all);
        if let Err(error) = kept.and_then(|()| std::fs::write(&self.file, word)) {
            log::warn!("light or dark is not kept: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_chosen_is_there_the_next_time() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("main/theme");
        assert_eq!(Chosen::new(file.clone()).first, ColorScheme::System);
        for scheme in [ColorScheme::Dark, ColorScheme::Light, ColorScheme::System] {
            Chosen::new(file.clone()).keep(scheme);
            assert_eq!(Chosen::new(file.clone()).first, scheme);
        }
        std::fs::write(&file, "purple").unwrap();
        assert_eq!(Chosen::new(file).first, ColorScheme::System);
    }
}
