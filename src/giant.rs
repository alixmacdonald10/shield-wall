//! The giants: when they wake, whom they walk to and how they swing.

use std::{collections::VecDeque, f32::consts::FRAC_PI_3, iter};

use bevy::prelude::*;

use crate::{
    battle::Health,
    map::{BODY_RADIUS, TileMap},
    route::plan,
    settings::{Settings, TerrainSettings},
    soldier::Soldier,
    spots::nearest_standable,
};

/// Half of the width of a giant.
pub const GIANT_RADIUS: f32 = 0.5;
pub const GIANT_HEIGHT: f32 = 2.4;
/// Half of the angle that a swing covers: this much to each side of where the giant faces.
pub const SWING_HALF_ANGLE: f32 = FRAC_PI_3;
/// A giant walks up until it all but touches a soldier before it swings. That is inside the reach of
/// a soldier, so that one who holds their ground can hit back, and in a wall those beside them can
/// too.
const SWING_DISTANCE: f32 = GIANT_RADIUS + BODY_RADIUS + 0.05;
/// The time between two searches for the nearest soldier.
const LOOK_SECONDS: f32 = 0.25;
/// How far the giants start from the top edge of the map, and from each other, in tiles.
const START_FROM_EDGE: f32 = 4.0;
const START_SPACING: f32 = 4.0;

/// A giant on the ground plane, as (world X, world Z).
#[derive(Component, Debug)]
pub struct Giant {
    pub position: Vec2,
    /// The points that are still to walk to, the next one first.
    pub route: VecDeque<Vec2>,
    pub act: Act,
}

impl Giant {
    #[must_use]
    pub fn at(position: Vec2) -> Self {
        Self {
            position,
            route: VecDeque::new(),
            act: Act::Asleep,
        }
    }
}

/// What a giant does now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Asleep,
    /// Walks to the nearest soldier, and searches for that soldier again after `look_in` seconds.
    Walking {
        look_in: f32,
    },
    /// The swing lands after `left` seconds, in front of `facing`.
    WindingUp {
        facing: Vec2,
        left: f32,
    },
    Resting {
        left: f32,
    },
}

/// The middle of the box of a giant that stands at the point.
#[must_use]
pub fn giant_centre(map: &TileMap, position: Vec2) -> Vec3 {
    let height = map.ground_height(position) + GIANT_HEIGHT / 2.0;
    Vec3::new(position.x, height, position.y)
}

/// True when a swing from `from`, towards `facing`, reaches the point.
#[must_use]
pub fn in_swing(from: Vec2, facing: Vec2, point: Vec2, reach: f32) -> bool {
    let to = point - from;
    to.length() <= reach && to.normalize_or_zero().dot(facing) >= SWING_HALF_ANGLE.cos()
}

/// Replaces all giants with new, sleeping ones in a row near the top of the map.
pub fn spawn_giants(
    mut commands: Commands,
    settings: Res<Settings>,
    old_giants: Query<Entity, With<Giant>>,
) {
    for giant in &old_giants {
        commands.entity(giant).despawn();
    }
    let map = &settings.map;
    let count = settings.giants.count;
    let middle = f32::from(count.saturating_sub(1)) / 2.0;
    // A row that is wider than the map stands closer together.
    let spacing = START_SPACING.min(map.half_extent().x * 2.0 / f32::from(count));
    let top = START_FROM_EDGE - map.half_extent().y;
    for index in 0..count {
        let spot = Vec2::new((f32::from(index) - middle) * spacing, top);
        if let Some(position) = nearest_standable(map, spot) {
            commands.spawn((Giant::at(position), Health::full(settings.giants.health)));
        }
    }
}

/// A soldier who comes close to one giant wakes all of them.
pub fn wake_giants(
    settings: Res<Settings>,
    soldiers: Query<&Soldier>,
    mut giants: Query<&mut Giant>,
) {
    let close = settings.giants.wake_distance;
    let disturbed = giants.iter().any(|giant| {
        soldiers
            .iter()
            .any(|soldier| soldier.position.distance(giant.position) <= close)
    });
    if !disturbed {
        return;
    }
    let mut woken = 0;
    for mut giant in &mut giants {
        if giant.act == Act::Asleep {
            giant.act = Act::Walking { look_in: 0.0 };
            woken += 1;
        }
    }
    if woken > 0 {
        info!(giants = woken, "the giants wake");
    }
}

/// Takes each awake giant one step on: walk to the nearest soldier, wind up, swing, rest.
pub fn drive_giants(
    time: Res<Time>,
    settings: Res<Settings>,
    mut giants: Query<&mut Giant>,
    mut soldiers: Query<(&Soldier, &mut Health)>,
) {
    let numbers = &settings.giants;
    let seconds = time.delta_secs();
    for mut giant in &mut giants {
        let from = giant.position;
        match giant.act {
            Act::Asleep => {}
            Act::Walking { look_in } => {
                let close = soldiers
                    .iter()
                    .map(|(soldier, _)| soldier.position)
                    .filter(|spot| from.distance(*spot) <= SWING_DISTANCE)
                    .min_by(|a, b| {
                        from.distance_squared(*a)
                            .total_cmp(&from.distance_squared(*b))
                    });
                if let Some(prey) = close {
                    giant.route.clear();
                    giant.act = Act::WindingUp {
                        facing: (prey - from).try_normalize().unwrap_or(Vec2::Y),
                        left: numbers.wind_up_seconds,
                    };
                } else if look_in <= 0.0 {
                    let prey = soldiers.iter().map(|(soldier, _)| soldier.position);
                    giant.route = shortest_walk(&settings.map, &settings.terrain, from, prey)
                        .unwrap_or_default();
                    giant.act = Act::Walking {
                        look_in: LOOK_SECONDS,
                    };
                } else {
                    giant.act = Act::Walking {
                        look_in: look_in - seconds,
                    };
                }
            }
            Act::WindingUp { facing, left } if left > seconds => {
                giant.act = Act::WindingUp {
                    facing,
                    left: left - seconds,
                };
            }
            Act::WindingUp { facing, .. } => {
                // TODO: a shield wall gives no protection yet, so it mostly loses. A wall must take
                // far less damage from the front, more rows more so. Then set how hard giants hit.
                for (soldier, mut health) in &mut soldiers {
                    if in_swing(from, facing, soldier.position, numbers.reach) {
                        health.left -= numbers.damage;
                    }
                }
                giant.act = Act::Resting {
                    left: numbers.rest_seconds,
                };
            }
            Act::Resting { left } if left > seconds => {
                giant.act = Act::Resting {
                    left: left - seconds,
                };
            }
            Act::Resting { .. } => giant.act = Act::Walking { look_in: 0.0 },
        }
    }
}

/// The route to the soldier who is the shortest walk away, or `None` when no soldier can be reached.
/// A soldier across the river can be near in a straight line and far to walk to.
fn shortest_walk(
    map: &TileMap,
    terrain: &TerrainSettings,
    from: Vec2,
    soldiers: impl Iterator<Item = Vec2>,
) -> Option<VecDeque<Vec2>> {
    let mut soldiers: Vec<Vec2> = soldiers.collect();
    soldiers.sort_by(|a, b| {
        from.distance_squared(*a)
            .total_cmp(&from.distance_squared(*b))
    });
    let mut best: Option<(f32, VecDeque<Vec2>)> = None;
    for soldier in soldiers {
        // No walk is shorter than the straight line, so no soldier further off can be nearer.
        if best
            .as_ref()
            .is_some_and(|(shortest, _)| *shortest <= from.distance(soldier))
        {
            break;
        }
        let Some(route) = plan(map, terrain, from, soldier) else {
            continue;
        };
        let length = iter::once(&from)
            .chain(&route)
            .zip(&route)
            .map(|(start, end)| start.distance(*end))
            .sum();
        if best.as_ref().is_none_or(|(shortest, _)| length < *shortest) {
            best = Some((length, route));
        }
    }
    best.map(|(_, route)| route)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::ecs::system::RunSystemOnce;
    use rstest::rstest;

    use super::*;

    /// 20 by 20 tiles of grass, from -10 to 10.
    fn settings(rows: &str) -> Settings {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.giants.reach = 2.0;
        settings.giants.damage = 40.0;
        settings.giants.wind_up_seconds = 1.0;
        settings.giants.rest_seconds = 2.0;
        settings.giants.wake_distance = 6.0;
        settings.map = TileMap::parse(rows).unwrap();
        settings
    }

    fn open_ground() -> String {
        format!("{}\n", ".".repeat(20)).repeat(20)
    }

    fn app(rows: &str) -> App {
        let mut app = App::new();
        app.insert_resource(settings(rows)).init_resource::<Time>();
        app
    }

    fn soldier(app: &mut App, position: Vec2) -> Entity {
        app.world_mut()
            .spawn((Soldier::at(position), Health::full(100.0)))
            .id()
    }

    fn giant(app: &mut App, position: Vec2, act: Act) -> Entity {
        let mut giant = Giant::at(position);
        giant.act = act;
        app.world_mut().spawn(giant).id()
    }

    fn get(app: &App, id: Entity) -> &Giant {
        app.world().get::<Giant>(id).unwrap()
    }

    fn health(app: &App, id: Entity) -> f32 {
        app.world().get::<Health>(id).unwrap().left
    }

    fn drive(app: &mut App, seconds: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(seconds));
        app.world_mut().run_system_once(drive_giants).unwrap();
    }

    const WALKING: Act = Act::Walking { look_in: 0.0 };

    fn giants(app: &mut App) -> Vec<(Vec2, Act, f32)> {
        let mut found: Vec<_> = app
            .world_mut()
            .query::<(&Giant, &Health)>()
            .iter(app.world())
            .map(|(giant, health)| (giant.position, giant.act, health.full))
            .collect();
        found.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        found
    }

    #[test]
    fn a_restart_puts_new_sleeping_giants_in_a_row_near_the_top() {
        let mut app = app(&open_ground());

        app.world_mut().run_system_once(spawn_giants).unwrap();
        app.world_mut().run_system_once(spawn_giants).unwrap();

        let health = app.world().resource::<Settings>().giants.health;
        assert_eq!(
            giants(&mut app),
            [-4.0, 0.0, 4.0].map(|x| (Vec2::new(x, -6.0), Act::Asleep, health))
        );
    }

    #[test]
    fn a_row_too_wide_for_the_map_stands_closer_together() {
        let mut app = app(&format!("{}\n", ".".repeat(10)).repeat(20));
        app.world_mut().resource_mut::<Settings>().giants.count = 5;

        app.world_mut().run_system_once(spawn_giants).unwrap();

        let places: Vec<f32> = giants(&mut app).iter().map(|(at, ..)| at.x).collect();
        assert_eq!(places, [-4.0, -2.0, 0.0, 2.0, 4.0]);
    }

    #[rstest]
    #[case::close_to_one(6.0, true)]
    #[case::too_far_from_both(6.1, false)]
    fn a_soldier_who_comes_close_wakes_all_giants(#[case] distance: f32, #[case] wakes: bool) {
        let mut app = app(&open_ground());
        let near = giant(&mut app, Vec2::new(0.0, -8.0), Act::Asleep);
        let far = giant(&mut app, Vec2::new(8.0, -8.0), Act::Asleep);
        soldier(&mut app, Vec2::new(0.0, -8.0 + distance));

        app.world_mut().run_system_once(wake_giants).unwrap();

        let expected = if wakes { WALKING } else { Act::Asleep };
        assert_eq!(get(&app, near).act, expected);
        assert_eq!(get(&app, far).act, expected);
    }

    #[test]
    fn waking_does_not_break_off_a_swing() {
        let mut app = app(&open_ground());
        let resting = Act::Resting { left: 1.0 };
        let id = giant(&mut app, Vec2::ZERO, resting);
        soldier(&mut app, Vec2::X);

        app.world_mut().run_system_once(wake_giants).unwrap();

        assert_eq!(get(&app, id).act, resting);
    }

    #[test]
    fn a_sleeping_giant_does_nothing() {
        let mut app = app(&open_ground());
        let id = giant(&mut app, Vec2::ZERO, Act::Asleep);
        soldier(&mut app, Vec2::X);

        drive(&mut app, 0.1);

        assert_eq!(get(&app, id).act, Act::Asleep);
        assert_eq!(get(&app, id).route.len(), 0);
    }

    #[test]
    fn a_giant_walks_to_the_nearest_soldier() {
        let mut app = app(&open_ground());
        let id = giant(&mut app, Vec2::ZERO, WALKING);
        soldier(&mut app, Vec2::new(8.0, 0.0));
        soldier(&mut app, Vec2::new(0.0, 5.0));
        soldier(&mut app, Vec2::new(-7.0, 0.0));

        drive(&mut app, 0.1);

        assert_eq!(get(&app, id).route.back(), Some(&Vec2::new(0.0, 5.0)));
    }

    #[test]
    fn a_soldier_across_the_river_is_not_the_nearest() {
        // Water in row 9, so from y = -1 to 0, with a ford at the far right.
        let grass = ".".repeat(20) + "\n";
        let river = "~".repeat(18) + "==\n";
        let rows = [grass.repeat(9), river, grass.repeat(10)].concat();
        let mut app = app(&rows);
        let id = giant(&mut app, Vec2::new(-8.0, -3.0), WALKING);
        // 5 tiles away in a straight line, but over 30 to walk.
        soldier(&mut app, Vec2::new(-8.0, 2.0));
        soldier(&mut app, Vec2::new(4.0, -3.0));

        drive(&mut app, 0.1);

        assert_eq!(get(&app, id).route.back(), Some(&Vec2::new(4.0, -3.0)));
    }

    #[test]
    fn a_giant_searches_again_only_after_a_while() {
        let mut app = app(&open_ground());
        let id = giant(&mut app, Vec2::ZERO, WALKING);
        let prey = soldier(&mut app, Vec2::new(0.0, 5.0));
        drive(&mut app, 0.1);
        app.world_mut().get_mut::<Soldier>(prey).unwrap().position = Vec2::new(5.0, 0.0);

        drive(&mut app, 0.2);
        assert_eq!(get(&app, id).route.back(), Some(&Vec2::new(0.0, 5.0)));

        drive(&mut app, 0.1);
        drive(&mut app, 0.1);
        assert_eq!(get(&app, id).route.back(), Some(&Vec2::new(5.0, 0.0)));
    }

    #[test]
    fn a_giant_with_no_one_left_stands() {
        let mut app = app(&open_ground());
        let id = giant(&mut app, Vec2::ZERO, WALKING);
        app.world_mut()
            .get_mut::<Giant>(id)
            .unwrap()
            .route
            .push_back(Vec2::X);

        drive(&mut app, 0.1);

        assert_eq!(get(&app, id).route.len(), 0);
    }

    #[rstest]
    #[case::close_enough(0.84, true)]
    #[case::a_step_too_far(0.86, false)]
    fn a_swing_starts_at_a_soldier_who_is_close(#[case] distance: f32, #[case] swings: bool) {
        let mut app = app(&open_ground());
        let id = giant(&mut app, Vec2::ZERO, WALKING);
        soldier(&mut app, Vec2::new(0.0, distance));
        app.world_mut()
            .get_mut::<Giant>(id)
            .unwrap()
            .route
            .push_back(Vec2::X);

        drive(&mut app, 0.1);

        let winding = matches!(
            get(&app, id).act,
            Act::WindingUp { facing, left } if facing.abs_diff_eq(Vec2::Y, 1e-5) && left > 0.99
        );
        assert_eq!(winding, swings, "{:?}", get(&app, id));
        // A giant stands still while it swings.
        assert_eq!(get(&app, id).route.is_empty(), swings);
    }

    #[test]
    fn a_swing_lands_after_the_wind_up_on_everyone_in_front() {
        let mut app = app(&open_ground());
        let id = giant(
            &mut app,
            Vec2::ZERO,
            Act::WindingUp {
                facing: Vec2::Y,
                left: 1.0,
            },
        );
        let in_front = [Vec2::new(0.0, 1.9), Vec2::new(0.8, 0.8)].map(|at| soldier(&mut app, at));
        let safe =
            [Vec2::new(0.0, -1.0), Vec2::new(0.0, 2.1), Vec2::X].map(|at| soldier(&mut app, at));

        drive(&mut app, 0.9);
        assert_eq!(in_front.map(|s| health(&app, s)), [100.0, 100.0]);

        drive(&mut app, 0.2);

        assert_eq!(in_front.map(|s| health(&app, s)), [60.0, 60.0]);
        assert_eq!(safe.map(|s| health(&app, s)), [100.0, 100.0, 100.0]);
        assert_eq!(get(&app, id).act, Act::Resting { left: 2.0 });
    }

    #[test]
    fn a_giant_rests_after_a_swing_and_then_walks_again() {
        let mut app = app(&open_ground());
        let id = giant(&mut app, Vec2::ZERO, Act::Resting { left: 2.0 });
        soldier(&mut app, Vec2::X);

        drive(&mut app, 1.5);
        assert_eq!(get(&app, id).act, Act::Resting { left: 0.5 });

        drive(&mut app, 0.6);
        assert_eq!(get(&app, id).act, WALKING);
    }

    #[rstest]
    #[case::straight_ahead(Vec2::new(0.0, 2.0), true)]
    #[case::too_far(Vec2::new(0.0, 2.01), false)]
    #[case::just_inside_the_side(Vec2::new(0.85, 0.5), true)]
    #[case::just_outside_the_side(Vec2::new(0.9, 0.5), false)]
    #[case::the_other_side(Vec2::new(-0.85, 0.5), true)]
    #[case::behind(Vec2::new(0.0, -0.5), false)]
    #[case::on_the_same_point(Vec2::ZERO, false)]
    fn a_swing_covers_a_fan_in_front(#[case] point: Vec2, #[case] hit: bool) {
        assert_eq!(in_swing(Vec2::ZERO, Vec2::Y, point, 2.0), hit);
    }

    #[test]
    fn a_giant_stands_on_the_ground_under_it() {
        let map = TileMap::parse("=.\n").unwrap();

        let centre = giant_centre(&map, Vec2::new(-0.5, 0.0));

        assert!(centre.abs_diff_eq(Vec3::new(-0.5, -0.15 + GIANT_HEIGHT / 2.0, 0.0), 1e-5));
    }
}
