//! Rotation in a wall: a tired or badly hurt soldier changes places with a fit one behind.

use bevy::prelude::*;

use crate::{
    battle::Health,
    giant::Giant,
    knockback::Knocked,
    map::BODY_RADIUS,
    settings::Settings,
    soldier::Soldier,
    stamina::Stamina,
    wall::{HOLD_SLACK, InWall, Place, Wall, on_place},
};

/// A change that something holds up is over after this many times the time of its walk.
const CHANGE_SLACK: f32 = 2.0;

/// What a change of places reads of a soldier in a wall, and the place that it writes.
type Comrade = (
    Entity,
    &'static mut InWall,
    &'static Soldier,
    &'static Health,
    &'static Stamina,
    Has<Knocked>,
);

/// A soldier who is free to change places: standing in their place.
struct Ready {
    id: Entity,
    index: usize,
    place: Place,
    /// Tired or badly hurt, so that they belong at the back.
    spent: bool,
}

/// Ends each change of places whose walk is over, or that has taken too long.
pub fn end_changes(
    time: Res<Time>,
    walls: Query<&Wall>,
    mut members: Query<(&mut InWall, &Soldier)>,
) {
    for (mut member, soldier) in &mut members {
        if member.changing <= 0.0 {
            continue;
        }
        let place = walls
            .get(member.wall)
            .ok()
            .and_then(|wall| wall.places.get(member.place));
        // The end of the walk, not the last part of it: the two can still overlap there.
        let arrived = soldier.route.is_empty()
            && place.is_some_and(|place| soldier.position.distance(place.position) <= HOLD_SLACK);
        member.changing = if arrived {
            0.0
        } else {
            (member.changing - time.delta_secs()).max(0.0)
        };
    }
}

/// While a wall is in the fight, each tired or badly hurt soldier changes places with the fit
/// comrade who stands directly behind them. A wall is in the fight while a giant in front of it can
/// reach one of its soldiers. No one goes back to where a giant beside or behind the wall can reach.
// TODO: add a manual order to rotate ranks to the UI.
pub fn relieve(
    settings: Res<Settings>,
    walls: Query<(Entity, &Wall)>,
    giants: Query<&Giant>,
    mut members: Query<Comrade>,
) {
    for (wall_id, wall) in &walls {
        let comrades = || {
            members
                .iter()
                .filter(move |(_, member, ..)| member.wall == wall_id)
        };
        let (middle, facing) = (wall.front.middle(), wall.front.facing());
        let ahead = |giant: &Giant| (giant.position - middle).dot(facing) >= -BODY_RADIUS;
        let reaches =
            |giant: &Giant, at: Vec2| giant.position.distance(at) <= settings.giants.reach;
        let fights = giants
            .iter()
            .filter(|giant| ahead(giant))
            .any(|giant| comrades().any(|(_, _, soldier, ..)| reaches(giant, soldier.position)));
        if !fights {
            continue;
        }
        let ready: Vec<Ready> = comrades()
            .filter_map(|(id, member, soldier, health, stamina, in_air)| {
                let place = *wall.places.get(member.place)?;
                // One who still walks would take longer than the walk of the change.
                let free = member.formed
                    && member.changing <= 0.0
                    && !in_air
                    && soldier.route.is_empty()
                    && on_place(soldier.position, place.position);
                free.then_some(Ready {
                    id,
                    index: member.place,
                    place,
                    spent: stamina.tired || health.left < health.full * settings.wall.hurt_below,
                })
            })
            .collect();
        // A soldier is spent or fit, so no one is in two of these pairs.
        for front in ready.iter().filter(|front| front.spent) {
            let behind = ready.iter().find(|rear| {
                !rear.spent
                    && rear.place.file == front.place.file
                    && rear.place.rank == front.place.rank + 1
            });
            let Some(rear) = behind else {
                continue;
            };
            let exposed = giants
                .iter()
                .any(|giant| !ahead(giant) && reaches(giant, rear.place.position));
            if exposed {
                continue;
            }
            // Twice the walk, at the wall speed on the slower ground of the two places.
            let (from, to) = (front.place.position, rear.place.position);
            let ground = [from, to]
                .map(|at| settings.terrain.speed_at(&settings.map, at))
                .into_iter()
                .fold(1.0, f32::min);
            let seconds = CHANGE_SLACK * from.distance(to) / (settings.wall.speed * ground);
            let Ok([mut back, mut up]) = members.get_many_mut([front.id, rear.id]) else {
                continue;
            };
            back.1.change_to(rear.index, seconds);
            up.1.change_to(front.index, seconds);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::ecs::system::RunSystemOnce;
    use rstest::rstest;

    use super::*;
    use crate::{
        map::TileMap,
        wall::{Front, Place},
    };

    const SPACING: f32 = 0.65;
    const REACH: f32 = 1.8;

    #[derive(Clone, Copy, PartialEq)]
    enum Is {
        Fit,
        Tired,
        /// With this much health left, of 100.
        Health(f32),
        Joining,
        InTheAir,
        OffPlace,
        Changing,
        /// Fit and near the place, with a route.
        Walking,
        /// The same, and tired.
        TiredWalking,
    }
    use Is::{
        Changing, Fit, Health as Left, InTheAir, Joining, OffPlace, Tired, TiredWalking, Walking,
    };

    fn app() -> App {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.map = TileMap::parse(&"....................\n".repeat(20)).unwrap();
        settings.giants.reach = REACH;
        settings.wall.spacing = SPACING;
        settings.wall.hurt_below = 0.4;
        let mut app = App::new();
        app.insert_resource(settings).init_resource::<Time>();
        app
    }

    /// Where the place of a rank and a file is. A giant at (0, 0) is 1 tile from the first one.
    fn spot(rank: u16, file: u16) -> Vec2 {
        Vec2::new(f32::from(file), f32::from(rank)) * SPACING + Vec2::Y
    }

    /// A wall with one soldier on each `(rank, file)`, in the state given.
    fn wall(app: &mut App, soldiers: &[(u16, u16, Is)]) -> Vec<Entity> {
        let places: Vec<Place> = soldiers
            .iter()
            .map(|&(rank, file, _)| Place {
                rank,
                file,
                position: spot(rank, file),
            })
            .collect();
        let front = Front::new(Vec2::Y, Vec2::new(10.0, 1.0), soldiers.len(), SPACING).unwrap();
        let wall = app.world_mut().spawn(Wall { front, places }).id();
        soldiers
            .iter()
            .enumerate()
            .map(|(place, &(rank, file, state))| {
                let mut at = spot(rank, file);
                if state == OffPlace {
                    at.x += 2.0 * SPACING;
                }
                // Still on the way.
                if state == Changing {
                    at.x += 0.3;
                }
                let mut soldier = Soldier::at(at);
                if matches!(state, Walking | TiredWalking) {
                    soldier.route.push_back(at);
                }
                let mut member = InWall::new(wall, place, state != Joining);
                if state == Changing {
                    member.changing = 0.5;
                }
                let health = match state {
                    Left(left) => left,
                    _ => 100.0,
                };
                let stamina = Stamina {
                    spent: 0.0,
                    tired: matches!(state, Tired | TiredWalking),
                };
                let health = Health {
                    left: health,
                    full: 100.0,
                };
                let id = app
                    .world_mut()
                    .spawn((soldier, member, health, stamina))
                    .id();
                if state == InTheAir {
                    let knocked = Knocked {
                        to: at,
                        left: 1.0,
                        drowns: false,
                    };
                    app.world_mut().entity_mut(id).insert(knocked);
                }
                id
            })
            .collect()
    }

    fn step(app: &mut App, seconds: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(seconds));
        app.world_mut().run_system_once(relieve).unwrap();
    }

    /// One step of `relieve` with a giant at `giant`. Gives the place of each soldier after it.
    fn places_after(soldiers: &[(u16, u16, Is)], giant: Vec2) -> Vec<usize> {
        let mut app = app();
        let ids = wall(&mut app, soldiers);
        app.world_mut().spawn(Giant::at(giant));
        step(&mut app, 0.01);
        ids.iter()
            .map(|&id| app.world().get::<InWall>(id).unwrap().place)
            .collect()
    }

    #[rstest]
    #[case::a_tired_soldier(Tired, Fit, true)]
    #[case::a_badly_hurt_soldier(Left(39.0), Fit, true)]
    #[case::not_hurt_enough(Left(40.0), Fit, false)]
    #[case::fit(Fit, Fit, false)]
    #[case::the_one_behind_is_tired(Tired, Tired, false)]
    #[case::the_one_behind_is_hurt(Tired, Left(39.0), false)]
    #[case::hurt_with_a_tired_one_behind(Left(39.0), Tired, false)]
    #[case::not_yet_in_the_wall(Joining, Fit, false)]
    #[case::the_one_behind_has_not_joined(Tired, Joining, false)]
    #[case::thrown(InTheAir, Fit, false)]
    #[case::the_one_behind_is_thrown(Tired, InTheAir, false)]
    #[case::the_one_behind_is_away(Tired, OffPlace, false)]
    #[case::the_one_behind_is_on_the_move(Tired, Changing, false)]
    // Close to the place is not enough: the walk that is left adds to the walk of the change.
    #[case::the_one_behind_still_walks(Tired, Walking, false)]
    #[case::still_walks_to_the_place(TiredWalking, Fit, false)]
    fn who_changes_places(#[case] front: Is, #[case] rear: Is, #[case] changes: bool) {
        let soldiers = [(0, 0, front), (1, 0, rear)];

        let places = places_after(&soldiers, Vec2::ZERO);

        assert_eq!(places, if changes { [1, 0] } else { [0, 1] });
    }

    #[rstest]
    #[case::a_giant_that_can_hit_them(1.0 - REACH + 0.01, true)]
    #[case::a_giant_just_out_of_reach(1.0 - REACH - 0.01, false)]
    fn soldiers_change_places_only_in_the_fight(#[case] giant: f32, #[case] changes: bool) {
        let soldiers = [(0, 0, Tired), (1, 0, Fit)];

        let places = places_after(&soldiers, Vec2::new(0.0, giant));

        assert_eq!(places, if changes { [1, 0] } else { [0, 1] });
    }

    // The wall faces up the screen, so a giant below it is at its back.
    #[rstest]
    #[case::a_giant_behind_the_wall(&[Vec2::new(0.0, 2.65)], false)]
    #[case::a_giant_beside_the_rear_rank(&[Vec2::new(-1.0, 1.65)], false)]
    #[case::a_giant_level_with_the_front_rank(&[Vec2::new(-1.0, 1.0)], true)]
    #[case::a_giant_a_little_inside_the_front_rank(&[Vec2::new(-1.0, 1.2)], true)]
    // The one in front makes it a fight, and the soldiers must not go back to the other one.
    #[case::one_in_front_and_one_behind(&[Vec2::ZERO, Vec2::new(0.0, 2.65)], false)]
    fn no_one_goes_back_towards_a_giant(#[case] giants: &[Vec2], #[case] changes: bool) {
        let mut app = app();
        let ids = wall(&mut app, &[(0, 0, Tired), (1, 0, Fit)]);
        for &at in giants {
            app.world_mut().spawn(Giant::at(at));
        }

        step(&mut app, 0.01);

        let places: Vec<usize> = ids
            .iter()
            .map(|&id| app.world().get::<InWall>(id).unwrap().place)
            .collect();
        assert_eq!(places, if changes { [1, 0] } else { [0, 1] });
    }

    // It can hit one end of the wall from behind. That is no fight for a file at the other end.
    #[test]
    fn a_giant_behind_the_wall_does_not_start_changes_elsewhere_in_it() {
        let soldiers = [(0, 0, Fit), (0, 6, Tired), (1, 6, Fit)];

        let places = places_after(&soldiers, spot(1, 0) + Vec2::Y);

        assert_eq!(places, [0, 1, 2]);
    }

    // A giant at the back of one end of a wall leaves the files away from it free to change.
    #[test]
    fn a_giant_at_the_back_of_one_file_holds_only_that_file() {
        let soldiers = [(0, 0, Tired), (1, 0, Fit), (0, 6, Tired), (1, 6, Fit)];
        let mut app = app();
        let ids = wall(&mut app, &soldiers);
        app.world_mut().spawn(Giant::at(Vec2::ZERO));
        app.world_mut().spawn(Giant::at(spot(1, 6) + Vec2::Y * 1.0));

        step(&mut app, 0.01);

        let places: Vec<usize> = ids
            .iter()
            .map(|&id| app.world().get::<InWall>(id).unwrap().place)
            .collect();
        assert_eq!(places, [1, 0, 2, 3]);
    }

    #[test]
    fn a_fight_at_one_end_of_a_wall_is_a_fight_for_all_of_it() {
        let soldiers = [(0, 0, Fit), (0, 4, Tired), (1, 4, Fit)];

        // In reach of the first soldier only.
        let places = places_after(&soldiers, Vec2::new(-1.0, 1.0));

        assert_eq!(places, [0, 2, 1]);
    }

    #[test]
    fn a_fight_of_one_wall_does_not_move_another() {
        let mut app = app();
        let near = wall(&mut app, &[(0, 0, Tired), (1, 0, Fit)]);
        let far = wall(&mut app, &[(0, 8, Tired), (1, 8, Fit)]);
        app.world_mut().spawn(Giant::at(Vec2::ZERO));

        step(&mut app, 0.01);

        let places = [near, far].map(|wall| {
            wall.iter()
                .map(|&id| app.world().get::<InWall>(id).unwrap().place)
                .collect::<Vec<_>>()
        });
        assert_eq!(places, [vec![1, 0], vec![0, 1]]);
    }

    #[rstest]
    #[case::not_the_next_file(&[(0, 0, Tired), (1, 1, Fit)], &[0, 1])]
    #[case::not_two_ranks_back(&[(0, 0, Tired), (2, 0, Fit)], &[0, 1])]
    #[case::not_the_one_in_front(&[(0, 0, Fit), (1, 0, Tired)], &[0, 1])]
    // The rear pair first. The front one follows when they have arrived.
    #[case::one_step_at_a_time(&[(0, 0, Tired), (1, 0, Tired), (2, 0, Fit)], &[0, 2, 1])]
    #[case::each_file_by_itself(
        &[(0, 0, Tired), (0, 1, Tired), (1, 1, Fit), (1, 0, Fit)],
        &[3, 2, 1, 0]
    )]
    fn a_soldier_changes_with_the_one_directly_behind(
        #[case] soldiers: &[(u16, u16, Is)],
        #[case] expected: &[usize],
    ) {
        assert_eq!(places_after(soldiers, Vec2::ZERO), expected);
    }

    #[test]
    fn both_that_change_places_are_marked() {
        let mut app = app();
        let ids = wall(&mut app, &[(0, 0, Tired), (1, 0, Fit)]);
        app.world_mut().spawn(Giant::at(Vec2::ZERO));

        step(&mut app, 0.01);

        for id in ids {
            let member = app.world().get::<InWall>(id).unwrap();
            assert!(member.changing > 0.0 && member.formed);
        }
    }

    /// The mark of a soldier who changes places, after a step that finds them `off` their place,
    /// still on their walk or not.
    fn mark_after(off: f32, walks: bool, seconds: f32) -> f32 {
        let mut app = app();
        let ids = wall(&mut app, &[(0, 0, Changing), (1, 0, Fit)]);
        let mut soldier = app.world_mut().get_mut::<Soldier>(ids[0]).unwrap();
        soldier.position = spot(0, 0) + Vec2::X * off;
        if walks {
            soldier.route.push_back(spot(0, 0));
        }

        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(seconds));
        app.world_mut().run_system_once(end_changes).unwrap();

        app.world().get::<InWall>(ids[0]).unwrap().changing
    }

    #[rstest]
    #[case::has_arrived(0.19, false, 0.1, false)]
    // Close to the place, the two can still overlap.
    #[case::still_walks_the_last_step(0.1, true, 0.1, true)]
    #[case::stopped_short(0.21, false, 0.1, true)]
    // No one keeps the mark for ever, whatever stops them.
    #[case::has_taken_too_long(0.5, true, 0.6, false)]
    fn the_mark_ends_on_arrival_or_in_time(
        #[case] off: f32,
        #[case] walks: bool,
        #[case] seconds: f32,
        #[case] marked: bool,
    ) {
        assert_eq!(mark_after(off, walks, seconds) > 0.0, marked);
    }
}
