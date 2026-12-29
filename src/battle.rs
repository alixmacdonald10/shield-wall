//! Health, the hits of the soldiers, death and the end of the battle.

use bevy::prelude::*;

use crate::{
    attack::{follow, pursue},
    giant::{GIANT_RADIUS, Giant, drive_giants, wake_giants},
    map::BODY_RADIUS,
    movement::march,
    settings::Settings,
    soldier::Soldier,
    wall::close_ranks,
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
/// the soldiers and the deaths after it.
pub struct BattlePlugin;

impl Plugin for BattlePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            FixedUpdate,
            (
                (pursue, follow, wake_giants, drive_giants)
                    .chain()
                    .before(close_ranks),
                (strike, bury).chain().after(march),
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
    mut soldiers: Query<(&Soldier, &mut Reload)>,
    mut giants: Query<(&Giant, &mut Health)>,
) {
    for (soldier, mut reload) in &mut soldiers {
        reload.0 = (reload.0 - time.delta_secs()).max(0.0);
        if reload.0 > 0.0 {
            continue;
        }
        let living = giants
            .iter_mut()
            .filter(|(_, health)| health.left > 0.0)
            .map(|(giant, health)| (giant.position, health));
        if let Some(mut health) = nearest_in_reach(soldier.position, living) {
            health.left -= settings.warband.damage;
            reload.0 = settings.warband.hit_seconds;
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
        giant::spawn_giants,
        movement::MovementPlugin,
        soldier::spawn_warband,
        wall::{InWall, StandingWalls, Wall, order_wall},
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
    fn a_soldier_hits_only_the_nearest_living_giant() {
        let mut app = app();
        let dead = giant(&mut app, Vec2::new(0.8, 0.0), 0.0);
        let far = giant(&mut app, Vec2::new(-1.0, 0.0), 100.0);
        let near = giant(&mut app, Vec2::new(0.0, 0.9), 100.0);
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

    #[rstest]
    #[case::the_whole_warband_wins(30, Outcome::Victory)]
    #[case::a_few_lose(8, Outcome::Defeat)]
    fn a_charge_ends_the_battle(#[case] count: usize, #[case] ends: Outcome) {
        let mut app = battle();

        assert_eq!(charge(&mut app, count), Some(ends));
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
}
