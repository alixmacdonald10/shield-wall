//! Attack orders. A loose soldier chases a giant. A wall follows it as one block.

use bevy::prelude::*;

use crate::{
    battle::in_reach,
    giant::{GIANT_RADIUS, Giant},
    map::{BODY_RADIUS, TileMap},
    route::plan,
    settings::Settings,
    soldier::Soldier,
    wall::{Front, InWall, Place, Post, StandingWalls, Wall, on_place, take_places},
};

/// A chasing soldier finds a new route when the giant is this far from the end of the old one.
const REPLAN_DISTANCE: f32 = 0.5;
/// How far the front of a following wall stands from the middle of its giant: shields against it.
const FRONT_GAP: f32 = BODY_RADIUS + GIANT_RADIUS;
/// A following wall is not laid out again until it wants to be this far from where it is. It is
/// small, so that the middle of the front can reach the giant.
const NEAR_ENOUGH: f32 = 0.25;
/// A following wall faces its giant from the last point of the route that is further off than this.
const APPROACH_DISTANCE: f32 = 1.0;
/// The cosine of the largest turn that a following wall leaves as it is: about 10 degrees.
const SAME_FACING: f32 = 0.985;

/// A loose soldier who was told to attack this giant. They go after it until one of the two is dead.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attacking(pub Entity);

/// A wall that was told to attack this giant.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Following(pub Entity);

/// Sends the chosen soldiers against a giant. A wall with all of its soldiers chosen follows it as
/// one block. The others leave their walls and chase it.
pub fn order_attack<'a>(
    commands: &mut Commands,
    standing: &StandingWalls,
    soldiers: impl IntoIterator<Item = (Entity, &'a mut Soldier, Option<&'a InWall>)>,
    giant: Entity,
) {
    let chosen: Vec<_> = soldiers.into_iter().collect();
    let ids: Vec<Entity> = chosen.iter().map(|&(id, ..)| id).collect();
    let whole: Vec<Entity> = standing
        .whole_walls(&ids)
        .into_iter()
        .map(|(wall, _)| wall)
        .collect();
    for &wall in &whole {
        commands.entity(wall).insert(Following(giant));
    }
    for (id, _, member) in chosen {
        // Those of a whole wall stay in it.
        if member.is_some_and(|member| whole.contains(&member.wall)) {
            continue;
        }
        commands
            .entity(id)
            .remove::<(InWall, Post)>()
            .insert(Attacking(giant));
    }
}

/// Sends each chasing soldier after their giant until it is in reach. The order ends with the giant.
pub fn pursue(
    mut commands: Commands,
    settings: Res<Settings>,
    giants: Query<&Giant>,
    mut soldiers: Query<(Entity, &mut Soldier, &Attacking)>,
) {
    for (id, mut soldier, &Attacking(giant)) in &mut soldiers {
        let Ok(giant) = giants.get(giant) else {
            soldier.route.clear();
            commands.entity(id).remove::<Attacking>();
            continue;
        };
        if in_reach(soldier.position, giant.position) {
            soldier.route.clear();
        } else if soldier
            .route
            .back()
            .is_none_or(|end| end.distance(giant.position) > REPLAN_DISTANCE)
        {
            soldier.route = plan(
                &settings.map,
                &settings.terrain,
                soldier.position,
                giant.position,
            )
            .unwrap_or_default();
        }
    }
}

/// Turns the following walls to their giant and takes their fronts up to it. The walls on one giant
/// stand side by side in one line. A wall stands still while one of its soldiers, on their place, can
/// reach a giant that is not behind the wall. It keeps its shape where its ground has no room.
// TODO: a wall is disciplined and keeps its ranks. When soldiers have morale or fear, let low
// morale or high fear break up a wall.
pub fn follow(
    mut commands: Commands,
    settings: Res<Settings>,
    standing: StandingWalls,
    giants: Query<&Giant>,
    walls: Query<(Entity, &Wall, Ref<Following>)>,
    mut members: Query<(Entity, &mut Soldier, &InWall)>,
) {
    let mut targets: Vec<Entity> = walls.iter().map(|(.., order)| order.0).collect();
    targets.sort_unstable();
    targets.dedup();
    // Ground that walls move to in this run, which `standing` does not know yet.
    let mut claimed = Vec::new();
    for target in targets {
        let group = walls.iter().filter(|(.., order)| order.0 == target);
        let Ok(giant) = giants.get(target) else {
            for (id, ..) in group {
                commands.entity(id).remove::<Following>();
            }
            continue;
        };
        let new_order = group.clone().any(|(.., order)| order.is_changed());
        let group: Vec<(Entity, &Wall, bool)> = group
            .map(|(id, wall, _)| {
                let fights = members.iter().any(|(_, soldier, member)| {
                    if member.wall != id {
                        return false;
                    }
                    let place = wall.places[member.place].position;
                    // One who changes places counts as on their new place. The fit one takes the
                    // front, so the wall fights on, and the walls beside it keep their anchor.
                    let at = if member.changing > 0.0 {
                        place
                    } else {
                        soldier.position
                    };
                    fights(at, place, wall.front.facing(), giant.position)
                });
                (id, wall, fights)
            })
            .collect();
        let fronts: Vec<Front> = group.iter().map(|(_, wall, _)| wall.front).collect();
        let men: Vec<Vec2> = members
            .iter()
            .filter(|(.., member)| group.iter().any(|&(id, ..)| id == member.wall))
            .map(|(_, soldier, _)| soldier.position)
            .collect();
        let Some(from) = route_start(&settings.map, &fronts, &men, new_order, giant.position)
        else {
            continue;
        };
        let moving: Vec<(Entity, &Wall, Front)> = line_up(&settings, group, from, giant.position)
            .into_iter()
            .filter(|(id, wall, front, fights)| {
                // A new layout would leave two who pass each other half way through.
                let changing = members
                    .iter()
                    .any(|(.., member)| member.wall == *id && member.changing > 0.0);
                // Near its new place is not enough: a wall that must turn round can be near it.
                let there = front.middle().distance(wall.front.middle()) < NEAR_ENOUGH
                    && front.facing().dot(wall.front.facing()) > SAME_FACING;
                !*fights && !there && !changing
            })
            .map(|(id, wall, front, _)| (id, wall, front))
            .collect();
        let ids: Vec<Entity> = members
            .iter()
            .filter(|(.., member)| moving.iter().any(|&(id, ..)| id == member.wall))
            .map(|(soldier, ..)| soldier)
            .collect();
        let mut held = standing.held_without(&ids);
        held.extend(&claimed);
        let wanted: Vec<(Front, &[Place], usize)> = moving
            .iter()
            .map(|&(id, wall, front)| {
                let size = members.iter().filter(|(.., m)| m.wall == id).count();
                (front, wall.places.as_slice(), size)
            })
            .collect();
        let laid = lay_out(&settings.map, &wanted, held);
        for ((id, wall, front), places) in moving.into_iter().zip(laid) {
            let Some(places) = places else {
                continue;
            };
            claimed.extend(places.iter().map(|place| place.position));
            let own: Vec<_> = members
                .iter_mut()
                .filter(|(.., member)| member.wall == id)
                .collect();
            // Where their own places would go. Each takes the new place nearest to that.
            let offset = front.middle() - wall.front.middle();
            let from: Vec<Vec2> = own
                .iter()
                .map(|(.., member)| wall.places[member.place].position + offset)
                .collect();
            let own = own
                .into_iter()
                .map(|(soldier, body, member)| (soldier, body.into_inner(), member.formed));
            take_places(&mut commands, &settings, (id, &places), &from, own);
            commands.entity(id).insert(Wall { front, places });
        }
    }
}

/// The places of each wall on its new front, off the `held` ground. The fronts stand side by side, so
/// their places cannot meet. Each wall comes as its new front, the places it has now and its number
/// of soldiers. A wall with no room for all of them gets `None`, and its ground is not free for the
/// others.
fn lay_out(
    map: &TileMap,
    walls: &[(Front, &[Place], usize)],
    mut held: Vec<Vec2>,
) -> Vec<Option<Vec<Place>>> {
    let stuck: Vec<bool> = walls
        .iter()
        .map(|(front, _, size)| front.places(map, *size, &held).len() < *size)
        .collect();
    for ((_, stands, _), &stuck) in walls.iter().zip(&stuck) {
        if stuck {
            held.extend(stands.iter().map(|place| place.position));
        }
    }
    walls
        .iter()
        .zip(stuck)
        .map(|((front, _, size), stuck)| {
            let places = front.places(map, *size, &held);
            (!stuck && places.len() == *size).then_some(places)
        })
        .collect()
}

/// True when a soldier of a wall that faces `facing` fights the giant from their place.
fn fights(soldier: Vec2, place: Vec2, facing: Vec2, giant: Vec2) -> bool {
    in_reach(soldier, giant)
        // A wall that marches past has soldiers in reach who are not on their places.
        && on_place(soldier, place)
        // A wall turns round to a giant at its back.
        && (giant - soldier).dot(facing) >= -BODY_RADIUS
}

/// Where the route of some walls to their giant starts. It is the middle of the lines that they walk
/// to, so that they do not turn while they are on the way. A new order, or a giant that has got past
/// a line, needs the middle of the soldiers: a line can be on the other side of the giant. A route
/// cannot start over deep water, so there it is the soldier nearest to that middle.
fn route_start(
    map: &TileMap,
    fronts: &[Front],
    soldiers: &[Vec2],
    new_order: bool,
    giant: Vec2,
) -> Option<Vec2> {
    let passed = fronts
        .iter()
        .any(|front| (giant - front.middle()).dot(front.facing()) <= 0.0);
    if !new_order && !passed {
        return Some(Front::centre_of(fronts));
    }
    let count = u16::try_from(soldiers.len()).map_or(f32::MAX, f32::from);
    let middle = soldiers.iter().sum::<Vec2>() / count;
    let nearest = || {
        soldiers.iter().copied().min_by(|a, b| {
            a.distance_squared(middle)
                .total_cmp(&b.distance_squared(middle))
        })
    };
    (!soldiers.is_empty() && map.standable(middle))
        .then_some(middle)
        .or_else(nearest)
}

/// True when the middle of the front is against the giant, and faces it.
fn is_against(front: &Front, giant: Vec2) -> bool {
    let gap = giant - front.middle();
    gap.length() <= FRONT_GAP + NEAR_ENOUGH && gap.dot(front.facing()) > 0.0
}

/// Where each wall on one giant goes: side by side in one line, in the order that they stand now.
/// The line goes beside a wall that fights, or else beside one that is already against the giant.
/// `from` is where the route to the giant starts. The `bool` is "fights".
fn line_up<'a>(
    settings: &Settings,
    mut walls: Vec<(Entity, &'a Wall, bool)>,
    from: Vec2,
    giant: Vec2,
) -> Vec<(Entity, &'a Wall, Front, bool)> {
    let anchor = walls
        .iter()
        .find(|(.., fights)| *fights)
        .or_else(|| {
            walls
                .iter()
                .find(|(_, wall, _)| is_against(&wall.front, giant))
        })
        .map(|&(id, wall, _)| (id, wall));
    let facing = if let Some((_, wall)) = anchor {
        Some(wall.front.facing())
    } else {
        // The walls face the way that they walk in. That is the side with dry ground, when the giant
        // stands on a river bank. The last steps of a route can point anywhere, so they do not count.
        let corner = plan(&settings.map, &settings.terrain, from, giant).and_then(|route| {
            let far = |point: &&Vec2| point.distance(giant) > APPROACH_DISTANCE;
            route.iter().rev().find(far).copied()
        });
        (giant - corner.unwrap_or(from)).try_normalize()
    };
    let Some(facing) = facing else {
        return Vec::new();
    };
    let along = facing.perp();
    walls.sort_by(|a, b| {
        a.1.front
            .middle()
            .dot(along)
            .total_cmp(&b.1.front.middle().dot(along))
    });
    let fronts: Vec<Front> = walls.iter().map(|(_, wall, _)| wall.front).collect();
    let line = Front::in_line(&fronts, Vec2::ZERO, facing);
    let centre = walls
        .iter()
        .zip(&line)
        .find(|((id, ..), _)| anchor.is_some_and(|(anchor, _)| anchor == *id))
        .map_or(giant - facing * FRONT_GAP, |((_, wall, _), slot)| {
            wall.front.middle() - slot.middle()
        });
    walls
        .into_iter()
        .zip(line)
        .map(|((id, wall, fights), slot)| (id, wall, slot.moved_by(centre), fights))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};
    use rstest::rstest;

    use super::*;
    use crate::{
        battle::SOLDIER_REACH,
        control::cancel,
        map::TileMap,
        movement::MovementPlugin,
        soldier::Selected,
        wall::{order_to_point, order_wall},
    };

    /// 30 by 30 tiles of grass, so x and y run from -15 to 15. The giants have no plugin here, so
    /// they stay where a test puts them.
    fn app() -> App {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.map = TileMap::parse(&format!("{}\n", ".".repeat(30)).repeat(30)).unwrap();
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, MovementPlugin))
            .insert_resource(settings)
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
                100,
            )))
            .add_systems(
                FixedUpdate,
                (pursue, follow).before(crate::wall::close_ranks),
            );
        app.update();
        app
    }

    fn run(app: &mut App, seconds: u32) {
        for _ in 0..seconds * 10 {
            app.update();
        }
    }

    /// A line of soldiers from x = -2, one tile apart, at this height.
    fn soldiers<const N: usize>(app: &mut App, y: f32) -> [Entity; N] {
        let mut x = -2.0;
        [(); N].map(|()| {
            let id = app.world_mut().spawn(Soldier::at(Vec2::new(x, y))).id();
            x += 1.0;
            id
        })
    }

    fn giant(app: &mut App, position: Vec2) -> Entity {
        app.world_mut().spawn(Giant::at(position)).id()
    }

    type Ordered = (Entity, &'static mut Soldier, Option<&'static InWall>);

    fn attack(app: &mut App, chosen: &[Entity], giant: Entity) {
        let chosen = chosen.to_vec();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      standing: StandingWalls,
                      mut soldiers: Query<Ordered>| {
                    let ordered = soldiers
                        .iter_mut()
                        .filter(|(id, ..)| chosen.contains(id))
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    order_attack(&mut commands, &standing, ordered, giant);
                },
            )
            .unwrap();
    }

    /// A wall from x = -2 to 2 at this height, facing up the screen.
    fn draw(app: &mut App, chosen: &[Entity], y: f32) -> Entity {
        draw_line(app, chosen, [-2.0, y, 2.0, y])
    }

    fn draw_line(app: &mut App, chosen: &[Entity], [x, y, to_x, to_y]: [f32; 4]) -> Entity {
        let ids = chosen.to_vec();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      settings: Res<Settings>,
                      standing: StandingWalls,
                      mut soldiers: Query<Ordered>| {
                    let ordered = soldiers
                        .iter_mut()
                        .filter(|(id, ..)| ids.contains(id))
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    let (from, to) = (Vec2::new(x, y), Vec2::new(to_x, to_y));
                    order_wall(&mut commands, &settings, &standing, ordered, from, to);
                },
            )
            .unwrap();
        run(app, 15);
        app.world().get::<InWall>(chosen[0]).unwrap().wall
    }

    fn send(app: &mut App, chosen: &[Entity], target: Vec2) {
        let chosen = chosen.to_vec();
        app.world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      settings: Res<Settings>,
                      standing: StandingWalls,
                      mut soldiers: Query<Ordered>| {
                    let ordered = soldiers
                        .iter_mut()
                        .filter(|(id, ..)| chosen.contains(id))
                        .map(|(id, soldier, old)| (id, soldier.into_inner(), old));
                    order_to_point(&mut commands, &settings, &standing, ordered, target);
                },
            )
            .unwrap();
    }

    fn position(app: &App, id: Entity) -> Vec2 {
        app.world().get::<Soldier>(id).unwrap().position
    }

    fn route_len(app: &App, id: Entity) -> usize {
        app.world().get::<Soldier>(id).unwrap().route.len()
    }

    fn attacks(app: &App, id: Entity) -> Option<Entity> {
        app.world().get::<Attacking>(id).map(|order| order.0)
    }

    fn follows(app: &App, wall: Entity) -> Option<Entity> {
        app.world().get::<Following>(wall).map(|order| order.0)
    }

    fn front(app: &App, wall: Entity) -> (Vec2, Vec2) {
        let front = app.world().get::<Wall>(wall).unwrap().front;
        (front.middle(), front.facing())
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

    #[test]
    fn a_loose_soldier_chases_a_giant_until_it_is_in_reach() {
        let mut app = app();
        let ids: [Entity; 1] = soldiers(&mut app, 5.0);
        let target = giant(&mut app, Vec2::new(-2.0, -3.0));

        attack(&mut app, &ids, target);
        run(&mut app, 6);

        assert_eq!(attacks(&app, ids[0]), Some(target));
        assert_eq!(route_len(&app, ids[0]), 0);
        let away = position(&app, ids[0]).distance(Vec2::new(-2.0, -3.0));
        assert!((0.8..=SOLDIER_REACH).contains(&away), "{away}");
    }

    #[test]
    fn a_chasing_soldier_follows_a_giant_that_moves() {
        let mut app = app();
        let ids: [Entity; 1] = soldiers(&mut app, 5.0);
        let target = giant(&mut app, Vec2::new(-2.0, -3.0));
        attack(&mut app, &ids, target);
        run(&mut app, 1);

        app.world_mut().get_mut::<Giant>(target).unwrap().position = Vec2::new(8.0, 5.0);
        app.update();
        // They turn at once, and do not walk to the old place first.
        let heads_for = app
            .world()
            .get::<Soldier>(ids[0])
            .unwrap()
            .route
            .back()
            .copied();
        assert_eq!(heads_for, Some(Vec2::new(8.0, 5.0)));
        run(&mut app, 8);

        let away = position(&app, ids[0]).distance(Vec2::new(8.0, 5.0));
        assert!(away <= SOLDIER_REACH, "{away}");
    }

    #[test]
    fn the_attack_ends_when_the_giant_dies() {
        let mut app = app();
        let ids: [Entity; 1] = soldiers(&mut app, 5.0);
        let target = giant(&mut app, Vec2::new(-2.0, -3.0));
        attack(&mut app, &ids, target);
        run(&mut app, 1);

        app.world_mut().despawn(target);
        run(&mut app, 1);
        let stood = position(&app, ids[0]);
        run(&mut app, 3);

        assert_eq!(attacks(&app, ids[0]), None);
        assert_eq!(position(&app, ids[0]), stood);
    }

    #[test]
    fn part_of_a_wall_leaves_it_to_chase() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, Vec2::new(8.0, 0.0));

        attack(&mut app, &ids[..2], target);
        run(&mut app, 8);

        for id in &ids[..2] {
            assert_eq!(attacks(&app, *id), Some(target));
            assert!(app.world().get::<InWall>(*id).is_none());
            assert!(position(&app, *id).distance(Vec2::new(8.0, 0.0)) < 2.0);
        }
        assert_eq!(follows(&app, wall), None);
        assert_eq!(app.world().get::<InWall>(ids[2]).unwrap().wall, wall);
        assert!(position(&app, ids[2]).y > 5.5);
    }

    #[rstest]
    #[case::ahead(Vec2::new(0.0, -3.0))]
    #[case::to_one_side(Vec2::new(8.0, 6.0))]
    #[case::behind(Vec2::new(0.0, 12.0))]
    fn a_whole_wall_turns_to_the_giant_and_goes_up_to_it(#[case] at: Vec2) {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, at);

        attack(&mut app, &ids, target);
        run(&mut app, 20);

        assert_eq!(follows(&app, wall), Some(target));
        assert!(ids.iter().all(|&id| attacks(&app, id).is_none()));
        let (middle, facing) = front(&app, wall);
        assert!(facing.dot((at - middle).normalize()) > 0.95, "{facing}");
        assert!(middle.distance(at) < SOLDIER_REACH, "{middle}");
        assert!(
            ids.iter()
                .any(|&id| position(&app, id).distance(at) <= SOLDIER_REACH)
        );
        assert_eq!(out_of_place(&mut app), 0);
    }

    #[test]
    fn a_following_wall_goes_after_a_giant_that_moves() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, Vec2::new(0.0, 1.0));
        attack(&mut app, &ids, target);
        run(&mut app, 10);

        app.world_mut().get_mut::<Giant>(target).unwrap().position = Vec2::new(-8.0, -4.0);
        run(&mut app, 30);

        let (middle, _) = front(&app, wall);
        assert!(
            middle.distance(Vec2::new(-8.0, -4.0)) < SOLDIER_REACH,
            "{middle}"
        );
        assert_eq!(out_of_place(&mut app), 0);
    }

    #[test]
    fn a_wall_reaches_a_giant_on_the_far_bank_by_the_crossing() {
        let mut app = app();
        // Water across the map from y = -3 to 0, with a crossing at x from 5 to 10.
        let grass = ".".repeat(30) + "\n";
        let river = "~".repeat(20) + "=====~~~~~\n";
        let rows = [grass.repeat(12), river.repeat(3), grass.repeat(15)].concat();
        app.world_mut().resource_mut::<Settings>().map = TileMap::parse(&rows).unwrap();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        draw(&mut app, &ids, 6.0);
        // On the far bank, with the water between it and the wall.
        let at = Vec2::new(-6.0, -3.5);
        let target = giant(&mut app, at);

        attack(&mut app, &ids, target);
        run(&mut app, 40);

        assert!(
            ids.iter()
                .any(|&id| position(&app, id).distance(at) <= SOLDIER_REACH)
        );
        assert_eq!(out_of_place(&mut app), 0);
    }

    // By bog, the last leg of the route is a small step inside the tile of the giant.
    #[rstest]
    #[case::by_bog(Vec2::new(4.6, -10.3))]
    #[case::beside_it(Vec2::new(4.6, -10.7))]
    fn a_wall_does_not_walk_round_its_giant(#[case] at: Vec2) {
        let mut app = app();
        let shipped = Settings::parse(include_str!("../settings.toml")).unwrap();
        app.world_mut().resource_mut::<Settings>().map = shipped.map;
        let ids: [Entity; 5] = soldiers(&mut app, 6.0);
        let wall = draw(&mut app, &ids, 5.0);
        let target = giant(&mut app, at);

        attack(&mut app, &ids, target);
        run(&mut app, 60);

        // It comes from the south, and stays there.
        let (middle, facing) = front(&app, wall);
        assert!(middle.y > at.y, "{middle}");
        assert!(facing.y < 0.0, "{facing}");
    }

    #[test]
    fn a_wall_on_the_march_past_its_giant_turns_to_it_at_once() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        send(&mut app, &ids, Vec2::new(0.0, -12.0));
        run(&mut app, 3);
        // Right beside one end of the marching wall.
        let end = ids
            .map(|id| position(&app, id))
            .into_iter()
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        let at = end - Vec2::new(0.9, 0.0);
        let target = giant(&mut app, at);

        attack(&mut app, &ids, target);
        app.update();

        let (middle, _) = front(&app, wall);
        assert!(middle.distance(at) <= SOLDIER_REACH, "{middle} {at}");
    }

    // The march ends beyond the giant, far off or only just, so the soldiers and the end of their
    // march are on two different sides of it.
    #[rstest]
    #[case::far_beyond(9.0)]
    #[case::just_beyond(1.0)]
    fn a_wall_on_the_march_attacks_from_the_side_that_it_is_on(#[case] beyond: f32) {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        send(&mut app, &ids, Vec2::new(-0.7, -6.0));
        run(&mut app, 1);
        let at = Vec2::new(-0.7, -6.0 + beyond);
        let target = giant(&mut app, at);

        attack(&mut app, &ids, target);
        run(&mut app, 20);

        let (middle, facing) = front(&app, wall);
        assert!(middle.y > at.y, "{middle}");
        assert!(facing.abs_diff_eq(Vec2::NEG_Y, 0.1), "{facing}");
    }

    // A move keeps the facing, so a giant on the way of a march backwards is in front of its end.
    #[test]
    fn a_wall_marching_backwards_attacks_from_the_side_that_it_is_on() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 4.0);
        let wall = draw(&mut app, &ids, 2.0);
        send(&mut app, &ids, Vec2::new(-0.7, 12.0));
        run(&mut app, 1);
        let at = Vec2::new(-0.7, 10.0);
        let target = giant(&mut app, at);

        attack(&mut app, &ids, target);
        run(&mut app, 20);

        let (middle, facing) = front(&app, wall);
        assert!(middle.y < at.y, "{middle}");
        assert!(facing.abs_diff_eq(Vec2::Y, 0.1), "{facing}");
    }

    // A giant that walks to meet a wall steps over the line that the wall walks to, long before the
    // men get there.
    #[test]
    fn a_wall_does_not_turn_round_when_its_giant_steps_over_its_goal() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, Vec2::new(-0.7, -6.0));
        attack(&mut app, &ids, target);
        run(&mut app, 1);

        // Past the goal line, and still far ahead of the men.
        app.world_mut().get_mut::<Giant>(target).unwrap().position.y = -4.5;
        app.update();

        let (middle, facing) = front(&app, wall);
        assert!(facing.abs_diff_eq(Vec2::NEG_Y, 0.1), "{facing}");
        assert!(middle.y > -4.5, "{middle}");
    }

    // Two walls side by side have their middle in the gap, where no soldier stands.
    #[rstest]
    #[case::near(2.0)]
    #[case::further(5.0)]
    fn walls_side_by_side_come_straight_at_a_giant_ahead_of_them(#[case] off: f32) {
        let mut app = app();
        let left: [Entity; 10] = soldiers(&mut app, 8.0);
        let right: [Entity; 10] = soldiers(&mut app, 10.0);
        let first = draw_line(&mut app, &left, [-7.0, 6.0, -1.0, 6.0]);
        let second = draw_line(&mut app, &right, [1.0, 6.0, 7.0, 6.0]);
        let target = giant(&mut app, Vec2::new(-0.075, 6.0 - off));
        let chosen: Vec<Entity> = left.into_iter().chain(right).collect();

        attack(&mut app, &chosen, target);
        run(&mut app, 20);

        for wall in [first, second] {
            let (_, facing) = front(&app, wall);
            assert!(facing.abs_diff_eq(Vec2::NEG_Y, 0.05), "{facing}");
        }
    }

    #[rstest]
    #[case::ahead(Vec2::ZERO, Vec2::ZERO, Vec2::new(0.0, -1.0), true)]
    #[case::beside(Vec2::ZERO, Vec2::ZERO, Vec2::new(1.0, 0.0), true)]
    #[case::out_of_reach(Vec2::ZERO, Vec2::ZERO, Vec2::new(0.0, -SOLDIER_REACH - 0.1), false)]
    #[case::off_their_place(Vec2::ZERO, Vec2::X, Vec2::new(0.0, -1.0), false)]
    #[case::behind(Vec2::ZERO, Vec2::ZERO, Vec2::new(0.0, 1.0), false)]
    fn a_soldier_fights_from_their_place_a_giant_that_is_not_behind(
        #[case] soldier: Vec2,
        #[case] place: Vec2,
        #[case] giant: Vec2,
        #[case] fought: bool,
    ) {
        assert_eq!(fights(soldier, place, Vec2::NEG_Y, giant), fought);
    }

    // A line from x = -1 to 1 at y = 0, facing up the screen, with its soldiers at y = 4 and 6.
    #[rstest]
    #[case::on_the_way(false, -3.0, &[0.0, 1.0], Some(Vec2::ZERO))]
    #[case::a_new_order(true, -3.0, &[0.0, 1.0], Some(Vec2::new(0.5, 4.0)))]
    #[case::the_giant_past_the_line(false, 0.5, &[0.0, 1.0], Some(Vec2::new(0.5, 4.0)))]
    // Their middle, at x = 3.5, is over the water.
    #[case::over_water(true, -3.0, &[0.0, 4.5, 6.0], Some(Vec2::new(4.5, 4.0)))]
    #[case::no_one(true, -3.0, &[], None)]
    fn a_route_starts_at_the_line_or_at_the_soldiers(
        #[case] new_order: bool,
        #[case] giant_y: f32,
        #[case] soldiers_x: &[f32],
        #[case] start: Option<Vec2>,
    ) {
        // x and y run from -10 to 10. Water from x = 3 to 4.
        let row = format!("{}~{}\n", ".".repeat(13), ".".repeat(6));
        let map = TileMap::parse(&row.repeat(20)).unwrap();
        let front = Front::new(Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0), 3, 1.0).unwrap();
        let soldiers: Vec<Vec2> = soldiers_x.iter().map(|&x| Vec2::new(x, 4.0)).collect();

        let from = route_start(
            &map,
            &[front],
            &soldiers,
            new_order,
            Vec2::new(0.0, giant_y),
        );

        assert_eq!(from, start);
    }

    // Behind the wall, and so near that the turned wall stands where it stood before.
    #[test]
    fn a_wall_with_its_giant_at_its_back_turns_round() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, Vec2::new(-0.7, 6.95));

        attack(&mut app, &ids, target);
        run(&mut app, 10);

        let (_, facing) = front(&app, wall);
        assert!(facing.abs_diff_eq(Vec2::Y, 0.1), "{facing}");
    }

    #[test]
    fn a_wall_beside_one_at_the_giant_stays_when_those_fighters_are_pushed_about() {
        let mut app = app();
        let first: [Entity; 5] = soldiers(&mut app, 8.0);
        let second: [Entity; 5] = soldiers(&mut app, 12.0);
        draw(&mut app, &first, 6.0);
        let joins = draw_line(&mut app, &second, [6.0, 11.0, 9.0, 11.0]);
        // Against the middle of the first wall, which spans x from -2 to 0.6.
        let target = giant(&mut app, Vec2::new(-0.7, 5.2));
        let chosen: Vec<Entity> = first.into_iter().chain(second).collect();
        attack(&mut app, &chosen, target);
        run(&mut app, 20);
        let stood = front(&app, joins);

        for id in first {
            app.world_mut().get_mut::<Soldier>(id).unwrap().position.y += 1.0;
        }
        app.update();

        assert_eq!(front(&app, joins), stood);
    }

    #[test]
    fn a_third_wall_takes_its_facing_and_its_place_from_the_same_fighter() {
        let mut app = app();
        let east: [Entity; 5] = soldiers(&mut app, 8.0);
        let south: [Entity; 5] = soldiers(&mut app, 10.0);
        let third: [Entity; 5] = soldiers(&mut app, 12.0);
        // Both face the giant at (0, 0): one from the east and one from the south.
        let first = draw_line(&mut app, &east, [0.9, 1.6, 0.9, -1.0]);
        let second = draw_line(&mut app, &south, [-2.6, 0.9, 0.0, 0.9]);
        let joins = draw_line(&mut app, &third, [-9.0, 11.0, -6.0, 11.0]);
        let target = giant(&mut app, Vec2::ZERO);
        let chosen: Vec<Entity> = east.into_iter().chain(south).chain(third).collect();

        attack(&mut app, &chosen, target);
        run(&mut app, 30);

        let (middle, facing) = front(&app, joins);
        let beside = [first, second].into_iter().any(|fighter| {
            let (other, way) = front(&app, fighter);
            facing.abs_diff_eq(way, 1e-3) && (middle - other).dot(way).abs() < 1e-3
        });
        assert!(beside, "{middle} {facing}");
    }

    #[test]
    fn a_wall_that_touches_its_giant_holds_still() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        // In reach of one end of the wall, and off to the side of its middle.
        let target = giant(&mut app, Vec2::new(1.3, 5.3));
        let before = front(&app, wall);

        attack(&mut app, &ids, target);
        run(&mut app, 5);

        assert_eq!(front(&app, wall), before);
    }

    #[test]
    fn a_wall_on_the_way_to_a_still_giant_is_laid_out_only_once() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, Vec2::new(0.0, -8.0));
        attack(&mut app, &ids, target);
        run(&mut app, 1);
        let laid = |app: &App| {
            app.world()
                .entity(wall)
                .get_ref::<Wall>()
                .map(|wall| wall.last_changed())
        };
        let first = laid(&app);

        run(&mut app, 2);

        assert_eq!(laid(&app), first);
    }

    #[test]
    fn a_wall_with_no_room_at_its_giant_keeps_its_shape() {
        let mut app = app();
        // The top half is water, except for the one tile that the giant stands on.
        let water = "~".repeat(30) + "\n";
        let island = "~".repeat(15) + "." + &"~".repeat(14) + "\n";
        let grass = ".".repeat(30) + "\n";
        let rows = [water.repeat(7), island, water.repeat(7), grass.repeat(15)].concat();
        app.world_mut().resource_mut::<Settings>().map = TileMap::parse(&rows).unwrap();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, Vec2::new(0.5, -7.5));
        let before = front(&app, wall);

        attack(&mut app, &ids, target);
        run(&mut app, 5);

        assert_eq!(front(&app, wall), before);
        assert!(
            ids.iter()
                .all(|&id| app.world().get::<InWall>(id).is_some())
        );
        assert_eq!(follows(&app, wall), Some(target));
    }

    #[test]
    fn an_attack_takes_the_post_away() {
        let mut app = app();
        let ids: [Entity; 1] = soldiers(&mut app, 5.0);
        app.world_mut().entity_mut(ids[0]).insert(Post(Vec2::ONE));
        let target = giant(&mut app, Vec2::new(0.0, -8.0));

        attack(&mut app, &ids, target);

        assert!(app.world().get::<Post>(ids[0]).is_none());
    }

    #[test]
    fn a_wall_holds_when_its_giant_dies() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, Vec2::new(0.0, -8.0));
        attack(&mut app, &ids, target);
        run(&mut app, 3);

        app.world_mut().despawn(target);
        run(&mut app, 1);
        let line = front(&app, wall);
        run(&mut app, 10);

        assert_eq!(follows(&app, wall), None);
        assert_eq!(front(&app, wall), line);
        assert_eq!(out_of_place(&mut app), 0);
    }

    #[test]
    fn two_walls_after_one_giant_do_not_share_ground() {
        let mut app = app();
        let first: [Entity; 4] = soldiers(&mut app, 8.0);
        let second: [Entity; 4] = soldiers(&mut app, 11.0);
        draw(&mut app, &first, 6.0);
        draw(&mut app, &second, 10.0);
        let target = giant(&mut app, Vec2::new(0.0, -4.0));
        let chosen: Vec<Entity> = first.into_iter().chain(second).collect();

        attack(&mut app, &chosen, target);
        run(&mut app, 20);

        let places: Vec<Vec2> = app
            .world_mut()
            .query::<&Wall>()
            .iter(app.world())
            .flat_map(|wall| wall.places.iter().map(|place| place.position))
            .collect();
        assert_eq!(places.len(), 8);
        for (index, place) in places.iter().enumerate() {
            for other in &places[index + 1..] {
                assert!(place.distance(*other) >= 0.59, "{place} {other}");
            }
        }
        assert_eq!(out_of_place(&mut app), 0);
    }

    #[rstest]
    #[case::ahead(Vec2::new(0.0, -4.0))]
    #[case::to_one_side(Vec2::new(10.0, -2.0))]
    #[case::behind(Vec2::new(1.0, 13.0))]
    fn walls_side_by_side_go_up_to_one_giant_without_crossing(#[case] at: Vec2) {
        let mut app = app();
        let left: [Entity; 10] = soldiers(&mut app, 8.0);
        let right: [Entity; 10] = soldiers(&mut app, 10.0);
        let first = draw_line(&mut app, &left, [-7.0, 6.0, -1.0, 6.0]);
        let second = draw_line(&mut app, &right, [1.0, 6.0, 7.0, 6.0]);
        let target = giant(&mut app, at);
        let chosen: Vec<Entity> = left.into_iter().chain(right).collect();

        attack(&mut app, &chosen, target);
        run(&mut app, 45);

        for ids in [left, right] {
            let near = ids
                .iter()
                .any(|&id| position(&app, id).distance(at) <= SOLDIER_REACH);
            assert!(near, "a wall does not reach the giant");
        }
        assert_eq!(out_of_place(&mut app), 0);
        // One line: the same facing, and neither wall goes through the other to the other end.
        let ((left_middle, facing), (right_middle, other)) =
            (front(&app, first), front(&app, second));
        assert!(facing.abs_diff_eq(other, 1e-3), "{facing} {other}");
        let along = facing.perp();
        assert!((right_middle - left_middle).dot(along) * Vec2::X.dot(along) >= -1e-3);
    }

    // The one soldier in reach steps off their place, as they do when they change places.
    #[rstest]
    #[case::who_changes_places(1.0, true)]
    #[case::who_was_pushed_there(0.0, false)]
    fn a_following_wall_waits_for_a_fighter(#[case] changing: f32, #[case] waits: bool) {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 5.0);
        let wall = draw(&mut app, &ids, 3.0);
        let end = ids
            .into_iter()
            .max_by(|&a, &b| position(&app, a).x.total_cmp(&position(&app, b).x))
            .unwrap();
        let beside = position(&app, end) + Vec2::new(0.6, -0.7);
        let target = giant(&mut app, beside);
        attack(&mut app, &ids, target);
        run(&mut app, 1);
        let stood = front(&app, wall);
        app.world_mut().get_mut::<InWall>(end).unwrap().changing = changing;
        app.world_mut().get_mut::<Soldier>(end).unwrap().position.x += 0.65;

        app.update();

        assert_eq!(front(&app, wall) == stood, waits);
    }

    #[test]
    fn a_wall_lines_up_beside_one_that_already_fights() {
        let mut app = app();
        let first: [Entity; 5] = soldiers(&mut app, 8.0);
        let second: [Entity; 5] = soldiers(&mut app, 12.0);
        let fights = draw(&mut app, &first, 6.0);
        let joins = draw_line(&mut app, &second, [6.0, 11.0, 9.0, 11.0]);
        // In reach of the right end of the first wall, and off to the side of its middle.
        let target = giant(&mut app, Vec2::new(1.4, 5.3));
        let before = front(&app, fights);
        let chosen: Vec<Entity> = first.into_iter().chain(second).collect();

        attack(&mut app, &chosen, target);
        run(&mut app, 30);

        assert_eq!(front(&app, fights), before);
        let (middle, facing) = front(&app, joins);
        assert!(facing.abs_diff_eq(before.1, 1e-3), "{facing}");
        let beside = before.0 + Vec2::X * 5.0 * 0.65;
        assert!(middle.abs_diff_eq(beside, 1e-3), "{middle} {beside}");
    }

    // The line is made beside one of them, but the other one fights where it is too.
    #[test]
    fn two_walls_that_fight_both_hold_still() {
        let mut app = app();
        let first: [Entity; 5] = soldiers(&mut app, 8.0);
        let second: [Entity; 5] = soldiers(&mut app, 2.0);
        let left = draw_line(&mut app, &first, [-3.2, 6.0, -0.6, 6.0]);
        // Drawn the other way, so it faces down the screen, at the giant.
        let right = draw_line(&mut app, &second, [3.2, 4.6, 0.6, 4.6]);
        let target = giant(&mut app, Vec2::new(0.0, 5.3));
        let before = (front(&app, left), front(&app, right));
        let chosen: Vec<Entity> = first.into_iter().chain(second).collect();

        attack(&mut app, &chosen, target);
        run(&mut app, 5);

        assert_eq!((front(&app, left), front(&app, right)), before);
    }

    // The new ground of the front wall lies partly on the old ground of one of the two.
    #[test]
    fn walls_that_move_to_one_giant_do_not_keep_off_their_own_old_ground() {
        let mut app = app();
        // Two full ranks each, so a place that is left out is made up in a third one.
        let first: [Entity; 14] = soldiers(&mut app, 8.0);
        let second: [Entity; 14] = soldiers(&mut app, 10.0);
        draw(&mut app, &first, 6.0);
        draw(&mut app, &second, 8.0);
        let target = giant(&mut app, Vec2::new(-0.1, 4.2));
        let chosen: Vec<Entity> = first.into_iter().chain(second).collect();

        attack(&mut app, &chosen, target);
        run(&mut app, 20);

        for wall in app.world_mut().query::<&Wall>().iter(app.world()) {
            let line = wall.front.middle().y;
            for place in &wall.places {
                assert!(place.position.y - line < 0.7, "{} {line}", place.position);
            }
        }
        assert_eq!(out_of_place(&mut app), 0);
    }

    #[rstest]
    #[case::small_first(3, 8)]
    #[case::big_first(8, 3)]
    fn walls_of_different_sizes_go_for_one_giant(#[case] front: usize, #[case] rear: usize) {
        let mut app = app();
        let first: [Entity; 8] = soldiers(&mut app, 8.0);
        let second: [Entity; 8] = soldiers(&mut app, 12.0);
        draw_line(&mut app, &first[..front], [-6.0, 6.0, -2.0, 6.0]);
        draw_line(&mut app, &second[..rear], [2.0, 6.0, 6.0, 6.0]);
        let target = giant(&mut app, Vec2::new(0.0, -8.0));
        let chosen: Vec<Entity> = first[..front]
            .iter()
            .chain(&second[..rear])
            .copied()
            .collect();

        attack(&mut app, &chosen, target);
        run(&mut app, 30);

        assert_eq!(out_of_place(&mut app), 0);
    }

    #[test]
    fn walls_on_two_giants_do_not_share_ground() {
        let mut app = app();
        let first: [Entity; 5] = soldiers(&mut app, 8.0);
        let second: [Entity; 5] = soldiers(&mut app, 10.0);
        draw_line(&mut app, &first, [-4.0, 6.0, -1.0, 6.0]);
        draw_line(&mut app, &second, [1.0, 6.0, 4.0, 6.0]);
        // Two giants side by side, much closer together than the walls are wide.
        let left = giant(&mut app, Vec2::new(-0.6, -4.0));
        let right = giant(&mut app, Vec2::new(0.6, -4.0));

        attack(&mut app, &first, left);
        attack(&mut app, &second, right);
        run(&mut app, 30);

        let places: Vec<Vec2> = app
            .world_mut()
            .query::<&Wall>()
            .iter(app.world())
            .flat_map(|wall| wall.places.iter().map(|place| place.position))
            .collect();
        assert_eq!(places.len(), 10);
        for (index, place) in places.iter().enumerate() {
            for other in &places[index + 1..] {
                assert!(place.distance(*other) >= 0.59, "{place} {other}");
            }
        }
    }

    #[test]
    fn a_wall_with_no_room_keeps_its_ground_from_the_others() {
        // Water from x = 2 to the right.
        let map = TileMap::parse(&format!("{}\n", "............~~~~~~~~").repeat(20)).unwrap();
        let line =
            |x: f32| Front::new(Vec2::new(x, 0.0), Vec2::new(x + 1.3, 0.0), 3, 0.65).unwrap();
        let stuck_stands = line(0.0).places(&map, 3, &[]);
        let other_stands = line(-8.0).places(&map, 3, &[]);
        // The first wall wants the ground of the second one, which has nowhere to go.
        let walls = [
            (line(0.0), other_stands.as_slice(), 3),
            (line(5.0), stuck_stands.as_slice(), 3),
        ];

        let laid = lay_out(&map, &walls, Vec::new());

        assert_eq!(laid[1], None);
        let places = laid[0].as_ref().unwrap();
        assert_eq!(places.len(), 3);
        for place in places {
            for other in &stuck_stands {
                assert!(
                    place.position.distance(other.position) >= 0.59,
                    "{}",
                    place.position
                );
            }
        }
    }

    #[test]
    fn stopped_soldiers_stay_while_the_others_attack_on() {
        let mut app = app();
        let walled: [Entity; 10] = soldiers(&mut app, 9.0);
        let chasers: [Entity; 3] =
            [6.0, 8.0, 10.0].map(|x| app.world_mut().spawn(Soldier::at(Vec2::new(x, 8.0))).id());
        let wall = draw(&mut app, &walled, 6.0);
        let at = Vec2::new(0.0, -10.0);
        let target = giant(&mut app, at);
        let chosen: Vec<Entity> = walled.into_iter().chain(chasers).collect();
        attack(&mut app, &chosen, target);
        run(&mut app, 3);
        let rear = walled
            .into_iter()
            .find(|&id| {
                let member = app.world().get::<InWall>(id).unwrap();
                app.world().get::<Wall>(wall).unwrap().places[member.place].rank == 1
            })
            .unwrap();
        let stopped = [chasers[0], rear];
        for id in stopped {
            app.world_mut().entity_mut(id).insert(Selected);
        }
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::KeyX);
        app.world_mut().insert_resource(keys);

        app.world_mut().run_system_once(cancel).unwrap();
        app.update();
        let stood = stopped.map(|id| position(&app, id));
        run(&mut app, 30);

        for (id, stood) in stopped.into_iter().zip(stood) {
            assert_eq!(attacks(&app, id), None);
            assert!(app.world().get::<InWall>(id).is_none());
            assert!(position(&app, id).distance(stood) < 0.3, "{stood}");
        }
        for id in &chasers[1..] {
            assert!(position(&app, *id).distance(at) <= SOLDIER_REACH);
        }
        assert_eq!(follows(&app, wall), Some(target));
        assert!(front(&app, wall).0.distance(at) <= SOLDIER_REACH);
    }

    #[rstest]
    #[case::a_move(false)]
    #[case::a_new_wall(true)]
    fn a_new_order_ends_the_attack_of_loose_soldiers(#[case] draws: bool) {
        let mut app = app();
        let ids: [Entity; 3] = soldiers(&mut app, 8.0);
        let target = giant(&mut app, Vec2::new(0.0, -8.0));
        attack(&mut app, &ids, target);
        run(&mut app, 1);

        if draws {
            draw(&mut app, &ids, 10.0);
        } else {
            send(&mut app, &ids, Vec2::new(0.0, 10.0));
        }
        run(&mut app, 8);

        for id in ids {
            assert_eq!(attacks(&app, id), None);
            assert!(position(&app, id).y > 9.0, "{}", position(&app, id));
        }
    }

    #[test]
    fn a_move_ends_the_following_of_a_wall() {
        let mut app = app();
        let ids: [Entity; 5] = soldiers(&mut app, 8.0);
        let wall = draw(&mut app, &ids, 6.0);
        let target = giant(&mut app, Vec2::new(0.0, -8.0));
        attack(&mut app, &ids, target);
        run(&mut app, 2);

        send(&mut app, &ids, Vec2::new(0.0, 10.0));
        run(&mut app, 30);

        assert_eq!(follows(&app, wall), None);
        let (middle, _) = front(&app, wall);
        assert!(middle.distance(Vec2::new(0.0, 10.0)) < 1e-3, "{middle}");
    }
}
