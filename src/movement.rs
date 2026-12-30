//! Walking a route, and keeping soldiers out of each other and out of deep water.

use std::collections::VecDeque;

use bevy::prelude::*;

use crate::{
    giant::{GIANT_RADIUS, Giant},
    knockback::Knocked,
    map::{BODY_RADIUS, TileMap},
    route::{is_shortcut, plan, travel_time},
    settings::{Settings, TerrainSettings},
    shields::shields_of,
    soldier::Soldier,
    wall::{InWall, Post, Wall, close_ranks, hold_places, return_to_posts, trade_places},
};

/// A soldier this close to a corner goes on to the next point, when it can see it.
// shortcut: tuned until no order in a few thousand jammed, not proven. Add a give-way rule if play finds a jam.
const PASS_DISTANCE: f32 = 4.0 * BODY_RADIUS;
const STEPS_PER_SECOND: f64 = 60.0;
/// The furthest that a soldier walks before the next push, so that none steps past another.
const MAX_STEP: f32 = BODY_RADIUS / 2.0;
/// A soldier beside its spot that walks less than this part of a full step gives up the last of it.
const SETTLE_PROGRESS: f32 = 0.1;
/// How many times each step the soldiers push each other apart.
const PUSH_PASSES: usize = 4;
/// Turns each push, in radians, so that soldiers that meet head on slide past each other.
const PUSH_TWIST: f32 = 0.35;
/// The part of a push that a walker takes from a standing soldier. An equal part is 1.0, of 2.0.
const WALKER_SHARE: f32 = 1.6;
/// The same for the first of two walkers. Two sides that give equal parts can hold each other for ever.
const FIRST_WALKER_SHARE: f32 = 0.5;
/// The same for a loose walker against a soldier in a wall. Wall soldiers walk back after a push, so
/// a walker who gave way to them could be held against the wall for ever.
// TODO: make a shield wall solid to its own side too, as it is to a giant. That needs the paths
// round walls first (see `route::plan`), and a way out for a soldier who is taken from inside one.
const SHOVING_SHARE: f32 = 0.6;
/// The part of an overlap that a giant gives way. The soldier, far lighter, gives the rest.
const GIANT_GIVES: f32 = 0.1;
/// The furthest that one soldier in the ranks moves a giant in one push. A deeper overlap comes out
/// a little at a time, or the giant is thrown to and fro.
const SHIELD_SHOVE: f32 = BODY_RADIUS / 3.0;

/// What `march` moves of a soldier.
type Marcher = (
    &'static mut Soldier,
    Option<&'static InWall>,
    Has<Post>,
    Option<&'static mut Knocked>,
);

/// Moves the soldiers in steps of one length, so that the frame rate cannot change where they end up.
pub struct MovementPlugin;

impl Plugin for MovementPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_hz(STEPS_PER_SECOND))
            .add_systems(
                FixedUpdate,
                (
                    close_ranks,
                    trade_places,
                    hold_places,
                    return_to_posts,
                    march,
                )
                    .chain(),
            );
    }
}

/// Moves a unit along its route for `seconds`. `speed` is in tiles each second on grass.
// shortcut: a giant walks on the ground that fits a soldier, so its box can hang 0.2 of a tile
// over deep water. Give routes a body size if that shows in play.
pub fn walk(
    position: &mut Vec2,
    route: &mut VecDeque<Vec2>,
    map: &TileMap,
    terrain: &TerrainSettings,
    speed: f32,
    seconds: f32,
) {
    // A crowd cannot all touch one corner, so a soldier that is close and sees past it goes on.
    while let (Some(&corner), Some(&after)) = (route.front(), route.get(1))
        && position.distance(corner) < PASS_DISTANCE
        && is_shortcut(
            map,
            terrain,
            *position,
            after,
            travel_time(map, terrain, *position, corner) + travel_time(map, terrain, corner, after),
        )
    {
        route.pop_front();
    }
    let mut seconds = seconds;
    while let Some(&point) = route.front() {
        let pace = speed * terrain.speed_at(map, *position);
        let distance = position.distance(point);
        let reach = pace * seconds;
        let next = position.move_towards(point, reach);
        // A push can move a unit to where the next point is behind the water.
        if !map.dry_line(*position, next) {
            let goal = route.back().copied().unwrap_or(point);
            *route = plan(map, terrain, *position, goal).unwrap_or_default();
            return;
        }
        *position = next;
        if distance > reach {
            return;
        }
        route.pop_front();
        seconds -= distance / pace;
    }
}

/// The part of a push that the first of two soldiers takes, out of 2.0.
fn push_share(first_walks: bool, second_walks: bool) -> f32 {
    match (first_walks, second_walks) {
        (true, false) => WALKER_SHARE,
        (false, true) => 2.0 - WALKER_SHARE,
        (true, true) => FIRST_WALKER_SHARE,
        (false, false) => 1.0,
    }
}

/// Moves apart the soldiers that overlap. None of them is pushed into deep water.
/// `walking` tells, for each soldier, if it has a route, and `in_wall` if it is in a wall.
/// `passing` has the wall of a soldier who changes places. Two of one wall pass each other.
pub fn push_apart(
    positions: &mut [Vec2],
    walking: &[bool],
    in_wall: &[bool],
    passing: &[Option<Entity>],
    map: &TileMap,
) {
    let twist = Vec2::from_angle(PUSH_TWIST);
    for _ in 0..PUSH_PASSES {
        for first in 0..positions.len() {
            for second in first + 1..positions.len() {
                let gap = positions[second] - positions[first];
                let overlap = 2.0 * BODY_RADIUS - gap.length();
                let pass = passing[first].is_some() && passing[first] == passing[second];
                if overlap <= 0.0 || pass {
                    continue;
                }
                let away = gap.try_normalize().unwrap_or(Vec2::X);
                let push = twist.rotate(away) * (overlap / 2.0);
                let shoves =
                    |one: usize, other: usize| walking[one] && !in_wall[one] && in_wall[other];
                let share = if shoves(first, second) {
                    SHOVING_SHARE
                } else if shoves(second, first) {
                    2.0 - SHOVING_SHARE
                } else {
                    push_share(walking[first], walking[second])
                };
                positions[first] = slide(map, positions[first], positions[first] - push * share);
                positions[second] = slide(
                    map,
                    positions[second],
                    positions[second] + push * (2.0 - share),
                );
            }
        }
    }
}

/// Moves soldiers and giants out of each other, and giants apart. No one is pushed into deep water.
/// `locked` tells, for each soldier, if shields hold them in their place, so that the giant gives
/// way, as far as it has room and at most `SHIELD_SHOVE` at once.
pub fn push_off_giants(soldiers: &mut [Vec2], locked: &[bool], giants: &mut [Vec2], map: &TileMap) {
    let twist = Vec2::from_angle(PUSH_TWIST);
    let push = |from: Vec2, to: Vec2, wide: f32| {
        let gap = to - from;
        let overlap = wide - gap.length();
        (overlap > 0.0).then(|| twist.rotate(gap.try_normalize().unwrap_or(Vec2::X)) * overlap)
    };
    for giant in 0..giants.len() {
        for other in giant + 1..giants.len() {
            if let Some(apart) = push(giants[giant], giants[other], 2.0 * GIANT_RADIUS) {
                giants[giant] = slide(map, giants[giant], giants[giant] - apart / 2.0);
                giants[other] = slide(map, giants[other], giants[other] + apart / 2.0);
            }
        }
        for (soldier, &locked) in soldiers.iter_mut().zip(locked) {
            if let Some(apart) = push(giants[giant], *soldier, BODY_RADIUS + GIANT_RADIUS) {
                let given = if locked {
                    apart.clamp_length_max(SHIELD_SHOVE)
                } else {
                    apart * GIANT_GIVES
                };
                let wanted = giants[giant] - given;
                giants[giant] = slide(map, giants[giant], wanted);
                // What the giant does not give, the soldier does.
                let rest = apart - given + (giants[giant] - wanted);
                *soldier = slide(map, *soldier, *soldier + rest);
            }
        }
    }
}

pub fn march(
    time: Res<Time>,
    settings: Res<Settings>,
    mut soldiers: Query<Marcher>,
    mut giants: Query<&mut Giant>,
    walls: Query<&Wall>,
) {
    let before: Vec<f32> = soldiers
        .iter()
        .map(|(soldier, ..)| distance_to_spot(soldier))
        .collect();
    let longest = MAX_STEP / settings.warband.speed;
    let mut left = time.delta_secs();
    while left > 0.0 {
        let seconds = left.min(longest);
        march_step(&settings, &mut soldiers, &mut giants, &walls, seconds);
        left -= seconds;
    }
    // Judged on the whole step, because its last part can be too short to measure.
    for ((mut soldier, member, posted, knocked), was) in soldiers.iter_mut().zip(before) {
        // Thrown away from the spot, which is not the same as getting nowhere.
        if knocked.is_some() {
            continue;
        }
        let ground = settings.terrain.speed_at(&settings.map, soldier.position);
        let full_step = pace(&settings, member, posted) * ground * time.delta_secs();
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

fn march_step(
    settings: &Settings,
    soldiers: &mut Query<Marcher>,
    giants: &mut Query<&mut Giant>,
    walls: &Query<&Wall>,
    seconds: f32,
) {
    for (mut soldier, member, posted, knocked) in soldiers.iter_mut() {
        let speed = pace(settings, member, posted);
        let soldier = &mut *soldier;
        if let Some(mut knocked) = knocked {
            knocked.slide(&settings.map, &mut soldier.position, seconds);
            continue;
        }
        walk(
            &mut soldier.position,
            &mut soldier.route,
            &settings.map,
            &settings.terrain,
            speed,
            seconds,
        );
    }
    for mut giant in giants.iter_mut() {
        let giant = &mut *giant;
        walk(
            &mut giant.position,
            &mut giant.route,
            &settings.map,
            &settings.terrain,
            settings.giants.speed,
            seconds,
        );
        // After the walk, which skips a point that the route starts with just behind the giant.
        if let Some(&next) = giant.route.front() {
            giant.facing = (next - giant.position)
                .try_normalize()
                .unwrap_or(giant.facing);
        }
    }
    let mut positions: Vec<Vec2> = soldiers
        .iter()
        .map(|(soldier, ..)| soldier.position)
        .collect();
    let walking: Vec<bool> = soldiers
        .iter()
        .map(|(soldier, ..)| !soldier.route.is_empty())
        .collect();
    let in_wall: Vec<bool> = soldiers
        .iter()
        .map(|(_, member, ..)| member.is_some())
        .collect();
    // Soldiers are solid. The one exception is two of a wall who change places.
    let passing: Vec<Option<Entity>> = soldiers
        .iter()
        .map(|(_, member, ..)| {
            member
                .filter(|member| member.changing > 0.0)
                .map(|member| member.wall)
        })
        .collect();
    push_apart(&mut positions, &walking, &in_wall, &passing, &settings.map);
    // Shields lock those who stand in the ranks, on the spot or on the march.
    let ranks = soldiers
        .iter()
        .zip(&positions)
        .map(|((_, in_wall, _, knocked), &position)| (position, in_wall, knocked.is_some()));
    let locked: Vec<bool> = shields_of(ranks, walls, settings.wall.spacing)
        .iter()
        .map(Option::is_some)
        .collect();
    let mut big: Vec<Vec2> = giants.iter().map(|giant| giant.position).collect();
    push_off_giants(&mut positions, &locked, &mut big, &settings.map);
    for (mut giant, position) in giants.iter_mut().zip(big) {
        giant.position = position;
    }
    for ((mut soldier, ..), position) in soldiers.iter_mut().zip(positions) {
        soldier.position = position;
    }
}

/// The speed on grass. A soldier who has reached their wall is slow, and so is one sent behind a
/// wall on the move, who must not get there first and stand in its way.
fn pace(settings: &Settings, member: Option<&InWall>, posted: bool) -> f32 {
    if posted || member.is_some_and(|member| member.formed) {
        settings.wall.speed
    } else {
        settings.warband.speed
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

    use bevy::time::TimeUpdateStrategy;
    use proptest::prelude::*;
    use rstest::rstest;

    use super::*;
    use crate::{
        knockback::KNOCK_SPEED,
        soldier::{order_move, spawn_warband},
        wall::{Front, Place, Post, Wall},
    };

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

    fn step(
        soldier: &mut Soldier,
        map: &TileMap,
        terrain: &TerrainSettings,
        speed: f32,
        seconds: f32,
    ) {
        let (position, route) = (&mut soldier.position, &mut soldier.route);
        walk(position, route, map, terrain, speed, seconds);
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

        step(&mut soldier, &map(rows), &TERRAIN, 2.0, 0.5);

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

        step(&mut soldier, &open_ground(), &TERRAIN, 3.0, 1.0);

        assert!(soldier.position.abs_diff_eq(Vec2::new(1.0, 1.0), 1e-4));
        assert_eq!(soldier.route, [end]);

        step(&mut soldier, &open_ground(), &TERRAIN, 3.0, 1.0);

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

        step(&mut soldier, &map(rows), &TERRAIN, 1.0, 0.01);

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
        step(&mut soldier, &river, &TERRAIN, 20.0, 0.25);

        assert_eq!(soldier.position, start);
        assert!(soldier.route.len() > 1, "{:?}", soldier.route);
        assert_eq!(soldier.route.back(), Some(&goal));
    }

    #[test]
    fn a_soldier_without_a_route_stays() {
        let mut soldier = Soldier::at(Vec2::ONE);

        step(&mut soldier, &open_ground(), &TERRAIN, 3.0, 1.0);

        assert_eq!(soldier.position, Vec2::ONE);
    }

    #[rstest]
    #[case::overlapping(Vec2::ZERO, Vec2::new(0.2, 0.0))]
    #[case::on_the_same_point(Vec2::ZERO, Vec2::ZERO)]
    fn pushes_two_soldiers_apart(#[case] first: Vec2, #[case] second: Vec2) {
        let mut positions = [first, second];

        push_apart(
            &mut positions,
            &[false; 2],
            &[false; 2],
            &[None; 2],
            &open_ground(),
        );

        assert!(positions[0].distance(positions[1]) > 2.0 * BODY_RADIUS - 0.01);
        assert!(positions[0] != first && positions[1] != second);
    }

    #[rstest]
    #[case::both_stand([false, false], [false, false], 0.5)]
    #[case::the_first_walks([true, false], [false, false], 0.8)]
    #[case::the_second_walks([false, true], [false, false], 0.2)]
    #[case::both_walk([true, true], [false, false], 0.25)]
    #[case::a_loose_walker_shoves_past_a_wall([true, false], [false, true], 0.3)]
    #[case::whichever_of_the_two_it_is([false, true], [true, false], 0.7)]
    #[case::also_past_a_wall_soldier_on_the_way_back([true, true], [false, true], 0.3)]
    #[case::a_walker_in_a_wall_shoves_no_one([true, false], [true, true], 0.8)]
    #[case::a_loose_soldier_who_stands_shoves_no_one([false, false], [false, true], 0.5)]
    fn how_much_of_a_push_each_soldier_takes(
        #[case] walking: [bool; 2],
        #[case] in_wall: [bool; 2],
        #[case] part_of_the_first: f32,
    ) {
        let start = [Vec2::ZERO, Vec2::new(0.4, 0.0)];
        let mut positions = start;

        push_apart(
            &mut positions,
            &walking,
            &in_wall,
            &[None; 2],
            &open_ground(),
        );

        let moved = [0, 1].map(|soldier| positions[soldier].distance(start[soldier]));
        let part = moved[0] / (moved[0] + moved[1]);
        assert!((part - part_of_the_first).abs() < 1e-3, "{part}");
    }

    #[test]
    fn a_soldier_gives_way_to_a_giant() {
        let mut soldiers = [Vec2::new(0.5, 0.0)];
        let mut giants = [Vec2::ZERO];

        push_off_giants(&mut soldiers, &[false], &mut giants, &open_ground());

        // The push is turned a little, so one pass leaves a sliver of the overlap.
        let apart = soldiers[0].distance(giants[0]);
        assert!(apart > BODY_RADIUS + GIANT_RADIUS - 0.02, "{apart}");
        let moved = [
            soldiers[0].distance(Vec2::new(0.5, 0.0)),
            giants[0].length(),
        ];
        assert!(
            (moved[1] / (moved[0] + moved[1]) - 0.1).abs() < 1e-3,
            "{moved:?}"
        );
    }

    #[test]
    fn two_giants_give_way_the_same() {
        let mut giants = [Vec2::ZERO, Vec2::new(0.6, 0.0)];

        push_off_giants(&mut [], &[], &mut giants, &open_ground());

        assert!(giants[0].distance(giants[1]) > 2.0 * GIANT_RADIUS - 0.03);
        let moved = [giants[0].length(), giants[1].distance(Vec2::new(0.6, 0.0))];
        assert!((moved[0] - moved[1]).abs() < 1e-4, "{moved:?}");
    }

    #[test]
    fn a_giant_does_not_touch_what_is_clear_of_it() {
        let mut soldiers = [Vec2::new(0.8, 0.0)];
        let mut giants = [Vec2::ZERO, Vec2::new(-1.0, 0.0)];

        push_off_giants(&mut soldiers, &[false], &mut giants, &open_ground());

        assert_eq!(soldiers, [Vec2::new(0.8, 0.0)]);
        assert_eq!(giants, [Vec2::ZERO, Vec2::new(-1.0, 0.0)]);
    }

    #[test]
    fn a_giant_does_not_push_a_soldier_into_the_water() {
        let river = map(&"..~..\n".repeat(5));
        let mut soldiers = [Vec2::new(-0.85, 0.0)];
        let mut giants = [Vec2::new(-1.4, 0.0)];

        push_off_giants(&mut soldiers, &[false], &mut giants, &river);

        assert!(river.standable(soldiers[0]), "{}", soldiers[0]);
    }

    #[test]
    fn march_walks_a_giant_at_its_speed_and_through_soldiers() {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.giants.speed = 1.5;
        settings.map = open_ground();
        let mut app = app(settings);
        app.update();
        let mut giant = Giant::at(Vec2::new(-3.0, -3.0));
        giant.route.push_back(Vec2::new(3.0, -3.0));
        let giant = app.world_mut().spawn(giant).id();
        let standing = app
            .world_mut()
            .spawn(Soldier::at(Vec2::new(-1.5, -3.0)))
            .id();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(200));
        app.update();
        let first = app.world().get::<Giant>(giant).unwrap().position;
        assert!(first.abs_diff_eq(Vec2::new(-2.7, -3.0), 1e-3), "{first}");

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(1000));
        app.update();

        let at = app.world().get::<Giant>(giant).unwrap().position;
        let soldier = app.world().get::<Soldier>(standing).unwrap().position;
        assert!(at.x > -1.7, "{at}");
        assert!(at.distance(soldier) >= 0.75, "{at} {soldier}");
    }

    #[rstest]
    #[case::both_change_places_in_one_wall(Some(1), Some(1), false)]
    #[case::each_in_another_wall(Some(1), Some(2), true)]
    #[case::only_one_changes_places(Some(1), None, true)]
    #[case::neither_does(None, None, true)]
    fn soldiers_who_change_places_pass_each_other(
        #[case] first: Option<u32>,
        #[case] second: Option<u32>,
        #[case] pushed: bool,
    ) {
        let start = [Vec2::ZERO, Vec2::new(0.2, 0.0)];
        let mut positions = start;
        let passing = [first, second].map(|wall| wall.and_then(Entity::from_raw_u32));

        push_apart(
            &mut positions,
            &[true; 2],
            &[true; 2],
            &passing,
            &open_ground(),
        );

        assert_eq!(positions != start, pushed);
    }

    #[test]
    fn leaves_soldiers_that_do_not_touch() {
        let mut positions = [Vec2::ZERO, Vec2::new(2.0 * BODY_RADIUS, 0.0)];
        let before = positions;

        push_apart(
            &mut positions,
            &[false; 2],
            &[false; 2],
            &[None; 2],
            &open_ground(),
        );

        assert_eq!(positions, before);
    }

    proptest! {
        #[test]
        fn a_crowd_at_the_water_is_never_pushed_in(
            crowd in prop::collection::vec((-1.2..-0.82_f32, -0.5..0.5_f32), 2..12)
        ) {
            let river = map(&"..~..\n".repeat(5));
            let mut positions: Vec<Vec2> = crowd.into_iter().map(Vec2::from).collect();

            push_apart(&mut positions, &[false; 12], &[false; 12], &[None; 12], &river);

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
                step(soldier, &ground, &TERRAIN, 3.0, FRAME);
            }
            let mut positions = soldiers.each_ref().map(|soldier| soldier.position);
            push_apart(&mut positions, &[true; 2], &[false; 2], &[None; 2], &ground);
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

    /// Where a soldier with a route to the east is after one step of `millis`. `formed` puts them in
    /// a wall, and `posted` sends them behind one.
    fn walked(
        formed: Option<bool>,
        posted: bool,
        wall_speed: f32,
        millis: u64,
        route: f32,
    ) -> (f32, usize) {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.warband.speed = 3.0;
        settings.wall.speed = wall_speed;
        settings.map = open_ground();
        let mut app = app(settings);
        app.update();
        let start = Vec2::new(-3.0, -3.0);
        let soldier = with_route(start, &[start + Vec2::X * route]);
        let id = app.world_mut().spawn(soldier).id();
        if let Some(formed) = formed {
            app.world_mut()
                .entity_mut(id)
                .insert(InWall::new(Entity::PLACEHOLDER, 0, formed));
        }
        if posted {
            app.world_mut().entity_mut(id).insert(Post(Vec2::ZERO));
        }
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(millis));
        app.update();
        let soldier = app.world().get::<Soldier>(id).unwrap();
        (soldier.position.x - start.x, soldier.route.len())
    }

    #[rstest]
    #[case::has_reached_the_wall(Some(true), false, 0.3)]
    #[case::still_runs_to_join(Some(false), false, 0.6)]
    #[case::in_no_wall(None, false, 0.6)]
    #[case::sent_behind_a_wall(None, true, 0.3)]
    fn a_wall_and_those_sent_behind_it_are_slow(
        #[case] formed: Option<bool>,
        #[case] posted: bool,
        #[case] distance: f32,
    ) {
        let (walked, _) = walked(formed, posted, 1.5, 200, 4.0);

        assert!((walked - distance).abs() < 1e-4, "{walked}");
    }

    #[test]
    fn a_very_slow_wall_does_not_make_a_soldier_give_up_beside_the_place() {
        // Each step is far less than a tenth of a running step.
        let (_, points_left) = walked(Some(true), false, 0.2, 16, 0.5);

        assert_eq!(points_left, 1);
    }

    #[test]
    fn the_plugin_keeps_a_wall_in_shape() {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.map = open_ground();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, MovementPlugin))
            .insert_resource(settings)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )));
        let places = [(0, 0), (0, 1), (1, 0)].map(|(rank, file)| Place {
            rank,
            file,
            position: Vec2::new(file.into(), rank.into()),
        });
        let wall = app
            .world_mut()
            .spawn(Wall {
                front: Front::new(Vec2::ZERO, Vec2::X, 2, 1.0).unwrap(),
                places: places.to_vec(),
            })
            .id();
        app.world_mut()
            .spawn((Soldier::at(Vec2::X), InWall::new(wall, 1, true)));
        let member = InWall::new(wall, 2, true);
        // Behind an empty front place, and pushed to the side of its own.
        let id = app
            .world_mut()
            .spawn((Soldier::at(Vec2::new(-0.5, 1.0)), member))
            .id();

        for _ in 0..40 {
            app.update();
        }

        let position = app.world().get::<Soldier>(id).unwrap().position;
        assert!(position.abs_diff_eq(Vec2::ZERO, 0.1), "{position}");
    }

    // Shields lock a wall, on the spot and on the march. A giant that is pressed into it gives all
    // the way.
    #[rstest]
    #[case::on_their_places(0.0, 0.0, false, true, false, true)]
    #[case::a_little_out(0.0, 0.3, false, true, false, true)]
    #[case::on_the_march(5.0, 0.0, true, true, false, true)]
    #[case::out_of_step_with_the_other(0.0, 0.6, false, true, false, false)]
    #[case::still_on_the_way_to_join(5.0, 0.0, true, false, false, false)]
    // Thrown together, they still stand as their places put them.
    #[case::thrown_by_a_swing(0.0, 0.0, false, true, true, false)]
    fn a_giant_cannot_push_a_soldier_who_is_in_the_ranks_of_a_wall(
        #[case] march: f32,
        #[case] out: f32,
        #[case] walks: bool,
        #[case] formed: bool,
        #[case] in_air: bool,
        #[case] locked: bool,
    ) {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.map = open_ground();
        let mut app = app(settings);
        app.update();
        let places = [0, 1].map(|file| Place {
            rank: 0,
            file,
            position: Vec2::new(f32::from(file) * 0.65, -2.0),
        });
        let wall = app
            .world_mut()
            .spawn(Wall {
                front: Front::new(Vec2::ZERO, Vec2::X, 2, 1.0).unwrap(),
                places: places.to_vec(),
            })
            .id();
        // Both have the same way still to go, and the first is `out` of step.
        let both = [(0, -out), (1, 0.0)].map(|(place, out)| {
            let goal = places[place].position;
            let mut soldier = Soldier::at(goal + Vec2::new(out, march));
            if walks {
                soldier.route.push_back(goal);
            }
            let member = InWall::new(wall, place, formed);
            app.world_mut().spawn((soldier, member)).id()
        });
        let [id, _] = both;
        if in_air {
            for thrown in both {
                // A slide to where they are, so that only a push moves them.
                let to = app.world().get::<Soldier>(thrown).unwrap().position;
                let knocked = Knocked {
                    to,
                    left: 1.0,
                    drowns: false,
                };
                app.world_mut().entity_mut(thrown).insert(knocked);
            }
        }
        let at = places[0].position + Vec2::new(-out, march);
        // A tenth of a tile into the soldier.
        let from = at - Vec2::Y * 0.7;
        let giant = app.world_mut().spawn(Giant::at(from)).id();

        app.update();

        let soldier = app.world().get::<Soldier>(id).unwrap().position;
        let giant = app.world().get::<Giant>(giant).unwrap().position;
        // A locked soldier gives none of the overlap, and any other nine tenths.
        assert_eq!(giant.distance(from) > 0.05, locked, "{giant}");
        if !walks {
            assert_eq!(soldier == at, locked, "{soldier}");
        }
        // The push is turned a little, so one pass leaves a sliver of the overlap.
        assert!(giant.distance(soldier) > BODY_RADIUS + GIANT_RADIUS - 0.03);
    }

    #[test]
    fn a_locked_soldier_gives_what_a_giant_has_no_room_for() {
        // Water from x = 0 to the right, so the giant has none behind it.
        let shore = map(&"...~~\n".repeat(5));
        let start = Vec2::new(0.19, 0.0);
        let mut soldiers = [start - Vec2::X * 0.7];
        let mut giants = [start];

        push_off_giants(&mut soldiers, &[true], &mut giants, &shore);

        let apart = soldiers[0].distance(giants[0]);
        assert!(apart > BODY_RADIUS + GIANT_RADIUS - 0.02, "{apart}");
        assert!(shore.standable(giants[0]), "{}", giants[0]);
    }

    // A giant that is well inside the ranks was there before they closed. To put it out in one go
    // would throw it, so it goes a little at a time and the soldier gives the rest.
    #[rstest]
    #[case::shallow(0.09, 0.09)]
    #[case::deep(0.3, 0.1)]
    fn shields_move_a_giant_only_so_far_in_one_push(
        #[case] overlap: f32,
        #[case] giant_moves: f32,
    ) {
        let start = Vec2::new(BODY_RADIUS + GIANT_RADIUS - overlap, 0.0);
        let mut soldiers = [Vec2::ZERO];
        let mut giants = [start];

        push_off_giants(&mut soldiers, &[true], &mut giants, &open_ground());

        let moved = giants[0].distance(start);
        assert!((moved - giant_moves).abs() < 1e-4, "{moved}");
        let gave = soldiers[0].length();
        assert!((gave - (overlap - giant_moves)).abs() < 1e-4, "{gave}");
    }

    // A new route often starts with a point that is just behind, which the giant then skips.
    #[rstest]
    #[case::straight_on(&[Vec2::new(3.0, 0.0)])]
    #[case::past_a_point_behind_it(&[Vec2::new(-0.2, 0.0), Vec2::new(3.0, 0.0)])]
    fn a_giant_faces_the_way_that_it_walks(#[case] route: &[Vec2]) {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.map = open_ground();
        let mut app = app(settings);
        app.update();
        let mut giant = Giant::at(Vec2::ZERO);
        giant.route = route.iter().copied().collect();
        let id = app.world_mut().spawn(giant).id();

        app.update();

        let facing = app.world().get::<Giant>(id).unwrap().facing;
        assert!(facing.abs_diff_eq(Vec2::X, 1e-3), "{facing}");
    }

    #[test]
    fn a_soldier_who_is_thrown_slides_and_does_not_walk() {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.map = open_ground();
        let mut app = app(settings);
        app.update();
        let goal = Vec2::new(-3.0, 3.0);
        let knocked = Knocked {
            to: Vec2::new(1.0, 0.0),
            left: 1.0 / KNOCK_SPEED,
            drowns: false,
        };
        let id = app
            .world_mut()
            .spawn((with_route(Vec2::ZERO, &[goal]), knocked))
            .id();
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(100));

        app.update();

        let soldier = app.world().get::<Soldier>(id).unwrap();
        assert!(
            soldier.position.abs_diff_eq(Vec2::new(0.8, 0.0), 1e-3),
            "{}",
            soldier.position
        );
        assert_eq!(soldier.route, [goal]);
    }

    // Thrown away from the last corner of the route, which counts as no progress to the spot.
    #[test]
    fn a_thrown_soldier_beside_the_spot_does_not_give_up_in_the_air() {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = 1;
        settings.map = open_ground();
        let mut app = app(settings);
        app.update();
        let goal = Vec2::new(0.2, 0.0);
        let knocked = Knocked {
            to: Vec2::new(-1.0, 0.0),
            left: 1.0 / KNOCK_SPEED,
            drowns: false,
        };
        let id = app
            .world_mut()
            .spawn((with_route(Vec2::ZERO, &[goal]), knocked))
            .id();

        app.update();

        let soldier = app.world().get::<Soldier>(id).unwrap();
        assert_eq!(soldier.route, [goal]);
    }

    #[test]
    fn a_push_into_water_slides_along_the_edge() {
        let river = map(&"..~..\n".repeat(5));
        // The second soldier is at the water edge and is pushed towards the water and down.
        let edge = Vec2::new(-0.81, 0.1);
        let mut positions = [Vec2::new(-1.1, -0.1), edge];

        push_apart(&mut positions, &[false; 2], &[false; 2], &[None; 2], &river);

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

    /// Where the warband is after an order and frames of the given lengths, in microseconds.
    fn after_frames(frames: &[u64]) -> Vec<Vec2> {
        let settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        let (map, terrain) = (settings.map.clone(), settings.terrain.clone());
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, MovementPlugin))
            .insert_resource(settings)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
            .add_systems(Startup, spawn_warband);
        app.update();
        let mut soldiers = app.world_mut().query::<&mut Soldier>();
        let mut all: Vec<_> = soldiers.iter_mut(app.world_mut()).collect();
        order_move(
            &map,
            &terrain,
            all.iter_mut().map(|soldier| &mut **soldier),
            Vec2::new(-15.0, -9.0),
            |_| true,
        );
        for &micros in frames {
            app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_micros(
                micros,
            )));
            app.update();
        }
        soldiers
            .iter(app.world())
            .map(|soldier| soldier.position)
            .collect()
    }

    #[test]
    fn moves_in_sixty_steps_a_second() {
        let mut app = App::new();

        app.add_plugins(MovementPlugin);

        let step = app.world().resource::<Time<Fixed>>().timestep();
        assert_eq!(step, Duration::from_secs_f64(1.0 / 60.0));
    }

    // Each list is 3.008 seconds, which ends well inside a step.
    #[rstest]
    #[case::fast_screen(&[8_000; 376])]
    #[case::slow_screen(&[47_000; 64])]
    #[case::uneven_frames(&[5_000, 11_000].repeat(188))]
    fn the_frame_rate_does_not_change_where_soldiers_go(#[case] frames: &[u64]) {
        assert_eq!(after_frames(frames), after_frames(&[16_000; 188]));
    }

    #[test]
    fn a_soldier_over_the_edge_is_never_pushed_into_the_water() {
        let river = map(&"..~..\n".repeat(5));
        // The second soldier already hangs over the water, and every way the push goes is wet.
        let mut positions = [Vec2::new(-0.8, 0.1), Vec2::new(-0.6, 0.1)];

        push_apart(&mut positions, &[false; 2], &[false; 2], &[None; 2], &river);

        assert!(river.walkable(positions[1]), "{}", positions[1]);
    }

    #[test]
    fn a_group_that_is_not_ordered_stays_behind() {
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
            Vec2::new(18.0, -2.0),
            |_| true,
        );
        for _ in 0..60 * 40 {
            app.update();
        }
        let before: Vec<Vec2> = soldiers
            .iter(app.world())
            .map(|soldier| soldier.position)
            .collect();
        let mut all: Vec<_> = soldiers.iter_mut(app.world_mut()).collect();
        all.sort_by(|a, b| b.position.x.total_cmp(&a.position.x));
        order_move(
            &map,
            &terrain,
            all.iter_mut().take(15).map(|soldier| &mut **soldier),
            Vec2::new(-3.0, 8.0),
            |_| true,
        );
        let mut by_x = before.clone();
        by_x.sort_by(|a, b| b.x.total_cmp(&a.x));
        let left_behind = &by_x[15..];

        for _ in 0..60 * 40 {
            app.update();
        }

        let after = soldiers.iter(app.world()).map(|soldier| soldier.position);
        for (was, now) in before.iter().zip(after) {
            if left_behind.contains(was) {
                assert!(was.distance(now) < 8.0, "{was} was carried to {now}");
            }
        }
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

    #[test]
    fn a_soldier_close_to_its_spot_walks_the_rest_of_the_way() {
        let spot = Vec2::new(0.5, 0.0);
        let soldiers = vec![with_route(Vec2::ZERO, &[spot])];

        let ends = marched(&"..........\n".repeat(10), soldiers, 1);

        assert_eq!(ends, [(spot, 0)]);
    }

    /// The soldiers after one step of `millis`, with the warband speed set to `speed`.
    fn after_one_long_step(speed: f32, millis: u64, soldiers: Vec<Soldier>) -> Vec<Vec2> {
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
    fn a_long_step_loses_no_walking_time() {
        let walker = with_route(Vec2::new(0.0, -3.0), &[Vec2::new(3.0, -3.0)]);

        let ends = after_one_long_step(3.0, 250, vec![walker]);

        assert!(
            ends[0].abs_diff_eq(Vec2::new(0.75, -3.0), 1e-4),
            "{}",
            ends[0]
        );
    }

    #[rstest]
    #[case::in_a_long_step(3.0, 250)]
    #[case::at_a_high_speed(20.0, 35)]
    fn a_soldier_does_not_walk_past_another(#[case] speed: f32, #[case] millis: u64) {
        let walker = with_route(Vec2::new(0.0, -3.0), &[Vec2::new(3.0, -3.0)]);
        let stander = Soldier::at(Vec2::new(0.6, -3.0));

        let ends = after_one_long_step(speed, millis, vec![walker, stander]);

        assert!(ends[0].x < ends[1].x, "{} passed {}", ends[0], ends[1]);
    }

    #[test]
    fn a_push_into_water_below_slides_along_the_edge() {
        let river = map(".....\n.....\n~~~~~\n");
        // The second soldier is at the water edge and is pushed down and to the right.
        let edge = Vec2::new(0.1, 0.19);
        let mut positions = [Vec2::new(-0.1, -0.11), edge];

        push_apart(&mut positions, &[false; 2], &[false; 2], &[None; 2], &river);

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
            |_| true,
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
            |_| true,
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
            |_| true,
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
