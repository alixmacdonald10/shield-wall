use bevy::{
    input::mouse::{AccumulatedMouseScroll, MouseScrollPixelsPerLine},
    prelude::*,
};

use crate::settings::{CameraSettings, Settings};

/// Where the camera looks on the ground, from which side and from how far.
#[derive(Component, Debug)]
pub struct CameraRig {
    focus: Vec2,
    yaw: f32,
    distance: f32,
}

impl CameraRig {
    #[must_use]
    pub fn new(distance: f32) -> Self {
        Self {
            focus: Vec2::ZERO,
            yaw: 0.0,
            distance,
        }
    }

    /// Moves the focus. `input.x` is right and `input.y` is forward, as the player sees it.
    pub fn pan(&mut self, input: Vec2, amount: f32, half_extent: Vec2) {
        // Ground directions as (world X, world Z). At zero yaw the camera looks to -Z.
        let (sin, cos) = self.yaw.sin_cos();
        let right = Vec2::new(cos, -sin);
        let forward = Vec2::new(-sin, -cos);
        let step = (right * input.x + forward * input.y).normalize_or_zero() * amount;
        self.focus = (self.focus + step).clamp(-half_extent, half_extent);
    }

    /// Turns the view. A positive angle turns it to the left.
    pub fn turn(&mut self, radians: f32) {
        self.yaw += radians;
    }

    /// Positive steps move the camera closer. The distance stays in the set range.
    pub fn zoom(&mut self, steps: f32, settings: &CameraSettings) {
        self.distance = (self.distance - steps * settings.zoom_step)
            .clamp(settings.min_distance, settings.max_distance);
    }

    #[must_use]
    pub fn transform(&self, pitch_radians: f32) -> Transform {
        let focus = Vec3::new(self.focus.x, 0.0, self.focus.y);
        let (sin, cos) = pitch_radians.sin_cos();
        let offset = Quat::from_rotation_y(self.yaw) * Vec3::new(0.0, sin, cos) * self.distance;
        Transform::from_translation(focus + offset).looking_at(focus, Vec3::Y)
    }
}

pub fn spawn_camera(mut commands: Commands, settings: Res<Settings>) {
    commands.spawn((
        Camera3d::default(),
        CameraRig::new(settings.camera.max_distance),
    ));
}

pub fn control_camera(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    scroll: Res<AccumulatedMouseScroll>,
    pixels_per_line: Res<MouseScrollPixelsPerLine>,
    settings: Res<Settings>,
    camera: Single<(&mut CameraRig, &mut Transform)>,
) {
    let (mut rig, mut transform) = camera.into_inner();
    let axis = |positive, negative| {
        f32::from(i8::from(keys.pressed(positive)) - i8::from(keys.pressed(negative)))
    };
    let seconds = time.delta_secs();
    let camera_settings = &settings.camera;

    rig.turn(
        axis(KeyCode::KeyQ, KeyCode::KeyE)
            * camera_settings.turn_speed_degrees.to_radians()
            * seconds,
    );
    rig.pan(
        Vec2::new(
            axis(KeyCode::KeyD, KeyCode::KeyA),
            axis(KeyCode::KeyW, KeyCode::KeyS),
        ),
        camera_settings.pan_speed * seconds,
        settings.map.half_extent(),
    );
    rig.zoom(scroll.to_lines(&pixels_per_line).delta.y, camera_settings);
    *transform = rig.transform(camera_settings.pitch_degrees.to_radians());
}

#[cfg(test)]
mod tests {
    use std::{
        f32::consts::{FRAC_PI_2, FRAC_PI_4, SQRT_2},
        time::Duration,
    };

    use bevy::input::mouse::MouseScrollUnit;
    use proptest::prelude::*;
    use rstest::rstest;

    use super::*;
    use crate::{
        map::TileMap,
        settings::{
            GiantSettings, StaminaSettings, TerrainSettings, WallSettings, WarbandSettings,
        },
    };

    const SETTINGS: CameraSettings = CameraSettings {
        pan_speed: 20.0,
        turn_speed_degrees: 90.0,
        zoom_step: 3.0,
        min_distance: 10.0,
        max_distance: 60.0,
        pitch_degrees: 50.0,
    };
    const WIDE: Vec2 = Vec2::new(100.0, 100.0);

    fn assert_near(actual: Vec2, expected: Vec2) {
        assert!(actual.abs_diff_eq(expected, 1e-4), "{actual} != {expected}");
    }

    #[rstest]
    #[case::forward_is_away(0.0, Vec2::Y, Vec2::new(0.0, -2.0))]
    #[case::right(0.0, Vec2::X, Vec2::new(2.0, 0.0))]
    #[case::forward_after_a_left_turn(FRAC_PI_2, Vec2::Y, Vec2::new(-2.0, 0.0))]
    #[case::right_after_a_left_turn(FRAC_PI_2, Vec2::X, Vec2::new(0.0, -2.0))]
    #[case::diagonal_is_not_faster(0.0, Vec2::ONE, Vec2::new(SQRT_2, -SQRT_2))]
    #[case::no_input(0.0, Vec2::ZERO, Vec2::ZERO)]
    fn pans_relative_to_the_view(#[case] yaw: f32, #[case] input: Vec2, #[case] focus: Vec2) {
        let mut rig = CameraRig::new(20.0);
        rig.turn(yaw);

        rig.pan(input, 2.0, WIDE);

        assert_near(rig.focus, focus);
    }

    #[test]
    fn stops_at_the_map_edge() {
        let mut rig = CameraRig::new(20.0);

        rig.pan(Vec2::X, 50.0, Vec2::new(4.0, 3.0));
        rig.pan(Vec2::Y, 50.0, Vec2::new(4.0, 3.0));

        assert_near(rig.focus, Vec2::new(4.0, -3.0));
    }

    #[rstest]
    #[case::closer(1.0, 27.0)]
    #[case::further(-1.0, 33.0)]
    #[case::closest(100.0, 10.0)]
    #[case::furthest(-100.0, 60.0)]
    fn zooms_within_the_range(#[case] steps: f32, #[case] distance: f32) {
        let mut rig = CameraRig::new(30.0);

        rig.zoom(steps, &SETTINGS);

        assert!((rig.distance - distance).abs() < 1e-4, "{}", rig.distance);
    }

    #[rstest]
    #[case::sideways(0.0, Vec2::X, Vec3::new(5.0, 0.0, 0.0), Vec2::Y)]
    #[case::forward(0.0, Vec2::Y, Vec3::new(0.0, 0.0, -5.0), Vec2::Y)]
    #[case::turned_left(FRAC_PI_2, Vec2::ZERO, Vec3::ZERO, Vec2::X)]
    #[case::turned_right(-FRAC_PI_2, Vec2::ZERO, Vec3::ZERO, Vec2::NEG_X)]
    fn looks_down_at_the_focus_from_the_set_distance(
        #[case] yaw: f32,
        #[case] input: Vec2,
        #[case] focus: Vec3,
        #[case] side: Vec2,
    ) {
        let mut rig = CameraRig::new(20.0);
        rig.turn(yaw);
        rig.pan(input, 5.0, WIDE);

        let transform = rig.transform(FRAC_PI_4);

        // At 45 degrees the camera is as far out, to `side` in world (X, Z), as it is high.
        let leg = 10.0 * SQRT_2;
        let expected = focus + Vec3::new(side.x * leg, leg, side.y * leg);
        assert!(
            transform.translation.abs_diff_eq(expected, 1e-4),
            "{}",
            transform.translation
        );
        assert!(
            transform
                .forward()
                .abs_diff_eq((focus - transform.translation).normalize(), 1e-4)
        );
    }

    fn app_with_camera(keys: &[KeyCode], scroll: AccumulatedMouseScroll) -> (App, Entity) {
        let mut input = ButtonInput::<KeyCode>::default();
        for key in keys {
            input.press(*key);
        }
        let mut time = Time::<()>::default();
        time.advance_by(Duration::from_millis(500));
        let rows = format!("{}\n", ".".repeat(50)).repeat(50);
        let mut app = App::new();
        app.insert_resource(input)
            .insert_resource(time)
            .insert_resource(scroll)
            .init_resource::<MouseScrollPixelsPerLine>()
            .insert_resource(Settings {
                camera: SETTINGS,
                warband: WarbandSettings {
                    soldiers: 1,
                    speed: 1.0,
                    health: 1.0,
                    damage: 1.0,
                    hit_seconds: 1.0,
                },
                giants: GiantSettings {
                    count: 1,
                    speed: 1.0,
                    health: 1.0,
                    damage: 1.0,
                    reach: 2.0,
                    wind_up_seconds: 1.0,
                    rest_seconds: 1.0,
                    wake_distance: 10.0,
                    knockback: 1.0,
                    back_damage: 2.0,
                },
                terrain: TerrainSettings {
                    bog_speed: 1.0,
                    crossing_speed: 1.0,
                },
                wall: WallSettings {
                    spacing: 1.0,
                    speed: 1.0,
                    front_damage: 0.5,
                    depth_damage: 0.5,
                    hurt_below: 0.4,
                },
                stamina: StaminaSettings {
                    hit_cost: 0.1,
                    wade_cost: 0.1,
                    rest: 0.1,
                    tired_below: 0.3,
                    fit_above: 0.7,
                    exhausted_damage: 2.0,
                },
                map: TileMap::parse(&rows).unwrap(),
            })
            .add_systems(Startup, spawn_camera)
            .add_systems(Update, control_camera);
        app.update();
        let camera = app
            .world_mut()
            .query_filtered::<Entity, With<CameraRig>>()
            .single(app.world())
            .unwrap();
        (app, camera)
    }

    #[rstest]
    #[case::nothing(&[], Vec2::ZERO, 0.0)]
    #[case::w_is_forward(&[KeyCode::KeyW], Vec2::new(0.0, -10.0), 0.0)]
    #[case::s_is_back(&[KeyCode::KeyS], Vec2::new(0.0, 10.0), 0.0)]
    #[case::a_is_left(&[KeyCode::KeyA], Vec2::new(-10.0, 0.0), 0.0)]
    #[case::d_is_right(&[KeyCode::KeyD], Vec2::new(10.0, 0.0), 0.0)]
    #[case::q_turns_left(&[KeyCode::KeyQ], Vec2::ZERO, FRAC_PI_4)]
    #[case::e_turns_right(&[KeyCode::KeyE], Vec2::ZERO, -FRAC_PI_4)]
    #[case::opposite_keys_cancel(&[KeyCode::KeyW, KeyCode::KeyS], Vec2::ZERO, 0.0)]
    fn keys_move_the_camera(#[case] keys: &[KeyCode], #[case] focus: Vec2, #[case] yaw: f32) {
        let (app, camera) = app_with_camera(keys, AccumulatedMouseScroll::default());

        let rig = app.world().get::<CameraRig>(camera).unwrap();

        assert_near(rig.focus, focus);
        assert!((rig.yaw - yaw).abs() < 1e-4, "{}", rig.yaw);
    }

    #[rstest]
    #[case::no_scroll(MouseScrollUnit::Line, 0.0, 60.0)]
    #[case::one_wheel_notch(MouseScrollUnit::Line, 1.0, 57.0)]
    #[case::trackpad_pixels(MouseScrollUnit::Pixel, 100.0, 57.0)]
    fn scroll_zooms_from_the_furthest_start(
        #[case] unit: MouseScrollUnit,
        #[case] amount: f32,
        #[case] distance: f32,
    ) {
        let scroll = AccumulatedMouseScroll {
            unit,
            delta: Vec2::new(0.0, amount),
        };
        let (app, camera) = app_with_camera(&[], scroll);

        let rig = app.world().get::<CameraRig>(camera).unwrap();

        assert!((rig.distance - distance).abs() < 1e-4, "{}", rig.distance);
    }

    #[test]
    fn places_the_camera_with_the_set_pitch() {
        let (app, camera) = app_with_camera(&[], AccumulatedMouseScroll::default());

        let transform = app.world().get::<Transform>(camera).unwrap();

        let (sin, cos) = SETTINGS.pitch_degrees.to_radians().sin_cos();
        let expected = Vec3::new(0.0, sin, cos) * SETTINGS.max_distance;
        assert!(transform.translation.abs_diff_eq(expected, 1e-4));
    }

    /// Swaps in a map that is 8 tiles wide and 6 deep, with a shorter furthest distance.
    fn shrink_the_map(app: &mut App) {
        let rows = format!("{}\n", ".".repeat(8)).repeat(6);
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.map = TileMap::parse(&rows).unwrap();
        settings.camera.max_distance = 30.0;
        app.update();
    }

    #[rstest]
    #[case::far_right_corner(&[KeyCode::KeyW, KeyCode::KeyD], Vec2::new(4.0, -3.0))]
    #[case::near_left_corner(&[KeyCode::KeyS, KeyCode::KeyA], Vec2::new(-4.0, 3.0))]
    fn keys_and_a_reload_keep_the_camera_in_range(#[case] keys: &[KeyCode], #[case] corner: Vec2) {
        let (mut app, camera) = app_with_camera(keys, AccumulatedMouseScroll::default());

        shrink_the_map(&mut app);

        let rig = app.world().get::<CameraRig>(camera).unwrap();
        assert_near(rig.focus, corner);
        assert!((rig.distance - 30.0).abs() < 1e-4, "{}", rig.distance);
    }

    proptest! {
        #[test]
        fn the_focus_never_leaves_the_map(
            moves in prop::collection::vec((-1.0..1.0_f32, -1.0..1.0_f32, -7.0..7.0_f32), 0..20)
        ) {
            let half = Vec2::new(4.0, 3.0);
            let mut rig = CameraRig::new(20.0);

            for (x, y, yaw) in moves {
                rig.turn(yaw);
                rig.pan(Vec2::new(x, y), 5.0, half);

                prop_assert!(rig.focus.abs().cmple(half).all());
            }
        }
    }
}
