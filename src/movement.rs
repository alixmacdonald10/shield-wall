//! Walking a route, and keeping soldiers out of each other and out of deep water.

use bevy::prelude::*;

use crate::{
    map::{BODY_RADIUS, TileMap},
    route::{is_shortcut, plan, travel_time},
    settings::{Settings, TerrainSettings},
    soldier::Soldier,
};

/// A soldier this close to a corner goes on to the next point, when it can see it.
// shortcut: tuned until no order in a few thousand jammed, not proven. Add a give-way rule if play finds a jam.
const PASS_DISTANCE: f32 = 4.0 * BODY_RADIUS;
/// The furthest that a soldier walks before the next push, so that none steps past another.
const MAX_STEP: f32 = BODY_RADIUS / 2.0;
/// A soldier beside its spot that walks less than this part of a full step gives up the last of it.
const SETTLE_PROGRESS: f32 = 0.1;
/// How many times each step the soldiers push each other apart.
const PUSH_PASSES: usize = 4;
/// Turns each push, in radians, so that soldiers that meet head on slide past each other.
const PUSH_TWIST: f32 = 0.35;

/// Moves a soldier along its route for `seconds`. `speed` is in tiles each second on grass.
pub fn walk(
    soldier: &mut Soldier,
    map: &TileMap,
    terrain: &TerrainSettings,
    speed: f32,
    seconds: f32,
) {
    // A crowd cannot all touch one corner, so a soldier that is close and sees past it goes on.
    while let (Some(&corner), Some(&after)) = (soldier.route.front(), soldier.route.get(1))
        && soldier.position.distance(corner) < PASS_DISTANCE
        && is_shortcut(
            map,
            terrain,
            soldier.position,
            after,
            travel_time(map, terrain, soldier.position, corner)
                + travel_time(map, terrain, corner, after),
        )
    {
        soldier.route.pop_front();
    }
    let mut seconds = seconds;
    while let Some(&point) = soldier.route.front() {
        let pace = speed * terrain.speed_at(map, soldier.position);
        let distance = soldier.position.distance(point);
        let reach = pace * seconds;
        let next = soldier.position.move_towards(point, reach);
        // A push can move a soldier to where the next point is behind the water.
        if !map.dry_line(soldier.position, next) {
            let goal = soldier.route.back().copied().unwrap_or(point);
            soldier.route = plan(map, terrain, soldier.position, goal).unwrap_or_default();
            return;
        }
        soldier.position = next;
        if distance > reach {
            return;
        }
        soldier.route.pop_front();
        seconds -= distance / pace;
    }
}

/// Moves apart the soldiers that overlap. None of them is pushed into deep water.
pub fn push_apart(positions: &mut [Vec2], map: &TileMap) {
    let twist = Vec2::from_angle(PUSH_TWIST);
    for _ in 0..PUSH_PASSES {
        for first in 0..positions.len() {
            for second in first + 1..positions.len() {
                let gap = positions[second] - positions[first];
                let overlap = 2.0 * BODY_RADIUS - gap.length();
                if overlap <= 0.0 {
                    continue;
                }
                let away = gap.try_normalize().unwrap_or(Vec2::X);
                let push = twist.rotate(away) * (overlap / 2.0);
                positions[first] = slide(map, positions[first], positions[first] - push);
                positions[second] = slide(map, positions[second], positions[second] + push);
            }
        }
    }
}

pub fn march(time: Res<Time>, settings: Res<Settings>, mut soldiers: Query<&mut Soldier>) {
    let before: Vec<f32> = soldiers.iter().map(distance_to_spot).collect();
    let longest = MAX_STEP / settings.warband.speed;
    let mut left = time.delta_secs();
    while left > 0.0 {
        let seconds = left.min(longest);
        march_step(&settings, &mut soldiers, seconds);
        left -= seconds;
    }
    // Judged on the whole frame, because the last step of a frame can be too short to measure.
    for (mut soldier, was) in soldiers.iter_mut().zip(before) {
        let ground = settings.terrain.speed_at(&settings.map, soldier.position);
        let full_step = settings.warband.speed * ground * time.delta_secs();
        settle(&mut soldier, was, full_step);
    }
}

/// The straight distance to the last point of the route, or zero without a route.
fn distance_to_spot(soldier: &Soldier) -> f32 {
    soldier
        .route
        .back()
        .map_or(0.0, |&spot| soldier.position.distance(spot))
}

/// Ends the order of a soldier that is beside its spot and gets no nearer, as another is there.
fn settle(soldier: &mut Soldier, was: f32, full_step: f32) {
    let left = distance_to_spot(soldier);
    if soldier.route.len() == 1
        && left < 2.0 * BODY_RADIUS
        && was - left < SETTLE_PROGRESS * full_step
    {
        soldier.route.clear();
    }
}

fn march_step(settings: &Settings, soldiers: &mut Query<&mut Soldier>, seconds: f32) {
    for mut soldier in soldiers.iter_mut() {
        walk(
            &mut soldier,
            &settings.map,
            &settings.terrain,
            settings.warband.speed,
            seconds,
        );
    }
    let mut positions: Vec<Vec2> = soldiers.iter().map(|soldier| soldier.position).collect();
    push_apart(&mut positions, &settings.map);
    for (mut soldier, position) in soldiers.iter_mut().zip(positions) {
        soldier.position = position;
    }
}

/// The pushed point, or as much of the push as keeps the soldier on dry ground.
fn slide(map: &TileMap, from: Vec2, to: Vec2) -> Vec2 {
    [to, Vec2::new(to.x, from.y), Vec2::new(from.x, to.y)]
        .into_iter()
        .find(|&point| map.standable(point))
        .unwrap_or(from)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use proptest::prelude::*;
    use rstest::rstest;

    use super::*;
    use crate::soldier::{order_move, spawn_warband};

    const TERRAIN: TerrainSettings = TerrainSettings {
        bog_speed: 0.4,
        crossing_speed: 0.5,
    };
    const FRAME: f32 = 1.0 / 60.0;

    fn map(rows: &str) -> TileMap {
        TileMap::parse(rows).unwrap()
    }

    fn open_ground() -> TileMap {
        map(&"..........\n".repeat(10))
    }

    fn with_route(position: Vec2, route: &[Vec2]) -> Soldier {
        let mut soldier = Soldier::at(position);
        soldier.route = route.iter().copied().collect();
        soldier
    }

    #[rstest]
    #[case::grass(".....\n", 1.0)]
    #[case::bog("bbbbb\n", 0.4)]
    #[case::crossing("=====\n", 0.5)]
    fn walks_at_the_speed_of_the_ground(#[case] rows: &str, #[case] distance: f32) {
        let mut soldier = with_route(Vec2::new(-2.0, 0.0), &[Vec2::new(2.0, 0.0)]);

        walk(&mut soldier, &map(rows), &TERRAIN, 2.0, 0.5);

        let expected = Vec2::new(-2.0 + distance, 0.0);
        assert!(
            soldier.position.abs_diff_eq(expected, 1e-4),
            "{}",
            soldier.position
        );
    }

    #[test]
    fn uses_the_rest_of_the_time_after_a_corner_and_stops_at_the_end() {
        let corner = Vec2::new(1.0, 0.0);
        let end = Vec2::new(1.0, 2.0);
        let mut soldier = with_route(Vec2::new(-1.0, 0.0), &[corner, end]);

        walk(&mut soldier, &open_ground(), &TERRAIN, 3.0, 1.0);

        assert!(soldier.position.abs_diff_eq(Vec2::new(1.0, 1.0), 1e-4));
        assert_eq!(soldier.route, [end]);

        walk(&mut soldier, &open_ground(), &TERRAIN, 3.0, 1.0);

        assert_eq!(soldier.position, end);
        assert_eq!(soldier.route.len(), 0);
    }

    // The map is 4 by 3 tiles. The water and the bog of the last two cases are at column 2, row 1.
    #[rstest]
    #[case::close_and_in_sight("....\n....\n....\n", [-0.1, 0.0], [1.0, 0.0], [1.0, 1.0], 1)]
    #[case::too_far("....\n....\n....\n", [-0.3, 0.0], [1.0, 0.0], [1.0, 1.0], 2)]
    #[case::next_point_hidden("....\n..~.\n....\n", [1.0, -1.0], [1.5, -1.0], [0.5, 1.0], 2)]
    #[case::shortcut_through_bog("....\n..b.\n....\n", [0.6, -0.9], [1.1, -0.9], [1.1, 1.0], 2)]
    fn skips_a_corner_only_when_close_and_in_sight(
        #[case] rows: &str,
        #[case] position: [f32; 2],
        #[case] corner: [f32; 2],
        #[case] end: [f32; 2],
        #[case] points_left: usize,
    ) {
        let mut soldier = with_route(position.into(), &[corner.into(), end.into()]);

        walk(&mut soldier, &map(rows), &TERRAIN, 1.0, 0.01);

        assert_eq!(soldier.route.len(), points_left);
    }

    #[test]
    fn finds_a_new_route_instead_of_walking_into_water() {
        // A push left the soldier where the next point is behind the water.
        let river = map(".......\n~~~~~.~\n.......\n");
        let start = river.centre((0, 0));
        let goal = river.centre((0, 2));
        let mut soldier = with_route(start, &[river.centre((1, 2)), goal]);

        // One long frame must not jump over the river.
        walk(&mut soldier, &river, &TERRAIN, 20.0, 0.25);

        assert_eq!(soldier.position, start);
        assert!(soldier.route.len() > 1, "{:?}", soldier.route);
        assert_eq!(soldier.route.back(), Some(&goal));
    }

    #[test]
    fn a_soldier_without_a_route_stays() {
        let mut soldier = Soldier::at(Vec2::ONE);

        walk(&mut soldier, &open_ground(), &TERRAIN, 3.0, 1.0);

        assert_eq!(soldier.position, Vec2::ONE);
    }

    #[rstest]
    #[case::overlapping(Vec2::ZERO, Vec2::new(0.2, 0.0))]
    #[case::on_the_same_point(Vec2::ZERO, Vec2::ZERO)]
    fn pushes_two_soldiers_apart(#[case] first: Vec2, #[case] second: Vec2) {
        let mut positions = [first, second];

        push_apart(&mut positions, &open_ground());

        assert!(positions[0].distance(positions[1]) > 2.0 * BODY_RADIUS - 0.01);
        assert!(positions[0] != first && positions[1] != second);
    }

    #[test]
    fn leaves_soldiers_that_do_not_touch() {
        let mut positions = [Vec2::ZERO, Vec2::new(2.0 * BODY_RADIUS, 0.0)];
        let before = positions;

        push_apart(&mut positions, &open_ground());

        assert_eq!(positions, before);
    }

    proptest! {
        #[test]
        fn a_crowd_at_the_water_is_never_pushed_in(
            crowd in prop::collection::vec((-1.2..-0.82_f32, -0.5..0.5_f32), 2..12)
        ) {
            let river = map(&"..~..\n".repeat(5));
            let mut positions: Vec<Vec2> = crowd.into_iter().map(Vec2::from).collect();

            push_apart(&mut positions, &river);

            for position in positions {
                prop_assert!(river.standable(position), "{}", position);
            }
        }
    }

    #[test]
    fn two_soldiers_walk_past_each_other() {
        let ground = open_ground();
        let (left, right) = (Vec2::new(-2.0, 0.0), Vec2::new(2.0, 0.0));
        let mut soldiers = [with_route(left, &[right]), with_route(right, &[left])];

        for _ in 0..600 {
            for soldier in &mut soldiers {
                walk(soldier, &ground, &TERRAIN, 3.0, FRAME);
            }
            let mut positions = soldiers.each_ref().map(|soldier| soldier.position);
            push_apart(&mut positions, &ground);
            for (soldier, position) in soldiers.iter_mut().zip(positions) {
                soldier.position = position;
            }
        }

        assert_eq!(soldiers[0].route.len(), 0, "{soldiers:?}");
        assert_eq!(soldiers[1].route.len(), 0, "{soldiers:?}");
    }

    fn app(settings: Settings) -> App {
        let mut time = Time::<()>::default();
        time.advance_by(Duration::from_secs_f32(FRAME));
        let mut app = App::new();
        app.insert_resource(settings)
            .insert_resource(time)
            .add_systems(Startup, spawn_warband)
            .add_systems(Update, march);
        app
    }

    #[test]
    fn march_moves_by_the_frame_time_and_pushes_apart() {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.warband.speed = 6.0;
        settings.map = open_ground();
        let mut app = app(settings);
        // The first update spawns the warband, which removes all soldiers that are there before it.
        app.update();
        let walker = app
            .world_mut()
            .spawn(with_route(Vec2::new(-3.0, -3.0), &[Vec2::new(3.0, -3.0)]))
            .id();
        let overlapping = [Vec2::new(0.0, 3.0), Vec2::new(0.1, 3.0)]
            .map(|position| app.world_mut().spawn(Soldier::at(position)).id());

        app.update();

        let position = |soldier| app.world().get::<Soldier>(soldier).unwrap().position;
        assert!(position(walker).abs_diff_eq(Vec2::new(-2.9, -3.0), 1e-4));
        assert!(position(overlapping[0]).distance(position(overlapping[1])) > 0.59);
    }

    #[test]
    fn a_long_frame_does_not_let_a_soldier_walk_through_another() {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.map = open_ground();
        let mut app = app(settings);
        app.update();
        let walker = app
            .world_mut()
            .spawn(with_route(Vec2::new(0.0, -3.0), &[Vec2::new(3.0, -3.0)]))
            .id();
        let stander = app
            .world_mut()
            .spawn(Soldier::at(Vec2::new(0.6, -3.0)))
            .id();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(250));

        app.update();

        let position = |soldier| app.world().get::<Soldier>(soldier).unwrap().position;
        assert!(
            position(walker).x < position(stander).x,
            "{} passed {}",
            position(walker),
            position(stander)
        );
    }

    #[test]
    fn a_push_into_water_slides_along_the_edge() {
        let river = map(&"..~..\n".repeat(5));
        // The second soldier is at the water edge and is pushed towards the water and down.
        let edge = Vec2::new(-0.81, 0.1);
        let mut positions = [Vec2::new(-1.1, -0.1), edge];

        push_apart(&mut positions, &river);

        assert!(river.standable(positions[1]), "{}", positions[1]);
        assert!(positions[1].y > edge.y + 0.1, "{}", positions[1]);
    }

    // One full step is 1.0 here, so less than 0.1 of progress counts as none.
    #[rstest]
    #[case::no_progress_beside_the_spot(&[0.5], 0.5, 0)]
    #[case::too_little_progress(&[0.5], 0.59, 0)]
    #[case::enough_progress(&[0.5], 0.61, 1)]
    #[case::moved_away(&[0.5], 0.4, 0)]
    #[case::just_beside_the_spot(&[0.59], 0.59, 0)]
    #[case::not_yet_beside_the_spot(&[0.61], 0.61, 1)]
    #[case::points_still_to_pass(&[0.2, 0.5], 0.5, 2)]
    fn gives_up_only_beside_the_spot_with_no_progress(
        #[case] route: &[f32],
        #[case] was: f32,
        #[case] points_left: usize,
    ) {
        let route: Vec<Vec2> = route.iter().map(|&x| Vec2::new(x, 0.0)).collect();
        let mut soldier = with_route(Vec2::ZERO, &route);

        settle(&mut soldier, was, 1.0);

        assert_eq!(soldier.route.len(), points_left);
    }

    /// Runs `march` at 60 frames a second and gives the soldiers as they are at the end.
    fn marched(rows: &str, soldiers: Vec<Soldier>, seconds: u16) -> Vec<(Vec2, usize)> {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.map = map(rows);
        let mut app = app(settings);
        app.update();
        // The soldier of the warband is not part of the case.
        let warband: Vec<Entity> = app
            .world_mut()
            .query_filtered::<Entity, With<Soldier>>()
            .iter(app.world())
            .collect();
        for soldier in warband {
            app.world_mut().despawn(soldier);
        }
        let ids: Vec<Entity> = soldiers
            .into_iter()
            .map(|soldier| app.world_mut().spawn(soldier).id())
            .collect();
        for _ in 0..u32::from(seconds) * 60 {
            app.update();
        }
        ids.into_iter()
            .map(|id| {
                let soldier = app.world().get::<Soldier>(id).unwrap();
                (soldier.position, soldier.route.len())
            })
            .collect()
    }

    #[test]
    fn two_soldiers_sent_to_one_spot_both_finish() {
        let spot = Vec2::new(0.0, 0.0);
        let soldiers = vec![
            with_route(Vec2::new(-4.0, 0.0), &[spot]),
            with_route(Vec2::new(4.0, 0.0), &[spot]),
        ];

        let ends = marched(&"..........\n".repeat(10), soldiers, 10);

        for (position, points_left) in ends {
            assert_eq!(points_left, 0, "{position}");
            assert!(position.distance(spot) < 1.0, "{position}");
        }
    }

    // A path of one tile is too narrow to pass in, so these two block each other for ever.
    #[rstest]
    #[case::far_from_the_spot(&[[2.0, 0.0]], &[[-2.0, 0.0]], 1)]
    #[case::close_to_a_corner(&[[0.0, 0.0], [2.0, 0.0]], &[[0.0, 0.0], [-2.0, 0.0]], 1)]
    fn a_blocked_soldier_keeps_an_order_that_it_is_not_close_to_ending(
        #[case] first: &[[f32; 2]],
        #[case] second: &[[f32; 2]],
        #[case] at_least: usize,
    ) {
        let route = |points: &[[f32; 2]]| points.iter().map(|&p| p.into()).collect::<Vec<Vec2>>();
        let soldiers = vec![
            with_route(Vec2::new(-0.3, 0.0), &route(first)),
            with_route(Vec2::new(0.3, 0.0), &route(second)),
        ];

        let ends = marched(".....\n", soldiers, 5);

        for (position, points_left) in ends {
            assert!(points_left >= at_least, "gave up at {position}");
        }
    }

    #[test]
    fn a_soldier_close_to_its_spot_walks_the_rest_of_the_way() {
        let spot = Vec2::new(0.5, 0.0);
        let soldiers = vec![with_route(Vec2::ZERO, &[spot])];

        let ends = marched(&"..........\n".repeat(10), soldiers, 1);

        assert_eq!(ends, [(spot, 0)]);
    }

    /// The soldiers after one frame of `millis`, with the warband speed set to `speed`.
    fn after_one_long_frame(speed: f32, millis: u64, soldiers: Vec<Soldier>) -> Vec<Vec2> {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.warband.speed = speed;
        settings.map = open_ground();
        let mut app = app(settings);
        app.update();
        let ids: Vec<Entity> = soldiers
            .into_iter()
            .map(|soldier| app.world_mut().spawn(soldier).id())
            .collect();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(millis));
        app.update();
        ids.into_iter()
            .map(|id| app.world().get::<Soldier>(id).unwrap().position)
            .collect()
    }

    #[test]
    fn a_long_frame_loses_no_walking_time() {
        let walker = with_route(Vec2::new(0.0, -3.0), &[Vec2::new(3.0, -3.0)]);

        let ends = after_one_long_frame(3.0, 250, vec![walker]);

        assert!(
            ends[0].abs_diff_eq(Vec2::new(0.75, -3.0), 1e-4),
            "{}",
            ends[0]
        );
    }

    #[test]
    fn a_fast_soldier_does_not_step_past_another() {
        let walker = with_route(Vec2::new(0.0, -3.0), &[Vec2::new(3.0, -3.0)]);
        let stander = Soldier::at(Vec2::new(0.6, -3.0));

        let ends = after_one_long_frame(20.0, 35, vec![walker, stander]);

        assert!(ends[0].x < ends[1].x, "{} passed {}", ends[0], ends[1]);
    }

    #[test]
    fn a_push_into_water_below_slides_along_the_edge() {
        let river = map(".....\n.....\n~~~~~\n");
        // The second soldier is at the water edge and is pushed down and to the right.
        let edge = Vec2::new(0.1, 0.19);
        let mut positions = [Vec2::new(-0.1, -0.11), edge];

        push_apart(&mut positions, &river);

        assert!(river.standable(positions[1]), "{}", positions[1]);
        assert!(positions[1].x > edge.x + 0.02, "{}", positions[1]);
    }

    /// All go over the river, then half of them are sent somewhere else through the others.
    #[rstest]
    #[case::called_back_from_the_west([-15.0, -9.0], 270, |soldier: Vec2| soldier.x, [16.0, 4.0])]
    #[case::the_western_half_turns([-9.0, -5.0], 270, |soldier: Vec2| soldier.x, [8.0, 12.0])]
    #[case::the_leading_half_turns([-9.0, -5.0], 360, |soldier: Vec2| soldier.y, [0.0, 10.0])]
    fn two_groups_that_meet_in_the_crossing_both_get_through(
        #[case] first: [f32; 2],
        #[case] frames_before_the_second_order: u32,
        #[case] lowest_of: fn(Vec2) -> f32,
        #[case] second: [f32; 2],
    ) {
        let settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        let (map, terrain) = (settings.map.clone(), settings.terrain.clone());
        let mut app = app(settings);
        app.update();
        let mut soldiers = app.world_mut().query::<&mut Soldier>();
        let mut all: Vec<_> = soldiers.iter_mut(app.world_mut()).collect();
        order_move(
            &map,
            &terrain,
            all.iter_mut().map(|soldier| &mut **soldier),
            first.into(),
        );
        for _ in 0..frames_before_the_second_order {
            app.update();
        }
        let mut all: Vec<_> = soldiers.iter_mut(app.world_mut()).collect();
        all.sort_by(|a, b| lowest_of(a.position).total_cmp(&lowest_of(b.position)));
        order_move(
            &map,
            &terrain,
            all.iter_mut().take(15).map(|soldier| &mut **soldier),
            second.into(),
        );

        for _ in 0..60 * 60 {
            app.update();
        }

        let unfinished = soldiers
            .iter(app.world())
            .filter(|soldier| !soldier.route.is_empty())
            .count();
        assert_eq!(unfinished, 0);
    }

    /// The demo's own map and warband: all of them must get over the river, and none may get wet.
    #[test]
    fn the_whole_warband_gets_through_the_crossing() {
        let settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        let (map, terrain) = (settings.map.clone(), settings.terrain.clone());
        let count = usize::from(settings.warband.soldiers);
        let target = Vec2::new(0.0, -8.0);
        let mut app = app(settings);
        app.update();
        let world = app.world_mut();
        let mut soldiers = world.query::<&mut Soldier>();
        let mut chosen: Vec<_> = soldiers.iter_mut(world).collect();
        order_move(
            &map,
            &terrain,
            chosen.iter_mut().map(|soldier| &mut **soldier),
            target,
        );

        for _ in 0..60 * 40 {
            app.update();
            for soldier in soldiers.iter(app.world()) {
                assert!(map.walkable(soldier.position), "{}", soldier.position);
            }
        }

        let arrived = soldiers
            .iter(app.world())
            .filter(|soldier| soldier.route.is_empty() && soldier.position.distance(target) < 4.0)
            .count();
        assert_eq!(arrived, count);
    }
}
