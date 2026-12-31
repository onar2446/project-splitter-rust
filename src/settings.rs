use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub reduce_motion: bool,
    pub dark_mode: bool,
    pub show_splash: bool,
    pub part_mib: u64,
    pub compression: u32,
    pub output_folder: PathBuf,
    pub excludes: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            reduce_motion: false,
            dark_mode: false,
            show_splash: true,
            part_mib: 100,
            compression: 6,
            output_folder: dirs::desktop_dir()
                .filter(|path| path.is_dir())
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from(".")),
            excludes: String::new(),
        }
    }
}

impl Settings {
    pub fn path() -> Result<PathBuf> {
        if let Some(path) = std::env::var_os("PROJECT_SPLITTER_SETTINGS_PATH") {
            ensure!(!path.is_empty(), "Settings path must not be empty");
            return Ok(PathBuf::from(path));
        }
        Ok(dirs::config_local_dir()
            .context("Could not find your local settings folder")?
            .join("ProjectSplitter")
            .join("settings.json"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        let data = match fs::read(&path) {
            Ok(data) => data,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("Could not read settings from {}", path.display()));
            }
        };
        let settings: Self = serde_json::from_slice(&data)
            .with_context(|| format!("Could not read settings in {}", path.display()))?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn save(&self) -> Result<()> {
        self.validate()?;
        let path = Self::path()?;
        let folder = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(folder)
            .with_context(|| format!("Could not create settings folder {}", folder.display()))?;
        // Persist from the same directory so replacement is atomic, including on Windows.
        let mut temporary =
            NamedTempFile::new_in(folder).context("Could not create a temporary settings file")?;
        serde_json::to_writer_pretty(temporary.as_file_mut(), self)
            .context("Could not write settings")?;
        temporary
            .flush()
            .context("Could not finish writing settings")?;
        temporary
            .as_file()
            .sync_all()
            .context("Could not save settings to disk")?;
        temporary
            .persist(&path)
            .with_context(|| format!("Could not replace settings file {}", path.display()))?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.part_mib > 0, "Part size must be at least 1 MiB");
        ensure!(
            self.part_mib.checked_mul(1024 * 1024).is_some(),
            "Part size is too large"
        );
        ensure!(
            matches!(self.compression, 0 | 1 | 6 | 9),
            "Choose compression level 0, 1, 6, or 9"
        );
        ensure!(
            !self.output_folder.as_os_str().is_empty(),
            "Choose an output folder"
        );
        ensure!(
            self.output_folder.is_dir(),
            "Output folder must be an existing folder"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;
    use std::path::PathBuf;

    fn valid_settings() -> Settings {
        Settings {
            output_folder: std::env::current_dir().unwrap(),
            ..Settings::default()
        }
    }

    #[test]
    fn part_size_requires_positive_nonoverflowing_mib() {
        let mut settings = valid_settings();
        settings.part_mib = 0;
        assert!(settings.validate().is_err());
        settings.part_mib = 1;
        assert!(settings.validate().is_ok());
        settings.part_mib = u64::MAX / (1024 * 1024);
        assert!(settings.validate().is_ok());
        settings.part_mib += 1;
        assert!(settings.validate().is_err());
        settings.part_mib = u64::MAX;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn compression_accepts_only_supported_levels() {
        let mut settings = valid_settings();
        for level in [0, 1, 6, 9] {
            settings.compression = level;
            assert!(settings.validate().is_ok(), "level {level}");
        }
        for level in [2, 5, 7, 10, u32::MAX] {
            settings.compression = level;
            assert!(settings.validate().is_err(), "level {level}");
        }
    }

    #[test]
    fn output_folder_rejects_empty_and_file_paths() {
        let mut settings = valid_settings();
        settings.output_folder = PathBuf::new();
        assert!(settings.validate().is_err());
        settings.output_folder = std::env::current_exe().unwrap();
        assert!(settings.validate().is_err());
        // A child of an existing file cannot be an existing directory.
        settings.output_folder.push("missing-output-folder");
        assert!(settings.validate().is_err());
    }

    #[test]
    fn serialization_preserves_paths_and_exclude_lines() {
        let settings = Settings {
            reduce_motion: true,
            dark_mode: true,
            show_splash: false,
            part_mib: 256,
            compression: 9,
            output_folder: PathBuf::from("projects with spaces").join("مشروع"),
            excludes: "target\r\n*.log\n# keep literal\n leading and trailing \n".into(),
        };
        let serialized = serde_json::to_vec(&settings).unwrap();
        let restored: Settings = serde_json::from_slice(&serialized).unwrap();
        assert_eq!(restored, settings);
    }

    #[test]
    fn omitted_fields_use_defaults() {
        let settings: Settings = serde_json::from_str(r#"{"reduce_motion":true}"#).unwrap();
        assert_eq!(
            settings,
            Settings {
                reduce_motion: true,
                ..Settings::default()
            }
        );
        let empty: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, Settings::default());
    }

    #[test]
    fn malformed_or_wrongly_typed_json_is_rejected() {
        for json in [
            "{",
            "null",
            r#"{"part_mib":-1}"#,
            r#"{"part_mib":18446744073709551616}"#,
            r#"{"compression":"6"}"#,
            r#"{"show_splash":null}"#,
        ] {
            assert!(serde_json::from_str::<Settings>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn excludes_remain_unrestricted_lines() {
        let settings = Settings {
            excludes: "\n# comment\n**/[abc]?\n../relative\n name \r\n".into(),
            ..valid_settings()
        };
        assert!(settings.validate().is_ok());
    }
}
