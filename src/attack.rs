//! Attack orders. A loose soldier chases a giant. A wall follows it as one block.

use bevy::prelude::*;

use crate::{
    battle::in_reach,
    giant::{GIANT_RADIUS, Giant},
    map::BODY_RADIUS,
    route::plan,
    settings::Settings,
    soldier::Soldier,
    wall::{InWall, Post, StandingWalls, Wall, take_places},
};

/// A chasing soldier finds a new route when the giant is this far from the end of the old one.
const REPLAN_DISTANCE: f32 = 0.5;
/// How far the front of a following wall stands from the middle of its giant: shields against it.
const FRONT_GAP: f32 = BODY_RADIUS + GIANT_RADIUS;
/// A following wall is not laid out again until it wants to be this far from where it is. It is
/// small, so that the middle of the front can reach the giant.
const NEAR_ENOUGH: f32 = 0.25;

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

/// Turns each following wall to its giant and takes its front up to it. The wall stands still while
/// one of its soldiers can reach the giant. It keeps its shape where its ground has no room.
// TODO: a wall is disciplined and keeps its ranks. When soldiers have morale or fear, let low
// morale or high fear break up a wall.
pub fn follow(
    mut commands: Commands,
    settings: Res<Settings>,
    standing: StandingWalls,
    giants: Query<&Giant>,
    walls: Query<(Entity, &Wall, &Following)>,
    mut members: Query<(Entity, &mut Soldier, &InWall)>,
) {
    // Ground that a wall before this one in the loop moves to, which `standing` does not know yet.
    let mut claimed = Vec::new();
    for (id, wall, &Following(giant)) in &walls {
        let Ok(giant) = giants.get(giant) else {
            commands.entity(id).remove::<Following>();
            continue;
        };
        let own: Vec<_> = members
            .iter_mut()
            .filter(|(.., member)| member.wall == id)
            .collect();
        if own
            .iter()
            .any(|(_, soldier, _)| in_reach(soldier.position, giant.position))
        {
            continue;
        }
        let middle = wall.front.middle();
        // The wall faces the way that it walks in, the last leg of the way to the giant. That is the
        // side with dry ground, when the giant stands on a river bank.
        let from = plan(&settings.map, &settings.terrain, middle, giant.position)
            .and_then(|route| route.iter().rev().nth(1).copied())
            .unwrap_or(middle);
        let Some(facing) = (giant.position - from).try_normalize() else {
            continue;
        };
        let front = wall
            .front
            .turned_to(giant.position - facing * FRONT_GAP, facing);
        if front.middle().distance(middle) < NEAR_ENOUGH {
            continue;
        }
        let ids: Vec<Entity> = own.iter().map(|&(soldier, ..)| soldier).collect();
        let mut held = standing.held_without(&ids);
        held.extend(&claimed);
        let places = front.places(&settings.map, own.len(), &held);
        if places.len() < own.len() {
            continue;
        }
        claimed.extend(places.iter().map(|place| place.position));
        // Where their own places would go. Each takes the new place nearest to that.
        let from: Vec<Vec2> = own
            .iter()
            .map(|(.., member)| wall.places[member.place].position + front.middle() - middle)
            .collect();
        let own = own
            .into_iter()
            .map(|(soldier, body, member)| (soldier, body.into_inner(), member.formed));
        take_places(&mut commands, &settings, (id, &places), &from, own);
        commands.entity(id).insert(Wall { front, places });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};
    use rstest::rstest;

    use super::*;
    use crate::{
        battle::SOLDIER_REACH,
        map::TileMap,
        movement::MovementPlugin,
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
                    let (from, to) = (Vec2::new(-2.0, y), Vec2::new(2.0, y));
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
