//! The mouse: left selects, right moves.

use bevy::{prelude::*, window::PrimaryWindow};

use crate::{
    settings::Settings,
    soldier::{SOLDIER_HEIGHT, Selected, Soldier, order_move},
};

/// A press that moves less than this, in window pixels, is a click and not a drag.
const DRAG_PIXELS: f32 = 6.0;
/// How far from a soldier a click still hits it, in tiles.
const CLICK_REACH: f32 = 0.6;

/// The left press that is going on: where it started and where the pointer is, in window pixels.
#[derive(Resource, Default)]
pub struct Drag(Option<(Vec2, Vec2)>);

impl Drag {
    /// The box to select in, once the pointer is far enough from the start.
    #[must_use]
    pub fn area(&self) -> Option<Rect> {
        let (start, current) = self.0?;
        (start.distance(current) >= DRAG_PIXELS).then(|| Rect::from_corners(start, current))
    }
}

pub fn select(
    mut commands: Commands,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform)>,
    soldiers: Query<(Entity, &Soldier)>,
    mut drag: ResMut<Drag>,
) {
    let cursor = window.cursor_position();
    if mouse.just_pressed(MouseButton::Left) {
        drag.0 = cursor.map(|start| (start, start));
    }
    if let (Some((_, current)), Some(cursor)) = (&mut drag.0, cursor) {
        *current = cursor;
    }
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let area = drag.area();
    let Some((_, released)) = drag.0.take() else {
        return;
    };

    let (camera, view) = *camera;
    let chosen: Vec<Entity> = if let Some(area) = area {
        soldiers
            .iter()
            .filter(|(_, soldier)| {
                let body = Vec3::new(soldier.position.x, SOLDIER_HEIGHT / 2.0, soldier.position.y);
                camera
                    .world_to_viewport(view, body)
                    .is_ok_and(|shown| area.contains(shown))
            })
            .map(|(entity, _)| entity)
            .collect()
    } else {
        point_under(camera, view, released, SOLDIER_HEIGHT / 2.0)
            .and_then(|point| {
                soldiers
                    .iter()
                    .map(|(entity, soldier)| (entity, soldier.position.distance(point)))
                    .filter(|&(_, distance)| distance <= CLICK_REACH)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
            })
            .map(|(entity, _)| entity)
            .into_iter()
            .collect()
    };
    for (entity, _) in &soldiers {
        commands.entity(entity).remove::<Selected>();
    }
    for entity in chosen {
        commands.entity(entity).insert(Selected);
    }
}

/// Sends the selected soldiers to the ground under the pointer when the right button lifts.
pub fn order(
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform)>,
    settings: Res<Settings>,
    mut selected: Query<&mut Soldier, With<Selected>>,
) {
    if !mouse.just_released(MouseButton::Right) {
        return;
    }
    let (camera, view) = *camera;
    let Some(target) = window
        .cursor_position()
        .and_then(|cursor| point_under(camera, view, cursor, 0.0))
    else {
        return;
    };
    let mut chosen: Vec<_> = selected.iter_mut().collect();
    order_move(
        &settings.map,
        &settings.terrain,
        chosen.iter_mut().map(|soldier| &mut **soldier),
        target,
    );
}

/// Where the pointer meets the flat plane at `height`, as (world X, world Z).
fn point_under(camera: &Camera, view: &GlobalTransform, cursor: Vec2, height: f32) -> Option<Vec2> {
    let ray = camera.viewport_to_world(view, cursor).ok()?;
    let point = ray.plane_intersection_point(Vec3::Y * height, InfinitePlane3d::new(Vec3::Y))?;
    Some(point.xz())
}

#[cfg(test)]
mod tests {
    use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};
    use rstest::rstest;

    use super::*;
    use crate::{camera::CameraRig, map::TileMap};

    const LEFT: Vec2 = Vec2::new(-3.0, 0.0);
    const MIDDLE: Vec2 = Vec2::new(0.0, 0.0);
    const RIGHT: Vec2 = Vec2::new(3.0, 0.0);

    fn test_camera() -> (Camera, GlobalTransform) {
        let projection = PerspectiveProjection {
            aspect_ratio: 16.0 / 9.0,
            ..default()
        };
        let camera = Camera {
            computed: ComputedCameraValues {
                clip_from_view: projection.get_clip_from_view(),
                target_info: Some(RenderTargetInfo {
                    physical_size: UVec2::new(1280, 720),
                    scale_factor: 1.0,
                }),
                ..default()
            },
            ..default()
        };
        let transform = CameraRig::new(20.0).transform(50_f32.to_radians());
        (camera, transform.into())
    }

    /// Where a point of the ground plane, at a height, shows in the window.
    fn on_screen(point: Vec2, height: f32) -> Vec2 {
        let (camera, transform) = test_camera();
        camera
            .world_to_viewport(&transform, Vec3::new(point.x, height, point.y))
            .unwrap()
    }

    /// The middle of a soldier that stands at the point.
    fn body(point: Vec2) -> Vec2 {
        on_screen(point, SOLDIER_HEIGHT / 2.0)
    }

    fn app() -> (App, [Entity; 3]) {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.map = TileMap::parse(&"..........\n".repeat(10)).unwrap();
        let mut app = App::new();
        app.insert_resource(settings)
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Drag>()
            .add_systems(Update, (select, order).chain());
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.world_mut().spawn(test_camera());
        let soldiers =
            [LEFT, MIDDLE, RIGHT].map(|position| app.world_mut().spawn(Soldier::at(position)).id());
        (app, soldiers)
    }

    fn point_at(app: &mut App, cursor: Vec2) {
        app.world_mut()
            .query::<&mut Window>()
            .single_mut(app.world_mut())
            .unwrap()
            .set_cursor_position(Some(cursor));
    }

    /// One frame in which the button goes down or up, with the pointer at `cursor`.
    fn frame(app: &mut App, cursor: Vec2, button: MouseButton, down: bool) {
        point_at(app, cursor);
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        if down {
            mouse.press(button);
        } else {
            mouse.release(button);
        }
        app.update();
    }

    fn drag(app: &mut App, from: Vec2, to: Vec2) {
        frame(app, from, MouseButton::Left, true);
        frame(app, to, MouseButton::Left, true);
        frame(app, to, MouseButton::Left, false);
    }

    fn selected(app: &App, soldiers: [Entity; 3]) -> [bool; 3] {
        soldiers.map(|soldier| app.world().get::<Selected>(soldier).is_some())
    }

    fn moving(app: &App, soldiers: [Entity; 3]) -> [bool; 3] {
        soldiers.map(|soldier| {
            !app.world()
                .get::<Soldier>(soldier)
                .unwrap()
                .route
                .is_empty()
        })
    }

    #[rstest]
    #[case::a_soldier(body(MIDDLE), [false, true, false])]
    #[case::the_head_of_a_soldier(on_screen(RIGHT, SOLDIER_HEIGHT), [false, false, true])]
    #[case::the_feet_of_a_soldier(on_screen(LEFT, 0.0), [true, false, false])]
    #[case::empty_ground(body(Vec2::new(0.0, 3.0)), [false, false, false])]
    fn a_click_selects_only_the_soldier_under_the_pointer(
        #[case] cursor: Vec2,
        #[case] expected: [bool; 3],
    ) {
        let (mut app, soldiers) = app();
        drag(&mut app, body(LEFT), body(LEFT));

        drag(&mut app, cursor, cursor);

        assert_eq!(selected(&app, soldiers), expected);
    }

    #[rstest]
    #[case::two_from_one_corner(Vec2::new(-4.0, -1.0), Vec2::new(1.0, 1.0), [true, true, false])]
    #[case::two_from_the_other_corner(Vec2::new(1.0, 1.0), Vec2::new(-4.0, -1.0), [true, true, false])]
    #[case::around_no_one(Vec2::new(-2.0, 1.0), Vec2::new(-1.0, 3.0), [false, false, false])]
    fn a_drag_selects_the_soldiers_in_the_box(
        #[case] from: Vec2,
        #[case] to: Vec2,
        #[case] expected: [bool; 3],
    ) {
        let (mut app, soldiers) = app();
        drag(&mut app, body(RIGHT), body(RIGHT));

        drag(&mut app, body(from), body(to));

        assert_eq!(selected(&app, soldiers), expected);
    }

    #[rstest]
    #[case::no_press(None, None)]
    #[case::a_small_move(Some((Vec2::ZERO, Vec2::new(5.0, 0.0))), None)]
    #[case::a_drag(
        Some((Vec2::new(10.0, 2.0), Vec2::new(4.0, 2.0))),
        Some(Rect::new(4.0, 2.0, 10.0, 2.0))
    )]
    fn a_press_is_a_box_only_after_the_pointer_moves(
        #[case] press: Option<(Vec2, Vec2)>,
        #[case] area: Option<Rect>,
    ) {
        assert_eq!(Drag(press).area(), area);
    }

    #[test]
    fn a_right_click_moves_only_the_selected_soldiers_when_it_lifts() {
        let (mut app, soldiers) = app();
        drag(&mut app, body(LEFT), body(LEFT));
        let target = Vec2::new(1.0, 3.0);

        frame(&mut app, on_screen(target, 0.0), MouseButton::Right, true);
        assert_eq!(moving(&app, soldiers), [false; 3]);
        frame(&mut app, on_screen(target, 0.0), MouseButton::Right, false);

        assert_eq!(moving(&app, soldiers), [true, false, false]);
        let route = &app.world().get::<Soldier>(soldiers[0]).unwrap().route;
        assert!(route.back().unwrap().abs_diff_eq(target, 1e-3), "{route:?}");
    }
}
