//! The giants: when they wake, whom they walk to and how they swing.

use std::{collections::VecDeque, f32::consts::FRAC_PI_3, iter};

use bevy::prelude::*;

use crate::{
    battle::Health,
    knockback::Knocked,
    map::{BODY_RADIUS, TileMap},
    route::plan,
    settings::{Settings, TerrainSettings},
    shields::{Shields, shields_of},
    soldier::Soldier,
    spots::nearest_standable,
    stamina::Stamina,
    wall::{InWall, Wall},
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
/// The cosine of the widest angle from straight behind a giant that is still its back: 60 degrees.
const BACK_COS: f32 = 0.5;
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
    /// The way that its face is turned, a unit vector. It does not turn while it swings or rests.
    pub facing: Vec2,
}

impl Giant {
    #[must_use]
    pub fn at(position: Vec2) -> Self {
        Self {
            position,
            route: VecDeque::new(),
            act: Act::Asleep,
            // Towards the warband.
            facing: Vec2::Y,
        }
    }

    /// True when `point` is behind the back of the giant.
    #[must_use]
    pub fn behind(&self, point: Vec2) -> bool {
        (point - self.position).normalize_or_zero().dot(self.facing) <= -BACK_COS
    }
}

/// What a swing reads and changes of a soldier.
type Target = (
    Entity,
    &'static Soldier,
    &'static mut Health,
    Option<&'static InWall>,
    Has<Knocked>,
    &'static Stamina,
);

/// What a giant does now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Asleep,
    /// Walks to the nearest soldier, and searches for that soldier again after `look_in` seconds.
    Walking {
        look_in: f32,
    },
    /// The swing lands after `left` seconds, in front of the giant.
    WindingUp {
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

/// Hurts each soldier in the fan of a swing from `from`, towards `facing`. Shields take most of it
/// from the front, a tired soldier takes more, and one who is not braced is thrown back.
fn land_swing(
    commands: &mut Commands,
    settings: &Settings,
    walls: &Query<&Wall>,
    soldiers: &mut Query<Target>,
    from: Vec2,
    facing: Vec2,
) {
    let numbers = &settings.giants;
    let ranks = soldiers
        .iter()
        .map(|(_, soldier, _, in_wall, in_air, _)| (soldier.position, in_wall, in_air));
    let covers = shields_of(ranks, walls, settings.wall.spacing);
    for ((id, soldier, mut health, _, _, stamina), cover) in soldiers.iter_mut().zip(covers) {
        if !in_swing(from, facing, soldier.position, numbers.reach) {
            continue;
        }
        let through = cover
            .filter(|cover| cover.face(soldier.position, from))
            .map_or(1.0, |cover| settings.wall.let_through(cover.depth));
        let exhaustion = if stamina.tired {
            settings.stamina.exhausted_damage
        } else {
            1.0
        };
        health.left -= numbers.damage * through * exhaustion;
        let braced = cover.is_some_and(Shields::braced);
        if health.left > 0.0 && !braced && numbers.knockback > 0.0 {
            let away = (soldier.position - from).try_normalize().unwrap_or(facing);
            commands.entity(id).insert(Knocked::thrown(
                &settings.map,
                soldier.position,
                away,
                numbers.knockback,
            ));
        }
    }
}

/// Takes each awake giant one step on: walk to the nearest soldier, wind up, swing, rest.
pub fn drive_giants(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<Settings>,
    walls: Query<&Wall>,
    mut giants: Query<&mut Giant>,
    mut soldiers: Query<Target>,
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
                    .map(|(_, soldier, ..)| soldier.position)
                    .filter(|spot| from.distance(*spot) <= SWING_DISTANCE)
                    .min_by(|a, b| {
                        from.distance_squared(*a)
                            .total_cmp(&from.distance_squared(*b))
                    });
                if let Some(prey) = close {
                    giant.route.clear();
                    giant.facing = (prey - from).try_normalize().unwrap_or(giant.facing);
                    giant.act = Act::WindingUp {
                        left: numbers.wind_up_seconds,
                    };
                } else if look_in <= 0.0 {
                    let prey = soldiers.iter().map(|(_, soldier, ..)| soldier.position);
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
            Act::WindingUp { left } if left > seconds => {
                giant.act = Act::WindingUp {
                    left: left - seconds,
                };
            }
            Act::WindingUp { .. } => {
                let facing = giant.facing;
                land_swing(
                    &mut commands,
                    &settings,
                    &walls,
                    &mut soldiers,
                    from,
                    facing,
                );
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
    use crate::{
        stamina::Stamina,
        wall::{Front, Place},
    };

    /// 20 by 20 tiles of grass, from -10 to 10.
    fn settings(rows: &str) -> Settings {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.giants.reach = 2.0;
        settings.giants.damage = 40.0;
        settings.giants.wind_up_seconds = 1.0;
        settings.giants.rest_seconds = 2.0;
        settings.giants.wake_distance = 6.0;
        settings.giants.knockback = 1.5;
        settings.wall.front_damage = 0.5;
        settings.wall.depth_damage = 0.5;
        settings.stamina.exhausted_damage = 2.0;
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
            Act::WindingUp { left } if left > 0.99
        ) && get(&app, id).facing.abs_diff_eq(Vec2::Y, 1e-5);
        assert_eq!(winding, swings, "{:?}", get(&app, id));
        // A giant stands still while it swings.
        assert_eq!(get(&app, id).route.is_empty(), swings);
    }

    #[test]
    fn a_swing_lands_after_the_wind_up_on_everyone_in_front() {
        let mut app = app(&open_ground());
        let id = giant(&mut app, Vec2::ZERO, Act::WindingUp { left: 1.0 });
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

    /// A wall that faces the giant at (0, 0) from below it, one soldier on each `(rank, file)`, the
    /// first of them 1 tile away. The giant has its swing ready.
    fn wall_before_a_giant(
        app: &mut App,
        places: &[(u16, u16)],
        facing_the_giant: bool,
        formed: bool,
    ) -> Vec<Entity> {
        let spacing = 0.65;
        app.world_mut().resource_mut::<Settings>().wall.spacing = spacing;
        let spots: Vec<Place> = places
            .iter()
            .map(|&(rank, file)| Place {
                rank,
                file,
                position: Vec2::new(f32::from(file), f32::from(rank)) * spacing
                    + Vec2::new(0.0, 1.0),
            })
            .collect();
        // Drawn to the right, a line faces up, at the giant.
        let drawn = if facing_the_giant {
            Vec2::X
        } else {
            Vec2::NEG_X
        };
        let front = Front::new(Vec2::ZERO, drawn, places.len(), spacing).unwrap();
        let wall = app
            .world_mut()
            .spawn(Wall {
                front,
                places: spots.clone(),
            })
            .id();
        spots
            .iter()
            .enumerate()
            .map(|(place, spot)| {
                let id = soldier(app, spot.position);
                let member = InWall::new(wall, place, formed);
                app.world_mut().entity_mut(id).insert(member);
                id
            })
            .collect()
    }

    fn swing(app: &mut App) {
        giant(app, Vec2::ZERO, Act::WindingUp { left: 0.05 });
        drive(app, 0.1);
    }

    // A swing does 40, shields let half of it through, and each soldier more in a column halves that.
    #[rstest]
    #[case::one_rank(&[(0, 0), (0, 1)], true, true, false, 80.0)]
    #[case::two_ranks(&[(0, 0), (1, 0)], true, true, false, 90.0)]
    #[case::from_behind(&[(0, 0), (1, 0)], false, true, false, 60.0)]
    #[case::not_yet_joined(&[(0, 0), (1, 0)], true, false, false, 60.0)]
    #[case::in_the_air_from_an_earlier_swing(&[(0, 0), (1, 0)], true, true, true, 60.0)]
    fn shields_take_most_of_a_swing_from_the_front(
        #[case] places: &[(u16, u16)],
        #[case] facing_the_giant: bool,
        #[case] formed: bool,
        #[case] in_air: bool,
        #[case] left: f32,
    ) {
        let mut app = app(&open_ground());
        let wall = wall_before_a_giant(&mut app, places, facing_the_giant, formed);
        if in_air {
            for &id in &wall {
                let to = app.world().get::<Soldier>(id).unwrap().position;
                let knocked = Knocked {
                    to,
                    left: 1.0,
                    drowns: false,
                };
                app.world_mut().entity_mut(id).insert(knocked);
            }
        }

        swing(&mut app);

        assert!(
            (health(&app, wall[0]) - left).abs() < 1e-4,
            "{}",
            health(&app, wall[0])
        );
    }

    // As above, and the soldier who is hit is tired.
    #[rstest]
    #[case::in_two_ranks(&[(0, 0), (1, 0)], true, 80.0)]
    #[case::with_the_shields_the_wrong_way(&[(0, 0), (1, 0)], false, 20.0)]
    fn a_tired_soldier_takes_more_of_a_swing(
        #[case] places: &[(u16, u16)],
        #[case] facing_the_giant: bool,
        #[case] left: f32,
    ) {
        let mut app = app(&open_ground());
        let wall = wall_before_a_giant(&mut app, places, facing_the_giant, true);
        app.world_mut().get_mut::<Stamina>(wall[0]).unwrap().tired = true;

        swing(&mut app);

        assert!(
            (health(&app, wall[0]) - left).abs() < 1e-4,
            "{}",
            health(&app, wall[0])
        );
    }

    #[rstest]
    #[case::one_rank(&[(0, 0), (0, 1)], true, true, true)]
    #[case::two_ranks(&[(0, 0), (1, 0)], true, true, false)]
    // Braced holds from every side.
    #[case::two_ranks_hit_from_behind(&[(0, 0), (1, 0)], false, true, false)]
    #[case::two_ranks_not_yet_joined(&[(0, 0), (1, 0)], true, false, true)]
    fn a_swing_throws_back_only_those_who_are_not_braced(
        #[case] places: &[(u16, u16)],
        #[case] facing_the_giant: bool,
        #[case] formed: bool,
        #[case] thrown: bool,
    ) {
        let mut app = app(&open_ground());
        let wall = wall_before_a_giant(&mut app, places, facing_the_giant, formed);

        swing(&mut app);

        for id in wall {
            assert_eq!(app.world().get::<Knocked>(id).is_some(), thrown);
        }
    }

    #[test]
    fn a_swing_throws_a_soldier_away_from_the_giant() {
        let mut app = app(&open_ground());
        let id = soldier(&mut app, Vec2::new(1.0, 1.0));
        app.world_mut().resource_mut::<Settings>().giants.knockback = 2.0;
        giant(&mut app, Vec2::ZERO, Act::WindingUp { left: 0.05 });
        let mut facing = app.world_mut().query::<&mut Giant>();
        facing.single_mut(app.world_mut()).unwrap().facing = Vec2::ONE.normalize();

        drive(&mut app, 0.1);

        let to = app.world().get::<Knocked>(id).unwrap().to;
        let expected = Vec2::new(1.0, 1.0) + Vec2::ONE.normalize() * 2.0;
        assert!(to.distance(expected) < 1e-4, "{to}");
    }

    #[rstest]
    #[case::killed(40.0, 1.5)]
    #[case::no_knockback_in_the_settings(100.0, 0.0)]
    fn some_are_not_thrown(#[case] health: f32, #[case] knockback: f32) {
        let mut app = app(&open_ground());
        app.world_mut().resource_mut::<Settings>().giants.knockback = knockback;
        let id = soldier(&mut app, Vec2::Y);
        app.world_mut().get_mut::<Health>(id).unwrap().left = health;

        swing(&mut app);

        assert!(app.world().get::<Knocked>(id).is_none());
    }

    #[test]
    fn a_giant_faces_the_one_that_it_swings_at() {
        let mut app = app(&open_ground());
        let id = giant(&mut app, Vec2::ZERO, WALKING);
        let prey = soldier(&mut app, Vec2::new(-0.8, 0.0));

        drive(&mut app, 0.1);
        assert!(get(&app, id).facing.abs_diff_eq(Vec2::NEG_X, 1e-5));

        // It does not follow its prey round while it swings and rests.
        app.world_mut().get_mut::<Soldier>(prey).unwrap().position = Vec2::new(0.0, 0.8);
        drive(&mut app, 0.5);
        drive(&mut app, 1.0);
        drive(&mut app, 0.5);
        assert!(matches!(get(&app, id).act, Act::Resting { .. }));
        assert!(get(&app, id).facing.abs_diff_eq(Vec2::NEG_X, 1e-5));
    }

    // The giant faces up the screen, towards negative y.
    #[rstest]
    #[case::at_its_back(Vec2::new(0.0, 1.0), true)]
    #[case::just_round_the_corner_of_its_back(Vec2::new(0.85, 0.5), true)]
    #[case::just_short_of_it(Vec2::new(0.9, 0.5), false)]
    #[case::beside_it(Vec2::new(1.0, 0.0), false)]
    #[case::in_front(Vec2::new(0.0, -1.0), false)]
    #[case::on_the_same_point(Vec2::ZERO, false)]
    fn a_giant_has_a_back(#[case] point: Vec2, #[case] behind: bool) {
        let mut giant = Giant::at(Vec2::ZERO);
        giant.facing = Vec2::NEG_Y;

        assert_eq!(giant.behind(point), behind);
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
