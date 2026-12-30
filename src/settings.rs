use std::{
    fs::File,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use serde::Deserialize;

use crate::{
    error::SettingsError,
    map::{BODY_RADIUS, Tile, TileMap},
};

const MAX_FILE_BYTES: u64 = 64 * 1024;
const MAX_SOLDIERS: u16 = 200;
const MAX_SOLDIER_SPEED: f32 = 20.0;
const MAX_WALL_SPACING: f32 = 2.0;
const MAX_GIANTS: u16 = 20;
/// Shorter than this, and a giant cannot start a swing at a soldier who touches it.
const MIN_GIANT_REACH: f32 = 1.2;
const MAX_GIANT_REACH: f32 = 5.0;
const MAX_KNOCKBACK: f32 = 10.0;
const MAX_BACK_DAMAGE: f32 = 10.0;
const MAX_EXHAUSTED_DAMAGE: f32 = 10.0;
/// A giant sleeps at least this far off, so that no one can hit it before it wakes.
const MIN_WAKE_DISTANCE: f32 = 2.0;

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
        all_valid(&[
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
        ])
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarbandSettings {
    pub soldiers: u16,
    pub speed: f32,
    pub health: f32,
    /// The health that one hit takes from a giant.
    pub damage: f32,
    /// The time from one hit to the next.
    pub hit_seconds: f32,
}

impl WarbandSettings {
    fn validate(&self) -> Result<(), SettingsError> {
        all_valid(&[
            (
                "warband.soldiers",
                (1..=MAX_SOLDIERS).contains(&self.soldiers),
            ),
            (
                "warband.speed",
                positive(self.speed) && self.speed <= MAX_SOLDIER_SPEED,
            ),
            ("warband.health", positive(self.health)),
            ("warband.damage", positive(self.damage)),
            ("warband.hit_seconds", positive(self.hit_seconds)),
        ])
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GiantSettings {
    pub count: u16,
    pub speed: f32,
    pub health: f32,
    /// The health that one swing takes from each soldier in front.
    pub damage: f32,
    /// How far from the middle of the giant a swing reaches.
    pub reach: f32,
    /// The time from the start of a swing until it lands.
    pub wind_up_seconds: f32,
    /// The time after a swing before the giant walks again.
    pub rest_seconds: f32,
    /// A soldier this close to a giant wakes all of them.
    pub wake_distance: f32,
    /// How far a swing throws a soldier who is not braced. 0 is not at all.
    pub knockback: f32,
    /// A hit from behind does this many times the damage.
    pub back_damage: f32,
}

impl GiantSettings {
    fn validate(&self, run_speed: f32) -> Result<(), SettingsError> {
        all_valid(&[
            ("giants.count", (1..=MAX_GIANTS).contains(&self.count)),
            // Not faster than a run, which sets the length of a movement step.
            (
                "giants.speed",
                positive(self.speed) && self.speed <= run_speed,
            ),
            ("giants.health", positive(self.health)),
            ("giants.damage", positive(self.damage)),
            (
                "giants.reach",
                (MIN_GIANT_REACH..=MAX_GIANT_REACH).contains(&self.reach),
            ),
            ("giants.wind_up_seconds", positive(self.wind_up_seconds)),
            ("giants.rest_seconds", positive(self.rest_seconds)),
            (
                "giants.wake_distance",
                positive(self.wake_distance) && self.wake_distance >= MIN_WAKE_DISTANCE,
            ),
            (
                "giants.knockback",
                (0.0..=MAX_KNOCKBACK).contains(&self.knockback),
            ),
            (
                "giants.back_damage",
                (1.0..=MAX_BACK_DAMAGE).contains(&self.back_damage),
            ),
        ])
    }
}

/// How fast a soldier is on slow ground, as a part of the normal speed.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerrainSettings {
    pub bog_speed: f32,
    pub crossing_speed: f32,
}

impl TerrainSettings {
    /// The part of the normal speed that a soldier keeps at the point. Off the map counts as grass.
    #[must_use]
    pub fn speed_at(&self, map: &TileMap, point: Vec2) -> f32 {
        map.tile_at(point)
            .map_or(1.0, |tile| self.speed_factor(tile))
    }

    fn speed_factor(&self, tile: Tile) -> f32 {
        match tile {
            Tile::Bog => self.bog_speed,
            Tile::Ford => self.crossing_speed,
            Tile::Grass | Tile::DeepWater => 1.0,
        }
    }

    fn validate(&self) -> Result<(), SettingsError> {
        all_valid(&[
            ("terrain.bog_speed", part(self.bog_speed)),
            ("terrain.crossing_speed", part(self.crossing_speed)),
        ])
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WallSettings {
    /// The distance between the middles of two soldiers side by side or front to back.
    pub spacing: f32,
    /// The speed of a soldier who has reached their wall.
    pub speed: f32,
    /// The part of a swing that gets through the shields from the front.
    pub front_damage: f32,
    /// Each soldier more in a column cuts that to this part again.
    pub depth_damage: f32,
    /// With less than this part of their health, a soldier goes to the back.
    pub hurt_below: f32,
}

impl WallSettings {
    /// The part of a swing from the front that gets through to a soldier in a column `depth` deep.
    #[must_use]
    pub fn let_through(&self, depth: u16) -> f32 {
        self.front_damage * self.depth_damage.powi(i32::from(depth) - 1)
    }

    fn validate(&self, run_speed: f32) -> Result<(), SettingsError> {
        all_valid(&[
            // Closer than two bodies, and the soldiers push each other for ever.
            (
                "wall.spacing",
                (2.0 * BODY_RADIUS..=MAX_WALL_SPACING).contains(&self.spacing),
            ),
            // Not faster than a run, which sets the length of a movement step.
            (
                "wall.speed",
                positive(self.speed) && self.speed <= run_speed,
            ),
            ("wall.front_damage", part(self.front_damage)),
            ("wall.depth_damage", part(self.depth_damage)),
            ("wall.hurt_below", (0.0..=1.0).contains(&self.hurt_below)),
        ])
    }
}

/// Costs and rest are parts of the whole stamina of a soldier.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaminaSettings {
    /// What one hit uses.
    pub hit_cost: f32,
    /// What each second of walking in bog or the crossing uses.
    pub wade_cost: f32,
    /// What each second out of the fight gives back.
    pub rest: f32,
    /// With less than this left, a soldier is tired.
    pub tired_below: f32,
    /// A tired soldier is fit again with this much.
    pub fit_above: f32,
    /// A tired soldier takes this many times the damage.
    pub exhausted_damage: f32,
}

impl StaminaSettings {
    fn validate(&self) -> Result<(), SettingsError> {
        let share = |value: f32| (0.0..=1.0).contains(&value);
        all_valid(&[
            ("stamina.hit_cost", share(self.hit_cost)),
            ("stamina.wade_cost", share(self.wade_cost)),
            ("stamina.rest", share(self.rest)),
            ("stamina.tired_below", share(self.tired_below)),
            // Equal marks would make a soldier tired and fit by turns.
            (
                "stamina.fit_above",
                share(self.fit_above) && self.fit_above > self.tired_below,
            ),
            (
                "stamina.exhausted_damage",
                (1.0..=MAX_EXHAUSTED_DAMAGE).contains(&self.exhausted_damage),
            ),
        ])
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsFile {
    camera: CameraSettings,
    warband: WarbandSettings,
    giants: GiantSettings,
    terrain: TerrainSettings,
    wall: WallSettings,
    stamina: StaminaSettings,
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
    pub warband: WarbandSettings,
    pub giants: GiantSettings,
    pub terrain: TerrainSettings,
    pub wall: WallSettings,
    pub stamina: StaminaSettings,
    pub map: TileMap,
}

impl Settings {
    /// # Errors
    /// Returns an error when the text is not valid TOML, has an unknown or missing key, or has a bad value.
    pub fn parse(text: &str) -> Result<Self, SettingsError> {
        let file: SettingsFile = toml::from_str(text)?;
        file.camera.validate()?;
        file.warband.validate()?;
        file.giants.validate(file.warband.speed)?;
        file.terrain.validate()?;
        file.wall.validate(file.warband.speed)?;
        file.stamina.validate()?;
        Ok(Self {
            camera: file.camera,
            warband: file.warband,
            giants: file.giants,
            terrain: file.terrain,
            wall: file.wall,
            stamina: file.stamina,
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

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

/// More than 0, at most 1.
fn part(value: f32) -> bool {
    positive(value) && value <= 1.0
}

/// # Errors
/// Returns `BadValue` with the name of the first field that is not valid.
fn all_valid(checks: &[(&'static str, bool)]) -> Result<(), SettingsError> {
    match checks.iter().find(|(_, valid)| !valid) {
        Some(&(field, _)) => Err(SettingsError::BadValue { field }),
        None => Ok(()),
    }
}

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

[warband]
soldiers = 30
speed = 3.0
health = 100.0
damage = 10.0
hit_seconds = 1.0

[giants]
count = 3
speed = 2.0
health = 800.0
damage = 40.0
reach = 1.8
wind_up_seconds = 1.25
rest_seconds = 1.5
wake_distance = 10.5
knockback = 1.5
back_damage = 2.0

[terrain]
bog_speed = 0.4
crossing_speed = 0.6

[wall]
spacing = 0.65
speed = 1.5
front_damage = 0.4
depth_damage = 0.5
hurt_below = 0.4

[stamina]
hit_cost = 0.05
wade_cost = 0.05
rest = 0.05
tired_below = 0.3
fit_above = 0.7
exhausted_damage = 3.0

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

    #[rstest]
    #[case::grass(Tile::Grass, 1.0)]
    #[case::bog(Tile::Bog, 0.4)]
    #[case::crossing(Tile::Ford, 0.6)]
    fn slows_a_soldier_on_slow_ground(#[case] tile: Tile, #[case] factor: f32) {
        let settings = Settings::parse(VALID).unwrap();

        assert!((settings.terrain.speed_factor(tile) - factor).abs() < f32::EPSILON);
    }

    #[rstest]
    #[case::in_bog(Vec2::new(-0.5, 0.5), 0.4)]
    #[case::off_the_map(Vec2::new(9.0, 0.0), 1.0)]
    fn gives_the_speed_of_the_ground_under_a_point(#[case] point: Vec2, #[case] factor: f32) {
        let settings = Settings::parse(VALID).unwrap();

        let speed = settings.terrain.speed_at(&settings.map, point);

        assert!((speed - factor).abs() < f32::EPSILON);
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
    #[case::no_soldiers("soldiers = 30", "soldiers = 0", ErrorCode::BadValue)]
    #[case::too_many_soldiers("soldiers = 30", "soldiers = 201", ErrorCode::BadValue)]
    #[case::negative_soldiers("soldiers = 30", "soldiers = -1", ErrorCode::Syntax)]
    #[case::zero_soldier_speed("\nspeed = 3.0", "\nspeed = 0.0", ErrorCode::BadValue)]
    #[case::too_fast("\nspeed = 3.0", "\nspeed = 20.1", ErrorCode::BadValue)]
    #[case::soldier_speed_not_a_number("\nspeed = 3.0", "\nspeed = nan", ErrorCode::BadValue)]
    #[case::zero_bog_speed("bog_speed = 0.4", "bog_speed = 0.0", ErrorCode::BadValue)]
    #[case::bog_faster_than_grass("bog_speed = 0.4", "bog_speed = 1.1", ErrorCode::BadValue)]
    #[case::zero_crossing_speed(
        "crossing_speed = 0.6",
        "crossing_speed = 0.0",
        ErrorCode::BadValue
    )]
    #[case::fast_crossing("crossing_speed = 0.6", "crossing_speed = inf", ErrorCode::BadValue)]
    #[case::unknown_warband_key("[warband]", "[warband]\nextra = 1", ErrorCode::Syntax)]
    #[case::unknown_terrain_key("[terrain]", "[terrain]\nextra = 1", ErrorCode::Syntax)]
    #[case::wall_too_tight("spacing = 0.65", "spacing = 0.59", ErrorCode::BadValue)]
    #[case::wall_too_loose("spacing = 0.65", "spacing = 2.1", ErrorCode::BadValue)]
    #[case::wall_spacing_not_a_number("spacing = 0.65", "spacing = nan", ErrorCode::BadValue)]
    #[case::zero_wall_speed("speed = 1.5", "speed = 0.0", ErrorCode::BadValue)]
    #[case::wall_faster_than_a_run("speed = 1.5", "speed = 3.1", ErrorCode::BadValue)]
    #[case::wall_speed_not_a_number("speed = 1.5", "speed = nan", ErrorCode::BadValue)]
    #[case::unknown_wall_key("[wall]", "[wall]\nextra = 1", ErrorCode::Syntax)]
    #[case::no_health("health = 100.0", "health = 0.0", ErrorCode::BadValue)]
    #[case::soldier_damage_not_a_number("damage = 10.0", "damage = nan", ErrorCode::BadValue)]
    #[case::no_time_between_hits("hit_seconds = 1.0", "hit_seconds = 0.0", ErrorCode::BadValue)]
    #[case::no_giants("count = 3", "count = 0", ErrorCode::BadValue)]
    #[case::too_many_giants("count = 3", "count = 21", ErrorCode::BadValue)]
    #[case::zero_giant_speed("speed = 2.0", "speed = 0.0", ErrorCode::BadValue)]
    #[case::giant_faster_than_a_run("speed = 2.0", "speed = 3.1", ErrorCode::BadValue)]
    #[case::no_giant_health("health = 800.0", "health = -1.0", ErrorCode::BadValue)]
    #[case::endless_giant_damage("damage = 40.0", "damage = inf", ErrorCode::BadValue)]
    #[case::reach_too_short("reach = 1.8", "reach = 1.1", ErrorCode::BadValue)]
    #[case::reach_too_long("reach = 1.8", "reach = 5.1", ErrorCode::BadValue)]
    #[case::no_wind_up("wind_up_seconds = 1.25", "wind_up_seconds = 0.0", ErrorCode::BadValue)]
    #[case::no_rest("rest_seconds = 1.5", "rest_seconds = -1.5", ErrorCode::BadValue)]
    #[case::wake_too_close("wake_distance = 10.5", "wake_distance = 1.9", ErrorCode::BadValue)]
    #[case::wake_never_ends("wake_distance = 10.5", "wake_distance = inf", ErrorCode::BadValue)]
    #[case::unknown_giant_key("[giants]", "[giants]\nextra = 1", ErrorCode::Syntax)]
    #[case::shields_that_stop_all("front_damage = 0.4", "front_damage = 0.0", ErrorCode::BadValue)]
    #[case::shields_that_add_damage(
        "front_damage = 0.4",
        "front_damage = 1.1",
        ErrorCode::BadValue
    )]
    #[case::depth_that_stops_all("depth_damage = 0.5", "depth_damage = 0.0", ErrorCode::BadValue)]
    #[case::depth_that_adds_damage("depth_damage = 0.5", "depth_damage = 1.1", ErrorCode::BadValue)]
    #[case::knockback_to_the_front("knockback = 1.5", "knockback = -0.1", ErrorCode::BadValue)]
    #[case::knockback_too_far("knockback = 1.5", "knockback = 10.1", ErrorCode::BadValue)]
    #[case::knockback_not_a_number("knockback = 1.5", "knockback = nan", ErrorCode::BadValue)]
    #[case::a_back_hit_that_is_weak("back_damage = 2.0", "back_damage = 0.9", ErrorCode::BadValue)]
    #[case::a_back_hit_too_hard("back_damage = 2.0", "back_damage = 10.1", ErrorCode::BadValue)]
    #[case::hurt_below_nothing("hurt_below = 0.4", "hurt_below = -0.1", ErrorCode::BadValue)]
    #[case::hurt_above_full("hurt_below = 0.4", "hurt_below = 1.1", ErrorCode::BadValue)]
    #[case::a_hit_that_gives_stamina("hit_cost = 0.05", "hit_cost = -0.1", ErrorCode::BadValue)]
    #[case::wading_costs_too_much("wade_cost = 0.05", "wade_cost = 1.1", ErrorCode::BadValue)]
    #[case::rest_not_a_number("rest = 0.05", "rest = nan", ErrorCode::BadValue)]
    #[case::never_tired_mark("tired_below = 0.3", "tired_below = -0.1", ErrorCode::BadValue)]
    #[case::fit_above_full("fit_above = 0.7", "fit_above = 1.1", ErrorCode::BadValue)]
    #[case::fit_at_the_tired_mark("fit_above = 0.7", "fit_above = 0.3", ErrorCode::BadValue)]
    #[case::exhaustion_that_protects(
        "exhausted_damage = 3.0",
        "exhausted_damage = 0.9",
        ErrorCode::BadValue
    )]
    #[case::exhaustion_too_hard(
        "exhausted_damage = 3.0",
        "exhausted_damage = 10.1",
        ErrorCode::BadValue
    )]
    #[case::no_stamina_key("rest = 0.05\n", "", ErrorCode::Syntax)]
    fn rejects_a_bad_file(#[case] old: &str, #[case] new: &str, #[case] code: ErrorCode) {
        let text = VALID.replacen(old, new, 1);
        assert_ne!(text, VALID, "the case must change the file");

        assert_eq!(Settings::parse(&text).unwrap_err().code(), code);
    }

    #[rstest]
    #[case::no_one_goes_back_for_wounds("hurt_below = 0.4", "hurt_below = 0.0")]
    #[case::hits_that_tire_no_one("hit_cost = 0.05", "hit_cost = 0.0")]
    #[case::no_rest("rest = 0.05", "rest = 0.0")]
    #[case::exhaustion_without_harm("exhausted_damage = 3.0", "exhausted_damage = 1.0")]
    #[case::equal_min_and_max_distance("min_distance = 10.0", "min_distance = 60.0")]
    #[case::steep_pitch("pitch_degrees = 50.0", "pitch_degrees = 89.9")]
    #[case::small_step("zoom_step = 3.0", "zoom_step = 0.1")]
    #[case::one_soldier("soldiers = 30", "soldiers = 1")]
    #[case::most_soldiers("soldiers = 30", "soldiers = 200")]
    #[case::fastest("\nspeed = 3.0", "\nspeed = 20.0")]
    #[case::no_slowing("bog_speed = 0.4", "bog_speed = 1.0")]
    #[case::shields_touching("spacing = 0.65", "spacing = 0.6")]
    #[case::widest_wall("spacing = 0.65", "spacing = 2.0")]
    #[case::wall_as_fast_as_a_run("speed = 1.5", "speed = 3.0")]
    #[case::one_giant("count = 3", "count = 1")]
    #[case::most_giants("count = 3", "count = 20")]
    #[case::giant_as_fast_as_a_run("speed = 2.0", "speed = 3.0")]
    #[case::shortest_reach("reach = 1.8", "reach = 1.2")]
    #[case::longest_reach("reach = 1.8", "reach = 5.0")]
    #[case::closest_wake("wake_distance = 10.5", "wake_distance = 2.0")]
    #[case::no_shield_protection("front_damage = 0.4", "front_damage = 1.0")]
    #[case::no_depth_protection("depth_damage = 0.5", "depth_damage = 1.0")]
    #[case::no_knockback("knockback = 1.5", "knockback = 0.0")]
    #[case::furthest_knockback("knockback = 1.5", "knockback = 10.0")]
    #[case::no_back_bonus("back_damage = 2.0", "back_damage = 1.0")]
    #[case::hardest_back_hit("back_damage = 2.0", "back_damage = 10.0")]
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
    #[case::good_file_on_r(KeyCode::KeyR, "pan_speed = 5.0", 5.0, true)]
    #[case::bad_file_on_r(KeyCode::KeyR, "pan_speed = -5.0", 20.0, false)]
    #[case::other_key(KeyCode::KeyT, "pan_speed = 5.0", 20.0, false)]
    fn reload_takes_only_a_good_file_on_r(
        #[case] key: KeyCode,
        #[case] line: &str,
        #[case] speed: f32,
        #[case] restarts: bool,
    ) {
        let (app, path) = app_after_pressing(key, &VALID.replacen("pan_speed = 20.0", line, 1));
        fs::remove_file(path).unwrap();

        let settings = app.world().resource::<Settings>();

        assert!((settings.camera.pan_speed - speed).abs() < f32::EPSILON);
        // The warband restarts when the settings are marked as changed.
        let settings = app.world().resource_ref::<Settings>();
        assert_eq!(settings.last_changed() != settings.added(), restarts);
    }
}
