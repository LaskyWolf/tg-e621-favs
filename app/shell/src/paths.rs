//! Where the program keeps its files. The folder names are the ones the Electron app used, so data written by an
//! older install is found again: Windows `%APPDATA%\TelegramLikeBot\data`, Flatpak
//! `~/.var/app/<id>/config/TelegramLikeBot/data`, AppImage `~/.config/TelegramLikeBot/data`.
use std::path::{Path, PathBuf};

const APP_FOLDER: &str = "TelegramLikeBot";

/// `override_dir` is the `TLB_DATA` variable when set; otherwise `<config dir>/TelegramLikeBot/data`.
/// `config_dir` is `%APPDATA%` on Windows and `$XDG_CONFIG_HOME` (the Flatpak sets it) on Linux.
pub fn data_dir(config_dir: &Path, override_dir: Option<&str>) -> PathBuf {
    match override_dir.filter(|value| !value.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => config_dir.join(APP_FOLDER).join("data"),
    }
}

/// The saved login of the Fur Affinity window.
pub fn fa_profile(data: &Path) -> PathBuf {
    data.join("fur-affinity-window")
}

/// The saved login of the X window.
pub fn x_profile(data: &Path) -> PathBuf {
    data.join("x-window")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_the_electron_folder() {
        assert_eq!(data_dir(Path::new("/home/a/.config"), None), Path::new("/home/a/.config/TelegramLikeBot/data"));
        let flatpak = "/home/a/.var/app/io.github.LaskyWolf.TelegramLikeBot/config";
        assert_eq!(
            data_dir(Path::new(flatpak), None),
            Path::new("/home/a/.var/app/io.github.LaskyWolf.TelegramLikeBot/config/TelegramLikeBot/data")
        );
    }

    #[test]
    fn tlb_data_wins_unless_empty() {
        assert_eq!(data_dir(Path::new("/c"), Some("/tmp/x")), Path::new("/tmp/x"));
        assert_eq!(data_dir(Path::new("/c"), Some("")), Path::new("/c/TelegramLikeBot/data"));
    }

    #[test]
    fn profiles_live_inside_data() {
        assert!(fa_profile(Path::new("/d")).starts_with("/d"));
        assert!(x_profile(Path::new("/d")).starts_with("/d"));
        assert_ne!(fa_profile(Path::new("/d")), x_profile(Path::new("/d")));
    }
}
