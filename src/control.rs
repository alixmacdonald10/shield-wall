//! The mouse and the cancel key: left selects, right moves, attacks or draws a shield wall, X stops.

use bevy::{
    ecs::{schedule::ScheduleConfigs, system::ScheduleSystem},
    prelude::*,
    shape::{Aabb3d, RayCast3d},
    window::PrimaryWindow,
};

use crate::{
    attack::{Attacking, order_attack},
    giant::{GIANT_HEIGHT, GIANT_RADIUS, Giant, giant_centre},
    map::TileMap,
    settings::Settings,
    soldier::{SOLDIER_HEIGHT, SOLDIER_WIDTH, Selected, Soldier, body_centre},
    wall::{InWall, MIN_WALL, Post, StandingWalls, order_to_point, order_wall},
};

/// A press that moves less than this, in window pixels, is a click and not a drag.
const DRAG_PIXELS: f32 = 6.0;
/// How much wider than its box a soldier is to a click, on each side, in tiles.
const CLICK_PAD: f32 = 0.1;
/// The same for a giant: its face juts out this far, and a turned box reaches this far at a corner.
const GIANT_CLICK_PAD: f32 = 0.2;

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

/// The right press that is going on.
#[derive(Resource, Default)]
pub struct RightDrag {
    /// Where the press started, in window pixels and on the ground. The camera can move under it.
    press: Option<(Vec2, Vec2)>,
    line: Option<(Vec2, Vec2)>,
}

impl RightDrag {
    /// The line of a wall on the ground, once the pointer is far enough from the start.
    #[must_use]
    pub fn line(&self) -> Option<(Vec2, Vec2)> {
        self.line
    }
}

/// The mouse and key systems of each frame, in the order that they need: a tap is a press and a
/// release in one frame, so the press is read first.
pub fn input_systems() -> ScheduleConfigs<ScheduleSystem> {
    (track_drag, track_right_drag, select, cancel, order).chain()
}

/// Follows the right press and the pointer.
pub fn track_right_drag(
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform)>,
    mut drag: ResMut<RightDrag>,
) {
    let (camera, view) = *camera;
    let cursor = window.cursor_position();
    if mouse.just_pressed(MouseButton::Right) {
        drag.press = cursor.and_then(|pixels| Some((pixels, ground_under(camera, view, pixels)?)));
        drag.line = None;
    }
    if let (Some((pixels, start)), Some(cursor)) = (drag.press, cursor) {
        let far = pixels.distance(cursor) >= DRAG_PIXELS;
        drag.line = ground_under(camera, view, cursor)
            .filter(|_| far)
            .map(|end| (start, end));
    }
}

/// Follows the left press and the pointer.
pub fn track_drag(
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    mut drag: ResMut<Drag>,
) {
    let cursor = window.cursor_position();
    if mouse.just_pressed(MouseButton::Left) {
        drag.0 = cursor.map(|start| (start, start));
    }
    if let (Some((_, current)), Some(cursor)) = (&mut drag.0, cursor) {
        *current = cursor;
    }
}

/// Replaces the selection when the left button lifts.
pub fn select(
    mut commands: Commands,
    mouse: Res<ButtonInput<MouseButton>>,
    camera: Single<(&Camera, &GlobalTransform)>,
    settings: Res<Settings>,
    soldiers: Query<(Entity, &Soldier)>,
    mut drag: ResMut<Drag>,
) {
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let area = drag.area();
    let Some((_, released)) = drag.0.take() else {
        return;
    };

    let (camera, view) = *camera;
    let chosen: Vec<Entity> = match area {
        Some(area) => in_box(camera, view, area, &settings.map, &soldiers),
        None => camera
            .viewport_to_world(view, released)
            .ok()
            .and_then(|ray| under_pointer(ray, &settings.map, &soldiers))
            .into_iter()
            .collect(),
    };
    for (entity, _) in &soldiers {
        commands.entity(entity).remove::<Selected>();
    }
    for entity in chosen {
        commands.entity(entity).insert(Selected);
    }
}

/// The soldiers that show inside the box.
fn in_box(
    camera: &Camera,
    view: &GlobalTransform,
    area: Rect,
    map: &TileMap,
    soldiers: &Query<(Entity, &Soldier)>,
) -> Vec<Entity> {
    soldiers
        .iter()
        .filter(|(_, soldier)| {
            camera
                .world_to_viewport(view, body_centre(map, soldier.position))
                .is_ok_and(|shown| area.contains(shown))
        })
        .map(|(entity, _)| entity)
        .collect()
}

/// The soldier whose box the pointer ray meets first.
fn under_pointer(
    ray: Ray3d,
    map: &TileMap,
    soldiers: &Query<(Entity, &Soldier)>,
) -> Option<Entity> {
    let half_width = SOLDIER_WIDTH / 2.0 + CLICK_PAD;
    let half_size = Vec3::new(half_width, SOLDIER_HEIGHT / 2.0, half_width);
    let boxes = soldiers.iter().map(|(entity, soldier)| {
        let solid = Aabb3d::new(body_centre(map, soldier.position), half_size);
        (entity, solid)
    });
    first_hit(ray, boxes)
}

/// The giant whose box the pointer ray meets first.
fn giant_under(ray: Ray3d, map: &TileMap, giants: &Query<(Entity, &Giant)>) -> Option<Entity> {
    let half_size = Vec3::new(GIANT_RADIUS, GIANT_HEIGHT / 2.0, GIANT_RADIUS) + GIANT_CLICK_PAD;
    let boxes = giants.iter().map(|(entity, giant)| {
        let solid = Aabb3d::new(giant_centre(map, giant.position), half_size);
        (entity, solid)
    });
    first_hit(ray, boxes)
}

/// The owner of the box that the ray meets first.
fn first_hit(ray: Ray3d, boxes: impl Iterator<Item = (Entity, Aabb3d)>) -> Option<Entity> {
    let cast = RayCast3d::from_ray(ray, f32::MAX);
    boxes
        .filter_map(|(entity, solid)| {
            cast.aabb_intersection_at(&solid)
                .map(|distance| (entity, distance))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(entity, _)| entity)
}

/// When the right button lifts, forms the selected soldiers into a wall on the drawn line. Without
/// a line, or with too few of them for a wall, sends them against the giant under the pointer, or
/// else to the ground there.
#[allow(clippy::too_many_arguments)] // A Bevy system takes one parameter for each thing it reads.
pub fn order(
    mut commands: Commands,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<(&Camera, &GlobalTransform)>,
    settings: Res<Settings>,
    standing: StandingWalls,
    giants: Query<(Entity, &Giant)>,
    mut drag: ResMut<RightDrag>,
    mut selected: Query<(Entity, &mut Soldier, Option<&InWall>), With<Selected>>,
) {
    if !mouse.just_released(MouseButton::Right) {
        return;
    }
    drag.press = None;
    if let Some((from, to)) = drag.line.take()
        && selected.iter().count() >= MIN_WALL
    {
        let soldiers = selected
            .iter_mut()
            .map(|(id, soldier, member)| (id, soldier.into_inner(), member));
        order_wall(&mut commands, &settings, &standing, soldiers, from, to);
        return;
    }
    let (camera, view) = *camera;
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let soldiers = selected
        .iter_mut()
        .map(|(id, soldier, member)| (id, soldier.into_inner(), member));
    let giant = camera
        .viewport_to_world(view, cursor)
        .ok()
        .and_then(|ray| giant_under(ray, &settings.map, &giants));
    if let Some(giant) = giant {
        order_attack(&mut commands, &standing, soldiers, giant);
    } else if let Some(target) = ground_under(camera, view, cursor) {
        order_to_point(&mut commands, &settings, &standing, soldiers, target);
    }
}

/// X takes the selected soldiers out of their walls, and those who attack or are on the way behind a
/// wall stop too. They stand where they are.
#[allow(clippy::type_complexity)] // The filter says which soldiers have an order to cancel.
pub fn cancel(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    mut selected: Query<
        (Entity, &mut Soldier),
        (
            With<Selected>,
            Or<(With<InWall>, With<Post>, With<Attacking>)>,
        ),
    >,
) {
    if !keys.just_pressed(KeyCode::KeyX) {
        return;
    }
    for (id, mut soldier) in &mut selected {
        soldier.route.clear();
        commands.entity(id).remove::<(InWall, Post, Attacking)>();
    }
}

/// Where the pointer meets the ground, as (world X, world Z).
fn ground_under(camera: &Camera, view: &GlobalTransform, cursor: Vec2) -> Option<Vec2> {
    let ray = camera.viewport_to_world(view, cursor).ok()?;
    let point = ray.plane_intersection_point(Vec3::ZERO, InfinitePlane3d::new(Vec3::Y))?;
    Some(point.xz())
}

#[cfg(test)]
mod tests {
    use bevy::camera::{CameraProjection, ComputedCameraValues, RenderTargetInfo};
    use rstest::rstest;

    use super::*;
    use crate::{
        attack::Following,
        camera::CameraRig,
        wall::{Post, Wall},
    };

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
        app_with([LEFT, MIDDLE, RIGHT])
    }

    fn app_with<const N: usize>(positions: [Vec2; N]) -> (App, [Entity; N]) {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.map = TileMap::parse(&"..........\n".repeat(10)).unwrap();
        let mut app = App::new();
        app.insert_resource(settings)
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<Drag>()
            .init_resource::<RightDrag>()
            .add_systems(Update, input_systems());
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.world_mut().spawn(test_camera());
        let soldiers = positions.map(|position| app.world_mut().spawn(Soldier::at(position)).id());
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

    fn selected<const N: usize>(app: &App, soldiers: [Entity; N]) -> [bool; N] {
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

    /// Two soldiers one behind the other, as close as a group stands. The second one is in front.
    #[rstest]
    #[case::middle_of_the_front_top(on_screen(Vec2::new(0.0, 0.8), SOLDIER_HEIGHT), [false, true])]
    #[case::behind_the_middle_of_the_front_top(on_screen(Vec2::new(0.0, 0.65), SOLDIER_HEIGHT), [false, true])]
    #[case::back_of_the_rear_top(on_screen(Vec2::new(0.0, -0.23), SOLDIER_HEIGHT), [true, false])]
    #[case::just_beside_the_rear_one(body(Vec2::new(0.3, 0.0)), [true, false])]
    #[case::beside_them(body(Vec2::new(0.6, 0.0)), [false, false])]
    fn a_click_selects_the_box_that_is_seen_under_the_pointer(
        #[case] cursor: Vec2,
        #[case] expected: [bool; 2],
    ) {
        let (mut app, soldiers) = app_with([Vec2::ZERO, Vec2::new(0.0, 0.8)]);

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

    fn right_drag(app: &mut App, from: Vec2, to: Vec2) {
        frame(app, from, MouseButton::Right, true);
        frame(app, to, MouseButton::Right, true);
        frame(app, to, MouseButton::Right, false);
    }

    /// Selects every soldier with a box around the whole ground.
    fn select_all(app: &mut App) {
        drag(
            app,
            on_screen(Vec2::new(-5.0, -3.0), 1.5),
            on_screen(Vec2::new(5.0, 3.0), 0.0),
        );
    }

    fn in_wall(app: &App, soldiers: [Entity; 3]) -> [bool; 3] {
        soldiers.map(|soldier| app.world().get::<InWall>(soldier).is_some())
    }

    /// The front of the only wall, as (start, end, facing).
    fn front(app: &mut App) -> Option<(Vec2, Vec2, Vec2)> {
        app.world_mut()
            .query::<&Wall>()
            .iter(app.world())
            .next()
            .map(|wall| (wall.front.start(), wall.front.end(), wall.front.facing()))
    }

    #[test]
    fn a_right_drag_forms_the_selected_soldiers_into_a_wall_on_the_line() {
        let (mut app, soldiers) = app();
        select_all(&mut app);
        let (from, to) = (Vec2::new(-1.0, -2.0), Vec2::new(3.0, -2.0));

        right_drag(&mut app, on_screen(from, 0.0), on_screen(to, 0.0));

        assert_eq!(in_wall(&app, soldiers), [true; 3]);
        assert_eq!(moving(&app, soldiers), [true; 3]);
        let (start, end, facing) = front(&mut app).unwrap();
        assert!(start.abs_diff_eq(from, 1e-3), "{start}");
        assert!(end.y < from.y + 1e-3 && end.x > start.x, "{end}");
        // Drawn from left to right, so it faces up the screen.
        assert!(facing.abs_diff_eq(Vec2::NEG_Y, 1e-3), "{facing}");
    }

    #[test]
    fn a_right_drag_of_a_few_pixels_is_a_move_order() {
        let (mut app, soldiers) = app();
        select_all(&mut app);
        let cursor = on_screen(Vec2::new(1.0, 3.0), 0.0);

        right_drag(&mut app, cursor, cursor + Vec2::new(5.0, 0.0));

        assert_eq!(moving(&app, soldiers), [true; 3]);
        assert_eq!(in_wall(&app, soldiers), [false; 3]);
        assert_eq!(front(&mut app), None);
    }

    #[test]
    fn a_click_after_a_wall_takes_only_the_selected_soldier_out_of_it() {
        let (mut app, soldiers) = app();
        select_all(&mut app);
        right_drag(
            &mut app,
            on_screen(Vec2::new(-1.0, -2.0), 0.0),
            on_screen(Vec2::new(3.0, -2.0), 0.0),
        );
        drag(&mut app, body(LEFT), body(LEFT));
        let target = on_screen(Vec2::new(1.0, 3.0), 0.0);

        frame(&mut app, target, MouseButton::Right, true);
        frame(&mut app, target, MouseButton::Right, false);

        assert_eq!(in_wall(&app, soldiers), [false, true, true]);
    }

    #[test]
    fn a_click_with_the_whole_wall_selected_moves_the_wall() {
        let (mut app, soldiers) = app();
        select_all(&mut app);
        right_drag(
            &mut app,
            on_screen(Vec2::new(-1.0, -2.0), 0.0),
            on_screen(Vec2::new(3.0, -2.0), 0.0),
        );
        let target = Vec2::new(1.0, 2.0);
        let cursor = on_screen(target, 0.0);

        frame(&mut app, cursor, MouseButton::Right, true);
        frame(&mut app, cursor, MouseButton::Right, false);

        assert_eq!(in_wall(&app, soldiers), [true; 3]);
        let (start, end, facing) = front(&mut app).unwrap();
        assert!(
            start.midpoint(end).abs_diff_eq(target, 1e-3),
            "{start} {end}"
        );
        assert!(facing.abs_diff_eq(Vec2::NEG_Y, 1e-3), "{facing}");
    }

    /// One frame in which the key goes down.
    fn press(app: &mut App, key: KeyCode) {
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(key);
        app.update();
    }

    /// Three soldiers in a wall, all of them on the way to it.
    fn walled() -> (App, [Entity; 3]) {
        let (mut app, soldiers) = app();
        select_all(&mut app);
        right_drag(
            &mut app,
            on_screen(Vec2::new(-1.0, -2.0), 0.0),
            on_screen(Vec2::new(3.0, -2.0), 0.0),
        );
        (app, soldiers)
    }

    #[rstest]
    #[case::x_breaks_up_the_wall(KeyCode::KeyX, [false; 3])]
    #[case::another_key_does_not(KeyCode::KeyC, [true; 3])]
    fn the_x_key_takes_the_selected_soldiers_out_of_their_wall_and_stops_them(
        #[case] key: KeyCode,
        #[case] still: [bool; 3],
    ) {
        let (mut app, soldiers) = walled();

        press(&mut app, key);

        assert_eq!(in_wall(&app, soldiers), still);
        assert_eq!(moving(&app, soldiers), still);
    }

    #[test]
    fn x_leaves_the_soldiers_who_are_not_selected_in_the_wall() {
        let (mut app, soldiers) = walled();
        drag(&mut app, body(LEFT), body(LEFT));

        press(&mut app, KeyCode::KeyX);

        assert_eq!(in_wall(&app, soldiers), [false, true, true]);
        assert_eq!(moving(&app, soldiers), [false, true, true]);
    }

    #[rstest]
    #[case::sent_along_behind_a_wall(true, false)]
    #[case::on_a_move_of_their_own(false, true)]
    fn x_stops_a_loose_soldier_only_when_they_follow_a_wall(
        #[case] follows: bool,
        #[case] keeps_moving: bool,
    ) {
        let (mut app, soldiers) = app();
        drag(&mut app, body(LEFT), body(LEFT));
        let target = on_screen(Vec2::new(1.0, 3.0), 0.0);
        frame(&mut app, target, MouseButton::Right, true);
        frame(&mut app, target, MouseButton::Right, false);
        if follows {
            app.world_mut()
                .entity_mut(soldiers[0])
                .insert(Post(Vec2::ONE));
        }

        press(&mut app, KeyCode::KeyX);

        assert_eq!(moving(&app, soldiers), [keeps_moving, false, false]);
        assert!(app.world().get::<Post>(soldiers[0]).is_none());
    }

    #[test]
    fn a_right_drag_with_one_soldier_selected_moves_them_to_where_it_ends() {
        let (mut app, soldiers) = app();
        drag(&mut app, body(LEFT), body(LEFT));
        let to = Vec2::new(3.0, -2.0);

        right_drag(
            &mut app,
            on_screen(Vec2::new(-1.0, -2.0), 0.0),
            on_screen(to, 0.0),
        );

        assert_eq!(front(&mut app), None);
        assert_eq!(in_wall(&app, soldiers), [false; 3]);
        assert_eq!(moving(&app, soldiers), [true, false, false]);
        let route = &app.world().get::<Soldier>(soldiers[0]).unwrap().route;
        assert!(route.back().unwrap().abs_diff_eq(to, 1e-3), "{route:?}");
    }

    #[test]
    fn a_right_drag_with_no_one_selected_makes_no_wall() {
        let (mut app, soldiers) = app();

        right_drag(
            &mut app,
            on_screen(Vec2::new(-1.0, -2.0), 0.0),
            on_screen(Vec2::new(3.0, -2.0), 0.0),
        );

        assert_eq!(front(&mut app), None);
        assert_eq!(moving(&app, soldiers), [false; 3]);
    }

    #[test]
    fn the_line_keeps_its_start_on_the_ground_when_the_camera_moves() {
        let (mut app, _) = app();
        let from = Vec2::new(-1.0, -2.0);
        frame(&mut app, on_screen(from, 0.0), MouseButton::Right, true);
        let mut camera = app.world_mut().query::<&mut GlobalTransform>();
        let mut moved = camera.single_mut(app.world_mut()).unwrap();
        let mut transform = moved.compute_transform();
        transform.translation.x += 2.0;
        *moved = transform.into();

        frame(&mut app, on_screen(Vec2::X, 0.0), MouseButton::Right, true);

        let (start, end) = app.world().resource::<RightDrag>().line().unwrap();
        assert!(start.abs_diff_eq(from, 1e-3), "{start}");
        // The same pixel is now 2 tiles further right on the ground.
        assert!(end.abs_diff_eq(Vec2::new(3.0, 0.0), 1e-3), "{end}");
    }

    #[test]
    fn there_is_no_line_before_the_pointer_moves_far_enough_or_after_the_button_lifts() {
        let (mut app, _) = app();
        let start = on_screen(Vec2::ZERO, 0.0);
        let far = on_screen(Vec2::X, 0.0);
        let line = |app: &App| app.world().resource::<RightDrag>().line().is_some();

        frame(&mut app, start, MouseButton::Right, true);
        assert!(!line(&app));
        frame(&mut app, far, MouseButton::Right, true);
        assert!(line(&app));
        frame(&mut app, far, MouseButton::Right, false);
        assert!(!line(&app));
        // The pointer moves on with no button down.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        point_at(&mut app, on_screen(Vec2::new(2.0, 0.0), 0.0));
        app.update();
        assert!(!line(&app));
    }

    fn right_click(app: &mut App, cursor: Vec2) {
        frame(app, cursor, MouseButton::Right, true);
        frame(app, cursor, MouseButton::Right, false);
    }

    /// A giant at `GIANT`, behind the three soldiers.
    fn add_giant(app: &mut App) -> Entity {
        app.world_mut().spawn(Giant::at(GIANT)).id()
    }

    const GIANT: Vec2 = Vec2::new(0.0, -3.0);

    fn attacks(app: &App, soldiers: [Entity; 3]) -> [bool; 3] {
        soldiers.map(|soldier| app.world().get::<Attacking>(soldier).is_some())
    }

    // The box turns with the giant and has a face that juts out, so a click has some room round it.
    #[rstest]
    #[case::the_corner_of_a_turned_giant(
        Vec2::ONE,
        on_screen(GIANT + Vec2::new(0.65, 0.0), GIANT_HEIGHT / 2.0),
        true
    )]
    #[case::the_face_of_a_giant_that_looks_away(
        Vec2::NEG_Y,
        on_screen(GIANT + Vec2::new(0.0, -0.65), GIANT_HEIGHT + 0.15),
        true
    )]
    #[case::just_past_the_corner(
        Vec2::ONE,
        on_screen(GIANT + Vec2::new(0.8, 0.0), GIANT_HEIGHT / 2.0),
        false
    )]
    fn a_right_click_on_the_edge_of_a_giant_attacks_it(
        #[case] facing: Vec2,
        #[case] cursor: Vec2,
        #[case] attack: bool,
    ) {
        let (mut app, soldiers) = app();
        let giant = add_giant(&mut app);
        app.world_mut().get_mut::<Giant>(giant).unwrap().facing = facing.normalize();
        drag(&mut app, body(LEFT), body(LEFT));

        right_click(&mut app, cursor);

        assert_eq!(attacks(&app, soldiers), [attack, false, false]);
    }

    #[rstest]
    #[case::the_middle(on_screen(GIANT, GIANT_HEIGHT / 2.0), true)]
    #[case::the_head(on_screen(GIANT, GIANT_HEIGHT - 0.05), true)]
    #[case::ground_beside_it(on_screen(Vec2::new(1.5, -3.0), 0.0), false)]
    fn a_right_click_on_a_giant_attacks_it(#[case] cursor: Vec2, #[case] attack: bool) {
        let (mut app, soldiers) = app();
        add_giant(&mut app);
        drag(&mut app, body(LEFT), body(LEFT));

        right_click(&mut app, cursor);

        assert_eq!(attacks(&app, soldiers), [attack, false, false]);
        // A move order gives a route at once. An attack finds its route in the next step.
        assert_eq!(moving(&app, soldiers), [!attack, false, false]);
    }

    #[test]
    fn a_right_click_on_a_giant_with_a_whole_wall_selected_makes_the_wall_follow_it() {
        let (mut app, soldiers) = walled();
        let giant = add_giant(&mut app);

        right_click(&mut app, on_screen(GIANT, GIANT_HEIGHT / 2.0));

        assert_eq!(in_wall(&app, soldiers), [true; 3]);
        assert_eq!(attacks(&app, soldiers), [false; 3]);
        let following: Vec<Entity> = app
            .world_mut()
            .query::<&Following>()
            .iter(app.world())
            .map(|order| order.0)
            .collect();
        assert_eq!(following, [giant]);
    }

    #[test]
    fn x_stops_an_attack() {
        let (mut app, soldiers) = app();
        add_giant(&mut app);
        select_all(&mut app);
        right_click(&mut app, on_screen(GIANT, GIANT_HEIGHT / 2.0));
        for soldier in soldiers {
            let mut soldier = app.world_mut().get_mut::<Soldier>(soldier).unwrap();
            soldier.route.push_back(GIANT);
        }

        press(&mut app, KeyCode::KeyX);

        assert_eq!(attacks(&app, soldiers), [false; 3]);
        assert_eq!(moving(&app, soldiers), [false; 3]);
    }

    #[rstest]
    #[case::right(MouseButton::Right)]
    #[case::left(MouseButton::Left)]
    fn a_tap_that_starts_and_ends_in_one_frame_leaves_no_drag_behind(#[case] button: MouseButton) {
        let (mut app, soldiers) = app();
        select_all(&mut app);
        point_at(&mut app, on_screen(Vec2::new(1.0, 3.0), 0.0));
        let mut mouse = app.world_mut().resource_mut::<ButtonInput<MouseButton>>();
        mouse.clear();
        mouse.press(button);
        mouse.release(button);
        app.update();

        // The pointer moves on with no button down.
        app.world_mut()
            .resource_mut::<ButtonInput<MouseButton>>()
            .clear();
        point_at(&mut app, on_screen(Vec2::new(-2.0, 3.0), 0.0));
        app.update();

        assert_eq!(app.world().resource::<RightDrag>().line(), None);
        assert_eq!(app.world().resource::<Drag>().area(), None);
        assert_eq!(in_wall(&app, soldiers), [false; 3]);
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
