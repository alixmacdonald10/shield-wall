use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use serde::Deserialize;

use crate::{error::SettingsError, map::TileMap};

const MAX_FILE_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CameraSettings {
    pub pan_speed: f32,
    pub turn_speed_degrees: f32,
    pub zoom_step: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub pitch_degrees: f32,
}

impl CameraSettings {
    fn validate(&self) -> Result<(), SettingsError> {
        let positive = |value: f32| value.is_finite() && value > 0.0;
        let checks = [
            ("camera.pan_speed", positive(self.pan_speed)),
            (
                "camera.turn_speed_degrees",
                positive(self.turn_speed_degrees),
            ),
            ("camera.zoom_step", positive(self.zoom_step)),
            ("camera.min_distance", positive(self.min_distance)),
            (
                "camera.max_distance",
                positive(self.max_distance) && self.max_distance >= self.min_distance,
            ),
            (
                "camera.pitch_degrees",
                positive(self.pitch_degrees) && self.pitch_degrees < 90.0,
            ),
        ];
        match checks.into_iter().find(|(_, valid)| !valid) {
            Some((field, _)) => Err(SettingsError::BadValue { field }),
            None => Ok(()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsFile {
    camera: CameraSettings,
    map: MapSection,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MapSection {
    rows: String,
}

#[derive(Resource, Debug, Clone)]
pub struct Settings {
    pub camera: CameraSettings,
    pub map: TileMap,
}

impl Settings {
    /// # Errors
    /// Returns an error when the text is not valid TOML, has an unknown or missing key, or has a bad value.
    pub fn parse(text: &str) -> Result<Self, SettingsError> {
        let file: SettingsFile = toml::from_str(text)?;
        file.camera.validate()?;
        Ok(Self {
            camera: file.camera,
            map: TileMap::parse(&file.map.rows)?,
        })
    }

    /// # Errors
    /// Returns an error when the file cannot be read, is too large or does not parse.
    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        let unreadable = |source| SettingsError::Unreadable {
            path: path.to_path_buf(),
            source,
        };
        // Bytes first: the size cap can cut a character in half.
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(unreadable)?
            .take(MAX_FILE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(SettingsError::TooLarge);
        }
        let text = String::from_utf8(bytes)
            .map_err(|error| unreadable(std::io::Error::new(ErrorKind::InvalidData, error)))?;
        Self::parse(&text)
    }
}

#[derive(Resource)]
pub struct SettingsPath(pub PathBuf);

/// Reads the settings file again on R. A bad file keeps the settings that are in use.
pub fn reload_settings(
    keys: Res<ButtonInput<KeyCode>>,
    path: Res<SettingsPath>,
    mut settings: ResMut<Settings>,
) {
    if !keys.just_pressed(KeyCode::KeyR) {
        return;
    }
    match Settings::load(&path.0) {
        Ok(loaded) => {
            *settings = loaded;
            info!(path = ?path.0, "settings reloaded");
        }
        Err(error) => {
            let code = error.code() as u32;
            error!(code, %error, "settings not reloaded");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use rstest::rstest;

    use super::*;
    use crate::error::ErrorCode;

    const VALID: &str = r#"
[camera]
pan_speed = 20.0
turn_speed_degrees = 90.0
zoom_step = 3.0
min_distance = 10.0
max_distance = 60.0
pitch_degrees = 50.0

[map]
rows = """
..~=
.b~~
"""
"#;

    fn temporary_file(contents: &str) -> PathBuf {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "shield-wall-{}-{}.toml",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn reads_a_valid_file() {
        let settings = Settings::parse(VALID).unwrap();

        assert!((settings.camera.pan_speed - 20.0).abs() < f32::EPSILON);
        assert_eq!(settings.map.tiles().count(), 8);
    }

    #[test]
    fn the_shipped_file_is_valid() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("settings.toml");

        let result = Settings::load(&path);

        assert!(result.is_ok(), "{result:?}");
    }

    #[rstest]
    #[case::not_toml("pan_speed = 20.0", "pan_speed = = 20.0", ErrorCode::Syntax)]
    #[case::unknown_key("pan_speed", "pan_sped", ErrorCode::Syntax)]
    #[case::missing_key("zoom_step = 3.0", "", ErrorCode::Syntax)]
    #[case::wrong_type("= 20.0", "= \"fast\"", ErrorCode::Syntax)]
    #[case::unknown_section("[map]", "[units]\n[map]", ErrorCode::Syntax)]
    #[case::zero_speed("pan_speed = 20.0", "pan_speed = 0.0", ErrorCode::BadValue)]
    #[case::negative_turn("= 90.0", "= -90.0", ErrorCode::BadValue)]
    #[case::not_a_number("zoom_step = 3.0", "zoom_step = nan", ErrorCode::BadValue)]
    #[case::infinite("max_distance = 60.0", "max_distance = inf", ErrorCode::BadValue)]
    #[case::min_above_max("min_distance = 10.0", "min_distance = 61.0", ErrorCode::BadValue)]
    #[case::unknown_camera_key("[camera]", "[camera]\nextra = 1.0", ErrorCode::Syntax)]
    #[case::unknown_map_key("[map]", "[map]\nseed = 1", ErrorCode::Syntax)]
    #[case::zero_min_distance("min_distance = 10.0", "min_distance = 0.0", ErrorCode::BadValue)]
    #[case::flat_pitch("pitch_degrees = 50.0", "pitch_degrees = 0.0", ErrorCode::BadValue)]
    #[case::vertical_pitch("pitch_degrees = 50.0", "pitch_degrees = 90.0", ErrorCode::BadValue)]
    #[case::bad_map(".b~~", ".b~", ErrorCode::MapRowWidth)]
    fn rejects_a_bad_file(#[case] old: &str, #[case] new: &str, #[case] code: ErrorCode) {
        let text = VALID.replacen(old, new, 1);
        assert_ne!(text, VALID, "the case must change the file");

        assert_eq!(Settings::parse(&text).unwrap_err().code(), code);
    }

    #[rstest]
    #[case::equal_min_and_max_distance("min_distance = 10.0", "min_distance = 60.0")]
    #[case::steep_pitch("pitch_degrees = 50.0", "pitch_degrees = 89.9")]
    #[case::small_step("zoom_step = 3.0", "zoom_step = 0.1")]
    fn accepts_values_inside_the_limits(#[case] old: &str, #[case] new: &str) {
        let text = VALID.replacen(old, new, 1);
        assert_ne!(text, VALID, "the case must change the file");

        let result = Settings::parse(&text);

        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn reports_a_missing_file() {
        let error = Settings::load(Path::new("no-such-file.toml")).unwrap_err();

        assert_eq!(error.code(), ErrorCode::Unreadable);
    }

    /// The valid file, then a comment that brings it to `length` bytes.
    fn padded_to(length: u64) -> String {
        let padding = usize::try_from(length).unwrap() - VALID.len();
        format!("{VALID}{}", "#".repeat(padding))
    }

    #[rstest]
    #[case::at_the_limit(padded_to(MAX_FILE_BYTES), None)]
    #[case::one_byte_over(padded_to(MAX_FILE_BYTES + 1), Some(ErrorCode::TooLarge))]
    #[case::cut_inside_a_character(
        format!("{}é", padded_to(MAX_FILE_BYTES)),
        Some(ErrorCode::TooLarge)
    )]
    fn limits_the_file_size(#[case] contents: String, #[case] code: Option<ErrorCode>) {
        let path = temporary_file(&contents);

        let result = Settings::load(&path);
        fs::remove_file(path).unwrap();

        assert_eq!(result.err().map(|error| error.code()), code);
    }

    #[test]
    fn reports_a_file_that_is_not_text_as_unreadable() {
        let path = temporary_file(VALID);
        fs::write(&path, [b'#', 0xff]).unwrap();

        let error = Settings::load(&path).unwrap_err();
        fs::remove_file(path).unwrap();

        assert_eq!(error.code(), ErrorCode::Unreadable);
    }

    fn app_after_pressing(key: KeyCode, file: &str) -> (App, PathBuf) {
        let path = temporary_file(file);
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(key);
        let mut app = App::new();
        app.insert_resource(keys)
            .insert_resource(SettingsPath(path.clone()))
            .insert_resource(Settings::parse(VALID).unwrap())
            .add_systems(Update, reload_settings);
        app.update();
        (app, path)
    }

    #[test]
    fn reload_takes_the_new_map() {
        let changed = VALID.replacen("..~=\n.b~~\n", "..~=\n", 1);
        let (app, path) = app_after_pressing(KeyCode::KeyR, &changed);
        fs::remove_file(path).unwrap();

        let settings = app.world().resource::<Settings>();

        assert_eq!(settings.map.tiles().count(), 4);
    }

    #[test]
    fn a_held_r_reads_the_file_only_once() {
        let (mut app, path) = app_after_pressing(KeyCode::KeyR, VALID);
        fs::write(
            &path,
            VALID.replacen("pan_speed = 20.0", "pan_speed = 5.0", 1),
        )
        .unwrap();
        // `clear` ends the first frame of the press. R stays held.
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();

        app.update();
        fs::remove_file(path).unwrap();

        let settings = app.world().resource::<Settings>();
        assert!((settings.camera.pan_speed - 20.0).abs() < f32::EPSILON);
    }

    #[rstest]
    #[case::good_file_on_r(KeyCode::KeyR, "pan_speed = 5.0", 5.0)]
    #[case::bad_file_on_r(KeyCode::KeyR, "pan_speed = -5.0", 20.0)]
    #[case::other_key(KeyCode::KeyT, "pan_speed = 5.0", 20.0)]
    fn reload_takes_only_a_good_file_on_r(
        #[case] key: KeyCode,
        #[case] line: &str,
        #[case] speed: f32,
    ) {
        let (app, path) = app_after_pressing(key, &VALID.replacen("pan_speed = 20.0", line, 1));
        fs::remove_file(path).unwrap();

        let settings = app.world().resource::<Settings>();

        assert!((settings.camera.pan_speed - speed).abs() < f32::EPSILON);
    }
}
