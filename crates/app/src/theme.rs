//! How the app looks: what somebody chose in the settings, on this device.

use std::path::PathBuf;

use spjallapp_ui::Theme;

pub struct Chosen {
    file: PathBuf,
    pub first: Theme,
}

impl Chosen {
    pub fn new(file: PathBuf) -> Self {
        let first = Theme::read(&std::fs::read_to_string(&file).unwrap_or_default());
        Self { file, first }
    }

    pub fn keep(&self, theme: Theme) {
        // Only when something is chosen, so it may be the first thing in the folder.
        let kept = self.file.parent().map_or(Ok(()), std::fs::create_dir_all);
        if let Err(error) = kept.and_then(|()| std::fs::write(&self.file, theme.written())) {
            log::warn!("how the app looks is not kept: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use rune::ColorScheme::{Dark, Light, System};

    use super::*;

    #[test]
    fn what_was_chosen_is_there_the_next_time() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("main/theme");
        assert_eq!(Chosen::new(file.clone()).first, Theme::default());
        for scheme in [Dark, Light, System] {
            let theme = Theme { scheme, ..Theme::default() };
            Chosen::new(file.clone()).keep(theme);
            assert_eq!(Chosen::new(file.clone()).first, theme);
        }
        std::fs::write(&file, "purple").unwrap();
        assert_eq!(Chosen::new(file).first, Theme::default());
    }
}
