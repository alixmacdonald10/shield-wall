//! Health, the hits of the soldiers, death and the end of the battle.

use bevy::prelude::*;

use crate::{
    attack::{follow, pursue},
    giant::{GIANT_RADIUS, Giant, drive_giants, wake_giants},
    knockback::land,
    map::BODY_RADIUS,
    movement::march,
    rotation::{end_changes, relieve},
    settings::Settings,
    soldier::Soldier,
    stamina::{Stamina, tire},
    wall::{close_ranks, trade_places},
};

/// A soldier this close to the middle of a giant can hit it.
pub const SOLDIER_REACH: f32 = BODY_RADIUS + GIANT_RADIUS + 0.3;

/// The health of a soldier or a giant.
#[derive(Component, Debug, Clone, Copy)]
pub struct Health {
    pub left: f32,
    pub full: f32,
}

impl Health {
    #[must_use]
    pub fn full(full: f32) -> Self {
        Self { left: full, full }
    }
}

/// The seconds until a soldier can hit again.
#[derive(Component, Debug, Default)]
pub struct Reload(pub f32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Victory,
    Defeat,
}

/// Runs the battle: the attack orders and the giants before each step of movement, then the hits of
/// the soldiers, their stamina, the deaths and the end of each slide after it.
pub struct BattlePlugin;

impl Plugin for BattlePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            FixedUpdate,
            (
                (pursue, follow, wake_giants, drive_giants)
                    .chain()
                    .before(close_ranks),
                (end_changes, relieve)
                    .chain()
                    .after(close_ranks)
                    .before(trade_places),
                (strike, tire, bury, land).chain().after(march),
            ),
        );
    }
}

/// True when a soldier at `soldier` can hit a giant at `giant`.
#[must_use]
pub fn in_reach(soldier: Vec2, giant: Vec2) -> bool {
    soldier.distance(giant) <= SOLDIER_REACH
}

/// The end of the battle, once one side is dead.
#[must_use]
pub fn outcome(soldiers: usize, giants: usize) -> Option<Outcome> {
    match (soldiers, giants) {
        (0, _) => Some(Outcome::Defeat),
        (_, 0) => Some(Outcome::Victory),
        _ => None,
    }
}

/// The nearest of the giants that a soldier at `from` can hit. Each comes as its position and what
/// the caller wants of it.
pub fn nearest_in_reach<T>(from: Vec2, giants: impl IntoIterator<Item = (Vec2, T)>) -> Option<T> {
    giants
        .into_iter()
        .filter(|&(giant, _)| in_reach(from, giant))
        .min_by(|(a, _), (b, _)| {
            from.distance_squared(*a)
                .total_cmp(&from.distance_squared(*b))
        })
        .map(|(_, wanted)| wanted)
}

/// Each soldier hits the nearest giant in reach, then waits before the next hit.
pub fn strike(
    time: Res<Time>,
    settings: Res<Settings>,
    mut soldiers: Query<(&Soldier, &mut Reload, &mut Stamina)>,
    mut giants: Query<(&Giant, &mut Health)>,
) {
    for (soldier, mut reload, mut stamina) in &mut soldiers {
        reload.0 = (reload.0 - time.delta_secs()).max(0.0);
        if reload.0 > 0.0 {
            continue;
        }
        let living = giants
            .iter_mut()
            .filter(|(_, health)| health.left > 0.0)
            .map(|(giant, health)| (giant.position, (giant, health)));
        if let Some((giant, mut health)) = nearest_in_reach(soldier.position, living) {
            let times = if giant.behind(soldier.position) {
                settings.giants.back_damage
            } else {
                1.0
            };
            health.left -= settings.warband.damage * times;
            reload.0 = settings.warband.hit_seconds;
            stamina.spend(settings.stamina.hit_cost, &settings.stamina);
        }
    }
}

/// Removes those with no health left.
pub fn bury(mut commands: Commands, units: Query<(Entity, &Health)>) {
    for (unit, health) in &units {
        if health.left <= 0.0 {
            commands.entity(unit).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};
    use rstest::rstest;

    use super::*;
    use crate::{
        attack::{Following, order_attack},
        control::cancel,
        giant::{Act, spawn_giants},
        knockback::Knocked,
        knockback::Splash,
        map::TileMap,
        movement::MovementPlugin,
        shields::shields_of,
        soldier::{Selected, spawn_warband},
        stamina::Stamina,
        wall::{InWall, StandingWalls, Wall, order_to_point, order_wall},
    };

    #[rstest]
    #[case::both_sides_stand(1, 1, None)]
    #[case::the_giants_are_dead(1, 0, Some(Outcome::Victory))]
    #[case::the_warband_is_dead(0, 1, Some(Outcome::Defeat))]
    #[case::both_fell_at_once(0, 0, Some(Outcome::Defeat))]
    fn the_battle_ends_when_one_side_is_dead(
        #[case] soldiers: usize,
        #[case] giants: usize,
        #[case] ends: Option<Outcome>,
    ) {
        assert_eq!(outcome(soldiers, giants), ends);
    }

    fn settings() -> Settings {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.damage = 10.0;
        settings.warband.hit_seconds = 1.0;
        settings.giants.back_damage = 2.0;
        settings
    }

    fn strike_after(app: &mut App, seconds: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(seconds));
        app.world_mut().run_system_once(strike).unwrap();
    }

    fn left(app: &App, id: Entity) -> f32 {
        app.world().get::<Health>(id).unwrap().left
    }

    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(settings()).init_resource::<Time>();
        app
    }

    fn soldier(app: &mut App, position: Vec2) {
        app.world_mut()
            .spawn((Soldier::at(position), Reload::default()));
    }

    fn giant(app: &mut App, position: Vec2, health: f32) -> Entity {
        app.world_mut()
            .spawn((Giant::at(position), Health::full(health)))
            .id()
    }

    #[rstest]
    #[case::in_reach(SOLDIER_REACH - 0.01, 90.0)]
    #[case::out_of_reach(SOLDIER_REACH + 0.01, 100.0)]
    fn a_soldier_hits_a_giant_that_is_in_reach(#[case] distance: f32, #[case] health: f32) {
        let mut app = app();
        let id = giant(&mut app, Vec2::ZERO, 100.0);
        soldier(&mut app, Vec2::new(distance, 0.0));

        strike_after(&mut app, 0.1);

        assert!((left(&app, id) - health).abs() < 1e-4, "{}", left(&app, id));
    }

    #[rstest]
    #[case::from_behind(Vec2::NEG_X, 80.0)]
    #[case::from_in_front(Vec2::X, 90.0)]
    #[case::from_the_side(Vec2::Y, 90.0)]
    fn a_hit_from_behind_does_more(#[case] side: Vec2, #[case] health: f32) {
        let mut app = app();
        let id = giant(&mut app, Vec2::ZERO, 100.0);
        app.world_mut().get_mut::<Giant>(id).unwrap().facing = Vec2::X;
        soldier(&mut app, side);

        strike_after(&mut app, 0.1);

        assert!((left(&app, id) - health).abs() < 1e-4, "{}", left(&app, id));
    }

    #[test]
    fn a_soldier_waits_between_two_hits() {
        let mut app = app();
        let id = giant(&mut app, Vec2::ZERO, 100.0);
        soldier(&mut app, Vec2::X);

        strike_after(&mut app, 0.1);
        strike_after(&mut app, 0.9);
        assert!((left(&app, id) - 90.0).abs() < 1e-4);

        strike_after(&mut app, 0.2);
        assert!((left(&app, id) - 80.0).abs() < 1e-4);
    }

    #[test]
    fn each_hit_uses_stamina() {
        let mut app = app();
        app.world_mut().resource_mut::<Settings>().stamina.hit_cost = 0.4;
        giant(&mut app, Vec2::ZERO, 100.0);
        let fighter = app
            .world_mut()
            .spawn((Soldier::at(Vec2::X), Reload::default()))
            .id();
        let waiting = app
            .world_mut()
            .spawn((Soldier::at(Vec2::X * 2.0), Reload::default()))
            .id();

        // One hit, then the wait for the next one.
        strike_after(&mut app, 0.1);
        strike_after(&mut app, 0.5);

        let spent = [fighter, waiting].map(|id| app.world().get::<Stamina>(id).unwrap().spent);
        assert_eq!(spent, [0.4, 0.0]);
    }

    #[test]
    fn a_soldier_hits_only_the_nearest_living_giant() {
        let mut app = app();
        let dead = giant(&mut app, Vec2::new(0.8, 0.0), 0.0);
        let far = giant(&mut app, Vec2::new(-1.0, 0.0), 100.0);
        let near = giant(&mut app, Vec2::new(0.0, 0.9), 100.0);
        // It faces the soldier, so that the hit is not one from behind.
        app.world_mut().get_mut::<Giant>(near).unwrap().facing = Vec2::NEG_Y;
        soldier(&mut app, Vec2::ZERO);

        strike_after(&mut app, 0.1);

        assert_eq!(left(&app, dead), 0.0);
        assert_eq!(left(&app, far), 100.0);
        assert!((left(&app, near) - 90.0).abs() < 1e-4);
    }

    #[test]
    fn the_dead_are_removed() {
        let mut app = app();
        let units =
            [1.0, 0.0, -5.0].map(|left| app.world_mut().spawn(Health { left, full: 10.0 }).id());

        app.world_mut().run_system_once(bury).unwrap();

        let alive = units.map(|unit| app.world().get_entity(unit).is_ok());
        assert_eq!(alive, [true, false, false]);
    }

    #[test]
    fn a_soldier_who_holds_their_ground_hits_the_giant_that_comes() {
        let mut app = battle();
        for id in soldiers(&mut app).into_iter().skip(1) {
            app.world_mut().despawn(id);
        }
        let id = soldiers(&mut app)[0];
        // North of the river, close enough to wake the giants.
        app.world_mut().get_mut::<Soldier>(id).unwrap().position = Vec2::new(-4.0, -5.0);
        let health = app.world().resource::<Settings>().giants.health;

        run(&mut app, 30);

        let hurt = app
            .world_mut()
            .query_filtered::<&Health, With<Giant>>()
            .iter(app.world())
            .filter(|giant| giant.left < health)
            .count();
        assert_ne!(hurt, 0);
    }

    /// The real map and the real numbers, run at 60 steps a second.
    fn battle() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, MovementPlugin, BattlePlugin))
            .insert_resource(Settings::parse(include_str!("../settings.toml")).unwrap())
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )));
        app.add_systems(Startup, (spawn_warband, spawn_giants));
        app.update();
        app
    }

    fn run(app: &mut App, seconds: u32) {
        for _ in 0..seconds * 10 {
            app.update();
        }
    }

    fn soldiers(app: &mut App) -> Vec<Entity> {
        app.world_mut()
            .query_filtered::<Entity, With<Soldier>>()
            .iter(app.world())
            .collect()
    }

    fn giants(app: &mut App) -> Vec<Entity> {
        app.world_mut()
            .query_filtered::<Entity, With<Giant>>()
            .iter(app.world())
            .collect()
    }

    // The giant walks at the wall while the wall walks at it, so the two meet on open ground.
    #[test]
    fn a_wall_does_not_turn_its_back_on_a_giant_that_comes_to_meet_it() {
        let mut app = battle();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      settings: Res<Settings>,
                      standing: StandingWalls,
                      mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    let (from, to) = (Vec2::new(-3.0, 8.0), Vec2::new(3.0, 8.0));
                    order_wall(&mut commands, &settings, &standing, ordered, from, to);
                },
            )
            .unwrap();
        run(&mut app, 8);
        let mut targets = giants(&mut app);
        targets.sort_by(|&a, &b| {
            let x = |id| app.world().get::<Giant>(id).unwrap().position.x;
            x(a).total_cmp(&x(b))
        });
        let middle = targets[1];
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      standing: StandingWalls,
                      mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    order_attack(&mut commands, &standing, ordered, middle);
                },
            )
            .unwrap();

        // Long enough for the two to meet and to fight.
        let mut followed = 0;
        for step in 0..150 {
            app.update();
            let facings: Vec<Vec2> = app
                .world_mut()
                .query_filtered::<&Wall, With<Following>>()
                .iter(app.world())
                .map(|wall| wall.front.facing())
                .collect();
            followed += usize::from(!facings.is_empty());
            for facing in facings {
                assert!(facing.y < 0.0, "step {step}: {facing}");
            }
        }
        // It is the following wall that is watched, so there must be one.
        assert!(followed > 90, "{followed}");
    }

    // Soldiers on their way are not locked, so a wall that closes round a giant does not throw it.
    #[test]
    fn a_wall_drawn_over_a_giant_does_not_throw_it_about() {
        let mut app = battle();
        // One frame for each step of the soldiers.
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        let ids = giants(&mut app);
        for &id in &ids[1..] {
            app.world_mut().despawn(id);
        }
        let mut last = Vec2::new(0.0, 6.0);
        app.world_mut().get_mut::<Giant>(ids[0]).unwrap().position = last;
        app.world_mut()
            .run_system_once(
                |mut commands: Commands,
                 settings: Res<Settings>,
                 standing: StandingWalls,
                 mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    let (from, to) = (Vec2::new(-1.5, 6.0), Vec2::new(1.5, 6.0));
                    order_wall(&mut commands, &settings, &standing, ordered, from, to);
                },
            )
            .unwrap();

        for step in 0..600 {
            app.update();
            let Some(giant) = app.world().get::<Giant>(ids[0]) else {
                break;
            };
            let moved = giant.position.distance(last);
            last = giant.position;
            assert!(moved < 0.2, "step {step}: {moved}");
        }
    }

    // A wall without an order does not turn or step up. Those beside a giant stab it.
    #[test]
    fn a_wall_holds_its_ground_and_stabs_a_giant_that_comes_to_it() {
        let mut app = battle();
        app.world_mut()
            .run_system_once(
                |mut commands: Commands,
                 settings: Res<Settings>,
                 standing: StandingWalls,
                 mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    let (from, to) = (Vec2::new(-3.0, 8.0), Vec2::new(3.0, 8.0));
                    order_wall(&mut commands, &settings, &standing, ordered, from, to);
                },
            )
            .unwrap();
        run(&mut app, 8);
        let stands = |app: &mut App| -> Vec<(Entity, Vec2)> {
            app.world_mut()
                .query::<(Entity, &Soldier)>()
                .iter(app.world())
                .map(|(id, soldier)| (id, soldier.position))
                .collect()
        };
        let before = stands(&mut app);
        let ids = giants(&mut app);
        for &id in &ids[1..] {
            app.world_mut().despawn(id);
        }
        // In front of the wall, at one side of its middle.
        app.world_mut().get_mut::<Giant>(ids[0]).unwrap().position = Vec2::new(1.0, 6.6);
        let health = left(&app, ids[0]);

        // Long enough for one swing, which kills no one.
        run(&mut app, 2);

        assert!(left(&app, ids[0]) < health);
        let at = app.world().get::<Giant>(ids[0]).unwrap().position;
        let beside = before
            .iter()
            .filter(|(_, stood)| in_reach(*stood, at))
            .count();
        assert!(beside >= 2, "{beside} can reach it");
        for (id, stood) in before {
            let now = app.world().get::<Soldier>(id).unwrap().position;
            assert!(now.distance(stood) < 0.01, "{stood} {now}");
        }
    }

    /// Draws a wall for all soldiers: a line `width` tiles wide at this height, that faces up.
    fn order_line(app: &mut App, width: f32, y: f32) {
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      settings: Res<Settings>,
                      standing: StandingWalls,
                      mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    let middle = Vec2::new(-0.5, y);
                    let half = Vec2::X * width / 2.0;
                    let (from, to) = (middle - half, middle + half);
                    order_wall(&mut commands, &settings, &standing, ordered, from, to);
                },
            )
            .unwrap();
    }

    /// The warband on open ground without giants.
    fn open_ground_battle() -> App {
        let mut app = battle();
        let rows = format!("{}\n", ".".repeat(40)).repeat(30);
        app.world_mut().resource_mut::<Settings>().map = TileMap::parse(&rows).unwrap();
        for giant in giants(&mut app) {
            app.world_mut().despawn(giant);
        }
        app
    }

    /// The 30 soldiers as a wall in front of the warband, on open ground. A line `width` tiles
    /// wide gives the depth.
    fn wall_on_open_ground(width: f32) -> App {
        let mut app = open_ground_battle();
        order_line(&mut app, width, 6.0);
        run(&mut app, 20);
        app
    }

    /// A giant just in front of the middle of that wall, about to swing at it.
    fn swinger(app: &mut App, position: Vec2, facing: Vec2) -> Entity {
        let mut giant = Giant::at(position);
        giant.act = Act::WindingUp { left: 0.05 };
        giant.facing = facing;
        let health = app.world().resource::<Settings>().giants.health;
        app.world_mut().spawn((giant, Health::full(health))).id()
    }

    fn shielded(app: &mut App) -> usize {
        app.world_mut()
            .run_system_once(
                |settings: Res<Settings>,
                 walls: Query<&Wall>,
                 soldiers: Query<(&Soldier, Option<&InWall>, Has<Knocked>)>| {
                    let ranks = soldiers
                        .iter()
                        .map(|(soldier, in_wall, in_air)| (soldier.position, in_wall, in_air));
                    shields_of(ranks, &walls, settings.wall.spacing)
                        .iter()
                        .flatten()
                        .count()
                },
            )
            .unwrap()
    }

    fn out_of_place(app: &mut App) -> usize {
        app.world_mut()
            .query::<(&Soldier, &InWall)>()
            .iter(app.world())
            .filter(|(soldier, member)| {
                let wall = app.world().get::<Wall>(member.wall).unwrap();
                soldier
                    .position
                    .distance(wall.places[member.place].position)
                    > 0.35
            })
            .count()
    }

    fn send(app: &mut App, target: Vec2) {
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      settings: Res<Settings>,
                      standing: StandingWalls,
                      mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    order_to_point(&mut commands, &settings, &standing, ordered, target);
                },
            )
            .unwrap();
    }

    #[rstest]
    #[case::forwards(Vec2::new(0.0, 0.0))]
    #[case::backwards(Vec2::new(0.0, 11.0))]
    #[case::sideways(Vec2::new(9.0, 6.0))]
    #[case::at_a_slant(Vec2::new(-8.0, 1.0))]
    fn a_wall_keeps_its_shields_on_the_march(#[case] target: Vec2) {
        let mut app = wall_on_open_ground(6.0);
        assert_eq!(shielded(&mut app), 30, "before the march");

        send(&mut app, target);

        for step in 0..100 {
            app.update();
            assert_eq!(shielded(&mut app), 30, "step {step}");
        }
    }

    #[test]
    fn a_wall_of_one_rank_is_knocked_back_and_walks_up_again() {
        let mut app = wall_on_open_ground(19.0);
        swinger(&mut app, Vec2::new(0.0, 5.1), Vec2::Y);

        for _ in 0..3 {
            app.update();
        }
        let thrown = out_of_place(&mut app);
        for giant in giants(&mut app) {
            app.world_mut().despawn(giant);
        }
        run(&mut app, 6);

        assert!(thrown >= 3, "{thrown}");
        assert_eq!(out_of_place(&mut app), 0);
        assert_eq!(shielded(&mut app), 30);
    }

    #[test]
    fn a_wall_of_three_ranks_is_not_knocked_back() {
        let mut app = wall_on_open_ground(6.0);
        let giant = swinger(&mut app, Vec2::new(0.0, 5.1), Vec2::Y);

        for step in 0..3 {
            app.update();
            assert_eq!(out_of_place(&mut app), 0, "step {step}");
        }

        let hurt = app
            .world_mut()
            .query_filtered::<&Health, With<Soldier>>()
            .iter(app.world())
            .filter(|health| health.left < health.full)
            .count();
        assert!(hurt >= 3, "{hurt}");
        assert!(app.world().get_entity(giant).is_ok());
    }

    /// The furthest that the giant moves in one step of movement, and how near a soldier comes to
    /// the middle of it.
    fn shoved(app: &mut App, giant: Entity) -> (f32, f32) {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        let mut last = app.world().get::<Giant>(giant).unwrap().position;
        let (mut furthest, mut nearest) = (0.0_f32, f32::MAX);
        for _ in 0..600 {
            app.update();
            let now = app.world().get::<Giant>(giant).unwrap().position;
            furthest = furthest.max(now.distance(last));
            last = now;
            for soldier in app.world_mut().query::<&Soldier>().iter(app.world()) {
                nearest = nearest.min(soldier.position.distance(now));
            }
        }
        (furthest, nearest)
    }

    /// A giant that cannot hurt, and does not walk or swing.
    fn statue(app: &mut App, position: Vec2) -> Entity {
        let mut giant = Giant::at(position);
        giant.act = Act::Resting { left: 1.0e9 };
        app.world_mut().spawn((giant, Health::full(1.0e9))).id()
    }

    // The wall walks on to a giant that has the edge of the map behind it.
    #[test]
    fn a_wall_on_the_march_does_not_walk_into_a_giant_that_has_no_room() {
        let mut app = wall_on_open_ground(6.0);
        send(&mut app, Vec2::new(-0.5, -8.0));
        run(&mut app, 20);
        let giant = statue(&mut app, Vec2::new(0.33, -14.4));
        send(&mut app, Vec2::new(-0.5, -14.4));

        let (furthest, nearest) = shoved(&mut app, giant);

        assert!(furthest < 0.1, "{furthest}");
        assert!(nearest > 0.6, "{nearest}");
    }

    // Soldiers of an old wall keep their slow walk, and can fall into step on the way to a new one.
    #[test]
    fn a_new_line_drawn_over_a_giant_does_not_throw_it_about() {
        let mut app = open_ground_battle();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        order_line(&mut app, 12.0, 2.0);
        // Some three seconds: not all are in their places yet.
        for _ in 0..200 {
            app.update();
        }
        let giant = statue(&mut app, Vec2::new(1.0, 5.6));
        order_line(&mut app, 6.0, 6.0);

        let (furthest, _) = shoved(&mut app, giant);

        assert!(furthest < 0.2, "{furthest}");
    }

    // Some walkers cannot reach their places, and push at the giant from both sides of it.
    #[rstest]
    #[case::while_the_old_wall_still_forms(200, 2.0, 6.0, Vec2::new(1.0, 5.6))]
    #[case::from_a_formed_wall(1500, 6.5, 3.0, Vec2::new(0.0, 6.6))]
    fn a_new_line_drawn_over_a_giant_does_not_make_it_shake(
        #[case] steps: u32,
        #[case] old_line: f32,
        #[case] new_width: f32,
        #[case] start: Vec2,
    ) {
        let mut app = open_ground_battle();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        order_line(&mut app, 12.0, old_line);
        for _ in 0..steps {
            app.update();
        }
        let giant = statue(&mut app, start);
        order_line(&mut app, new_width, 6.0);

        let (mut last, mut before, mut turns) = (start, Vec2::ZERO, 0);
        for _ in 0..600 {
            app.update();
            let now = app.world().get::<Giant>(giant).unwrap().position;
            if now.distance(last) > 0.06 {
                turns += usize::from((now - last).dot(before) < 0.0);
                before = now - last;
            }
            last = now;
        }

        assert!(turns < 6, "{turns}");
    }

    // Those who are thrown together still stand as their places put them. They must not carry a
    // giant behind them along.
    #[test]
    fn soldiers_who_are_thrown_together_leave_a_giant_behind_them_where_it_is() {
        let mut app = wall_on_open_ground(19.0);
        let start = Vec2::new(1.0, 6.9);
        let behind = statue(&mut app, start);
        swinger(&mut app, Vec2::new(0.0, 5.1), Vec2::Y);

        for _ in 0..3 {
            app.update();
        }

        let now = app.world().get::<Giant>(behind).unwrap().position;
        assert!(now.distance(start) < 0.3, "{}", now.distance(start));
    }

    // The whole chain: a swing throws a soldier at the river. They are gone if they get there, and
    // live if others on the bank stop them on dry ground.
    #[rstest]
    #[case::from_the_bank(Vec2::new(-4.0, -4.0), Vec2::new(-3.0, -4.0), false)]
    #[case::behind_their_comrades(Vec2::new(0.31, -0.35), Vec2::new(-0.31, -0.35), true)]
    fn a_soldier_who_is_thrown_at_the_river_dies_only_if_they_get_there(
        #[case] second: Vec2,
        #[case] third: Vec2,
        #[case] lives: bool,
    ) {
        let mut app = battle();
        let grass = ".".repeat(10) + "\n";
        let water = "~".repeat(10) + "\n";
        let rows = [grass.repeat(5), water.repeat(5)].concat();
        app.world_mut().resource_mut::<Settings>().map = TileMap::parse(&rows).unwrap();
        for giant in giants(&mut app) {
            app.world_mut().despawn(giant);
        }
        let ids = soldiers(&mut app);
        for &id in &ids[3..] {
            app.world_mut().despawn(id);
        }
        // One near the water, and two who are out of the swing.
        for (&id, position) in ids.iter().zip([Vec2::new(0.0, -1.2), second, third]) {
            app.world_mut().get_mut::<Soldier>(id).unwrap().position = position;
        }
        swinger(&mut app, Vec2::new(0.0, -2.2), Vec2::Y);

        run(&mut app, 1);

        let thrown = app.world().get::<Soldier>(ids[0]).map(|s| s.position);
        assert_eq!(thrown.is_some(), lives, "{thrown:?}");
        let settings = app.world().resource::<Settings>();
        assert!(
            thrown.is_none_or(|at| settings.map.standable(at)),
            "{thrown:?}"
        );
        assert_eq!(soldiers(&mut app).len(), 2 + usize::from(lives));
        assert_eq!(
            app.world_mut().query::<&Splash>().iter(app.world()).count(),
            usize::from(!lives)
        );
    }

    /// Sends the soldiers against the giant in the middle, then against each one that is left.
    fn charge(app: &mut App, count: usize) -> Option<Outcome> {
        let chosen: Vec<Entity> = soldiers(app).into_iter().take(count).collect();
        // Those who stay out of the fight are not there.
        for id in soldiers(app) {
            if !chosen.contains(&id) {
                app.world_mut().despawn(id);
            }
        }
        for _ in 0..12 {
            let Some(&target) = giants(app).first() else {
                break;
            };
            app.world_mut()
                .run_system_once(
                    move |mut commands: Commands,
                          standing: StandingWalls,
                          mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                        let ordered = soldiers
                            .iter_mut()
                            .map(|(id, soldier, member)| (id, soldier.into_inner(), member));
                        order_attack(&mut commands, &standing, ordered, target);
                    },
                )
                .unwrap();
            run(app, 15);
        }
        outcome(soldiers(app).len(), giants(app).len())
    }

    // A loose group that charges straight in loses, the whole warband too.
    #[rstest]
    #[case::the_whole_warband(30)]
    #[case::a_few(8)]
    fn a_loose_charge_loses(#[case] count: usize) {
        let mut app = battle();
        let health = app.world().resource::<Settings>().giants.health;

        assert_eq!(charge(&mut app, count), Some(Outcome::Defeat));

        if count == 30 {
            let left = app
                .world_mut()
                .query_filtered::<&Health, With<Giant>>()
                .iter(app.world())
                .map(|health| health.left)
                .sum::<f32>();
            // They take at least one giant with them.
            assert!(left <= health * 2.0, "{left}");
        }
    }

    /// The warband as a wall `width` tiles wide at the south end of the crossing, which stands
    /// there. Then the giants wake. Gives the soldiers who are left when the battle ends.
    fn stand_at_the_crossing(width: f32) -> (Option<Outcome>, usize) {
        let mut app = battle();
        order_line(&mut app, width, 3.0);
        run(&mut app, 25);
        for mut giant in app
            .world_mut()
            .query::<&mut Giant>()
            .iter_mut(app.world_mut())
        {
            giant.act = Act::Walking { look_in: 0.0 };
        }
        for _ in 0..150 {
            if outcome(soldiers(&mut app).len(), giants(&mut app).len()).is_some() {
                break;
            }
            run(&mut app, 1);
        }
        let left = soldiers(&mut app).len();
        (outcome(left, giants(&mut app).len()), left)
    }

    // Depth counts for more than width: the same soldiers in one thin line fare far worse.
    #[test]
    fn a_deep_wall_at_the_crossing_wins() {
        let (deep, deep_left) = stand_at_the_crossing(6.0);
        let (_, thin_left) = stand_at_the_crossing(19.0);

        assert_eq!(deep, Some(Outcome::Victory));
        assert!(deep_left >= 27, "{deep_left}");
        assert!(thin_left + 8 <= deep_left, "{thin_left} and {deep_left}");
    }

    // 15 seconds of battle, from the charge to the first dead.
    fn health_left(frame_millis: u64) -> Vec<f32> {
        let mut app = battle();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            frame_millis,
        )));
        let target = giants(&mut app)[1];
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      standing: StandingWalls,
                      mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .map(|(id, soldier, member)| (id, soldier.into_inner(), member));
                    order_attack(&mut commands, &standing, ordered, target);
                },
            )
            .unwrap();
        for _ in 0..15_040 / frame_millis {
            app.update();
        }
        let mut left: Vec<f32> = app
            .world_mut()
            .query::<&Health>()
            .iter(app.world())
            .map(|health| health.left)
            .collect();
        left.sort_by(f32::total_cmp);
        left
    }

    #[test]
    fn the_frame_rate_does_not_change_a_battle() {
        let fine = health_left(8);

        assert!(fine.iter().any(|&left| left < 100.0), "no one was hit");
        assert_eq!(health_left(47), fine);
    }

    #[test]
    fn a_wall_that_loses_soldiers_fills_their_places() {
        let mut app = battle();
        app.world_mut()
            .run_system_once(
                |mut commands: Commands,
                 settings: Res<Settings>,
                 standing: StandingWalls,
                 mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .map(|(id, soldier, member)| (id, soldier.into_inner(), member));
                    let (from, to) = (Vec2::new(-3.0, 6.0), Vec2::new(3.0, 6.0));
                    order_wall(&mut commands, &settings, &standing, ordered, from, to);
                },
            )
            .unwrap();
        run(&mut app, 30);
        let front: Vec<Entity> = app
            .world_mut()
            .query::<(Entity, &InWall)>()
            .iter(app.world())
            .filter(|(_, member)| member.place < 3)
            .map(|(id, _)| id)
            .collect();
        for &id in &front {
            app.world_mut().get_mut::<Health>(id).unwrap().left = 0.0;
        }

        run(&mut app, 30);

        assert_eq!(soldiers(&mut app).len(), 27);
        let mut taken: Vec<usize> = app
            .world_mut()
            .query::<&InWall>()
            .iter(app.world())
            .map(|member| member.place)
            .collect();
        taken.sort_unstable();
        assert_eq!(taken.len(), 27);
        assert_eq!(taken[..3], [0, 1, 2]);
    }

    fn ranks(app: &App, soldiers: &[Entity]) -> Vec<u16> {
        soldiers
            .iter()
            .map(|&id| {
                let member = app.world().get::<InWall>(id).unwrap();
                app.world().get::<Wall>(member.wall).unwrap().places[member.place].rank
            })
            .collect()
    }

    fn positions(app: &App, soldiers: &[Entity]) -> Vec<Vec2> {
        soldiers
            .iter()
            .map(|&id| app.world().get::<Soldier>(id).unwrap().position)
            .collect()
    }

    /// The soldiers in three ranks against a giant that stands still. The front rank is tired, and
    /// no one gets stamina back or loses it. Gives the app, run one step at a time, and each rank.
    fn tired_front_rank() -> (App, [Vec<Entity>; 3]) {
        tired_front_rank_before(-0.5).0
    }

    /// The same, with the giant in front of this `x`. Gives the giant too. The middle of the wall is
    /// at about -0.5.
    fn tired_front_rank_before(x: f32) -> ((App, [Vec<Entity>; 3]), Entity) {
        let mut app = wall_on_open_ground(6.0);
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.stamina.rest = 0.0;
        settings.stamina.hit_cost = 0.0;
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        let all = soldiers(&mut app);
        let rank_of = ranks(&app, &all);
        let ranks: [Vec<Entity>; 3] = [0, 1, 2].map(|rank| {
            let in_rank = all.iter().zip(&rank_of).filter(|&(_, &of)| of == rank);
            in_rank.map(|(&id, _)| id).collect()
        });
        assert_eq!(ranks.each_ref().map(Vec::len), [10; 3]);
        for &id in &ranks[0] {
            let mut stamina = app.world_mut().get_mut::<Stamina>(id).unwrap();
            stamina.spent = 0.9;
            stamina.tired = true;
        }
        let giant = statue(&mut app, Vec2::new(x, 5.0));
        ((app, ranks), giant)
    }

    fn depths(app: &mut App) -> Vec<u16> {
        app.world_mut()
            .run_system_once(
                |settings: Res<Settings>,
                 walls: Query<&Wall>,
                 soldiers: Query<(&Soldier, Option<&InWall>, Has<Knocked>)>| {
                    let ranks = soldiers
                        .iter()
                        .map(|(soldier, in_wall, in_air)| (soldier.position, in_wall, in_air));
                    shields_of(ranks, &walls, settings.wall.spacing)
                        .iter()
                        .flatten()
                        .map(|shields| shields.depth)
                        .collect::<Vec<_>>()
                },
            )
            .unwrap()
    }

    // The tired rank goes back one rank at a time, to the rear.
    #[test]
    fn a_tired_front_rank_goes_to_the_back_and_the_wall_keeps_its_shields() {
        let (mut app, [front, second, third]) = tired_front_rank();
        let all = [front.clone(), second.clone(), third.clone()].concat();
        let stood = positions(&app, &all);

        for step in 0..60 {
            app.update();
            assert_eq!(depths(&mut app), [3; 30], "step {step}");
            // They pass each other in their own file, and no one is pushed out of it.
            for (was, now) in stood.iter().zip(positions(&app, &all)) {
                assert!((was.x - now.x).abs() < 0.1, "step {step}: {was} to {now}");
            }
        }

        assert_eq!(ranks(&app, &front), [2; 10]);
        assert_eq!(ranks(&app, &second), [0; 10]);
        assert_eq!(ranks(&app, &third), [1; 10]);
        assert_eq!(out_of_place(&mut app), 0);
    }

    // The walk takes longer in the bog, with a slow wall and with wide ranks. The change goes through
    // all the same, and no one is shoved out of their file.
    #[rstest]
    #[case::in_the_bog('b', 1.0)]
    #[case::with_a_slow_wall('.', 0.3)]
    fn a_slow_change_of_places_goes_through(#[case] ground: char, #[case] speed: f32) {
        let (mut app, [front, second, third]) = tired_front_rank();
        let rows = format!("{}\n", ground.to_string().repeat(40)).repeat(30);
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.map = TileMap::parse(&rows).unwrap();
        settings.wall.speed = speed;
        settings.terrain.bog_speed = 0.2;
        settings.stamina.wade_cost = 0.0;
        let all = [front.clone(), second.clone(), third.clone()].concat();
        let stood = positions(&app, &all);

        for step in 0..360 {
            app.update();
            for (was, now) in stood.iter().zip(positions(&app, &all)) {
                assert!((was.x - now.x).abs() < 0.1, "step {step}: {was} to {now}");
            }
        }

        assert_eq!(ranks(&app, &front), [2; 10]);
        assert_eq!(ranks(&app, &second), [0; 10]);
        assert_eq!(ranks(&app, &third), [1; 10]);
        assert_eq!(out_of_place(&mut app), 0);
    }

    /// A wall for the chosen soldiers on a line from `from` to `to`.
    fn wall_of(app: &mut App, chosen: &[Entity], from: Vec2, to: Vec2) {
        let chosen = chosen.to_vec();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      settings: Res<Settings>,
                      standing: StandingWalls,
                      mut soldiers: Query<(Entity, &mut Soldier, Option<&InWall>)>| {
                    let ordered = soldiers
                        .iter_mut()
                        .filter(|(id, ..)| chosen.contains(id))
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    order_wall(&mut commands, &settings, &standing, ordered, from, to);
                },
            )
            .unwrap();
    }

    // Two walls side by side, of 18 and 12 soldiers, each with its own giant and its own change.
    #[test]
    fn two_walls_change_places_at_the_same_time() {
        let mut app = open_ground_battle();
        let all = soldiers(&mut app);
        let (first, second) = all.split_at(18);
        wall_of(&mut app, first, Vec2::new(-5.0, 6.0), Vec2::new(-1.7, 6.0));
        wall_of(&mut app, second, Vec2::new(-0.9, 6.0), Vec2::new(1.1, 6.0));
        run(&mut app, 20);
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.stamina.rest = 0.0;
        settings.stamina.hit_cost = 0.0;
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        let rank_of = ranks(&app, &all);
        let front: Vec<Entity> = all
            .iter()
            .zip(&rank_of)
            .filter(|&(_, &rank)| rank == 0)
            .map(|(&id, _)| id)
            .collect();
        for &id in &front {
            let mut stamina = app.world_mut().get_mut::<Stamina>(id).unwrap();
            stamina.spent = 0.9;
            stamina.tired = true;
        }
        statue(&mut app, Vec2::new(-3.4, 5.0));
        statue(&mut app, Vec2::new(0.1, 5.0));
        let stood = positions(&app, &all);

        for step in 0..120 {
            app.update();
            for (was, now) in stood.iter().zip(positions(&app, &all)) {
                assert!((was.x - now.x).abs() < 0.1, "step {step}: {was} to {now}");
            }
        }

        assert!(ranks(&app, &front).iter().all(|&rank| rank > 0));
        assert_eq!(out_of_place(&mut app), 0);
    }

    // Three seconds in which every column changes twice, looked at on the way and not only at the
    // end, where all runs stand on the same places.
    fn rotated(frame_millis: u64) -> Vec<Vec<Vec2>> {
        let (mut app, _) = tired_front_rank();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            frame_millis,
        )));
        let all = soldiers(&mut app);
        (0..8)
            .map(|_| {
                // 376 ms is a whole number of frames of 8 and of 47 ms.
                for _ in 0..376 / frame_millis {
                    app.update();
                }
                positions(&app, &all)
            })
            .collect()
    }

    #[test]
    fn the_frame_rate_does_not_change_a_change_of_places() {
        assert_eq!(rotated(8), rotated(47));
    }

    // The fighters step straight back out of reach, before the fit ones are close enough to hit.
    #[rstest]
    #[case::near_the_middle(0.9)]
    #[case::near_one_end(2.0)]
    #[case::at_the_very_end(2.7)]
    fn an_attacking_wall_holds_while_its_fighters_change_places(#[case] x: f32) {
        let ((mut app, [front, second, third]), giant) = tired_front_rank_before(x);
        let all = [front.clone(), second.clone(), third.clone()].concat();
        let wall = app.world().get::<InWall>(front[0]).unwrap().wall;
        app.world_mut().entity_mut(wall).insert(Following(giant));
        let stood = positions(&app, &all);
        let middle = app.world().get::<Wall>(wall).unwrap().front.middle();

        for step in 0..90 {
            app.update();
            let now = app.world().get::<Wall>(wall).unwrap().front.middle();
            assert!(middle.distance(now) < 0.1, "step {step}: {middle} to {now}");
            for (was, now) in stood.iter().zip(positions(&app, &all)) {
                assert!((was.x - now.x).abs() < 0.1, "step {step}: {was} to {now}");
            }
        }

        assert_eq!(ranks(&app, &front), [2; 10]);
        assert_eq!(out_of_place(&mut app), 0);
    }

    // The one who fights steps back for a moment. The walls on that giant take their places from
    // the wall that fights, so it must not stop counting as one.
    #[test]
    fn the_second_wall_on_a_giant_stays_while_the_first_changes_places() {
        let mut app = open_ground_battle();
        let all = soldiers(&mut app);
        let (first, second) = all.split_at(18);
        wall_of(&mut app, first, Vec2::new(-5.0, 6.0), Vec2::new(-1.7, 6.0));
        wall_of(&mut app, second, Vec2::new(-0.9, 6.0), Vec2::new(1.1, 6.0));
        run(&mut app, 20);
        let mut settings = app.world_mut().resource_mut::<Settings>();
        settings.stamina.rest = 0.0;
        settings.stamina.hit_cost = 0.0;
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        // At the far end of the first wall, so that only a soldier of it fights.
        let giant = statue(&mut app, Vec2::new(-5.0, 5.0));
        let walls = [first, second].map(|of| app.world().get::<InWall>(of[0]).unwrap().wall);
        for wall in walls {
            app.world_mut().entity_mut(wall).insert(Following(giant));
        }
        for _ in 0..600 {
            app.update();
        }
        for (&id, rank) in first.iter().zip(ranks(&app, first)) {
            if rank == 0 {
                let mut stamina = app.world_mut().get_mut::<Stamina>(id).unwrap();
                stamina.spent = 0.9;
                stamina.tired = true;
            }
        }
        let middles = |app: &App| walls.map(|w| app.world().get::<Wall>(w).unwrap().front.middle());
        let stood = middles(&app);

        for step in 0..120 {
            app.update();
            for (was, now) in stood.iter().zip(middles(&app)) {
                assert!(was.distance(now) < 0.1, "step {step}: {was} to {now}");
            }
        }
    }

    // The giant leaves reach with soldiers half way past each other. The wall goes after it, but
    // not before they are through.
    #[rstest]
    #[case::back(Vec2::new(-0.5, 3.0))]
    #[case::far_off(Vec2::new(-0.5, -5.0))]
    fn an_attacking_wall_finishes_its_changes_before_it_moves(#[case] to: Vec2) {
        let ((mut app, [front, second, third]), giant) = tired_front_rank_before(-0.5);
        let all = [front.clone(), second, third].concat();
        let wall = app.world().get::<InWall>(front[0]).unwrap().wall;
        app.world_mut().entity_mut(wall).insert(Following(giant));
        for _ in 0..8 {
            app.update();
        }
        let stood = app.world().get::<Wall>(wall).unwrap().front.middle();
        app.world_mut().get_mut::<Giant>(giant).unwrap().position = to;
        let mut last = positions(&app, &all);

        for step in 0..600 {
            app.update();
            let now = positions(&app, &all);
            for (was, at) in last.iter().zip(&now) {
                assert!(was.distance(*at) < 0.1, "step {step}: {was} to {at}");
            }
            last = now;
        }

        let now = app.world().get::<Wall>(wall).unwrap().front.middle();
        assert!(
            stood.distance(now) > 0.5,
            "the wall stayed: {stood} to {now}"
        );
    }

    #[test]
    fn a_soldier_out_of_the_fight_gets_stamina_back_in_a_battle() {
        let mut app = open_ground_battle();
        let id = soldiers(&mut app)[0];
        app.world_mut().get_mut::<Stamina>(id).unwrap().spent = 0.5;

        run(&mut app, 2);

        let spent = app.world().get::<Stamina>(id).unwrap().spent;
        assert!(spent < 0.45, "{spent}");
    }

    // X in the middle of a change: the one who is taken out leaves for good, and the rest go on.
    // They stand between two places, so the other one of the pair can brush them aside once.
    #[rstest]
    #[case::one_of_a_pair(1)]
    #[case::the_whole_rank(10)]
    fn a_soldier_who_leaves_while_changing_places_stays_out(#[case] count: usize) {
        let (mut app, [front, ..]) = tired_front_rank();
        for _ in 0..10 {
            app.update();
        }
        let leaving = front[..count].to_vec();
        let left_at = positions(&app, &leaving);
        for &id in &leaving {
            app.world_mut().entity_mut(id).insert(Selected);
        }
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::KeyX);
        app.insert_resource(keys);
        app.world_mut().run_system_once(cancel).unwrap();

        for _ in 0..180 {
            app.update();
        }
        let settled = positions(&app, &leaving);
        for _ in 0..600 {
            app.update();
        }

        for (was, now) in settled.iter().zip(positions(&app, &leaving)) {
            assert!(was.distance(now) < 0.01, "{was} to {now}");
        }
        for (was, now) in left_at.iter().zip(settled) {
            assert!(was.distance(now) < 1.0, "{was} to {now}");
        }
        assert!(
            leaving
                .iter()
                .all(|&id| app.world().get::<InWall>(id).is_none())
        );
        if count == 1 {
            // The other files went through with the change.
            assert_eq!(ranks(&app, &front[1..]), [2; 9]);
        }
    }
}
