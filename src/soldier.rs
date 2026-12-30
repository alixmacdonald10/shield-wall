use std::collections::VecDeque;

use bevy::prelude::*;

use crate::{
    battle::{Health, Reload},
    map::TileMap,
    route::plan,
    settings::{Settings, TerrainSettings},
    spots::{assign, spots},
    stamina::Stamina,
};

pub const SOLDIER_HEIGHT: f32 = 0.9;
pub const SOLDIER_WIDTH: f32 = 0.5;

/// How far the warband starts from the bottom edge of the map, in tiles.
const START_FROM_EDGE: f32 = 4.0;

/// A soldier on the ground plane, as (world X, world Z).
#[derive(Component, Debug)]
#[require(Stamina)]
pub struct Soldier {
    pub position: Vec2,
    /// The points that are still to walk to, the next one first.
    pub route: VecDeque<Vec2>,
}

impl Soldier {
    #[must_use]
    pub fn at(position: Vec2) -> Self {
        Self {
            position,
            route: VecDeque::new(),
        }
    }
}

#[derive(Component)]
pub struct Selected;

/// The middle of the box of a soldier that stands at the point.
#[must_use]
pub fn body_centre(map: &TileMap, position: Vec2) -> Vec3 {
    let height = map.ground_height(position) + SOLDIER_HEIGHT / 2.0;
    Vec3::new(position.x, height, position.y)
}

/// Replaces all soldiers with a new warband at the bottom of the map.
pub fn spawn_warband(
    mut commands: Commands,
    settings: Res<Settings>,
    old_soldiers: Query<Entity, With<Soldier>>,
) {
    for soldier in &old_soldiers {
        commands.entity(soldier).despawn();
    }
    let map = &settings.map;
    let start = Vec2::new(0.0, map.half_extent().y - START_FROM_EDGE);
    let wanted = usize::from(settings.warband.soldiers);
    let places = spots(map, start, wanted, |_| true);
    if places.len() < wanted {
        warn!(
            wanted,
            placed = places.len(),
            "not enough dry ground for the warband"
        );
    }
    for place in places {
        commands.spawn((
            Soldier::at(place),
            Health::full(settings.warband.health),
            Reload::default(),
        ));
    }
}

/// Gives each soldier a place near `target`, where `allowed` says so, and a route to it.
/// A soldier with no way there stops.
pub fn order_move<'a>(
    map: &TileMap,
    terrain: &TerrainSettings,
    soldiers: impl IntoIterator<Item = &'a mut Soldier>,
    target: Vec2,
    allowed: impl Fn(Vec2) -> bool,
) {
    let soldiers: Vec<&mut Soldier> = soldiers.into_iter().collect();
    let positions: Vec<Vec2> = soldiers.iter().map(|soldier| soldier.position).collect();
    let places = assign(&positions, spots(map, target, soldiers.len(), allowed));
    for (soldier, place) in soldiers.into_iter().zip(places) {
        soldier.route = place
            .and_then(|place| plan(map, terrain, soldier.position, place))
            .unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(soldiers: u16, rows: &str) -> Settings {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.warband.soldiers = soldiers;
        settings.map = TileMap::parse(rows).unwrap();
        settings
    }

    fn positions(app: &mut App) -> Vec<Vec2> {
        app.world_mut()
            .query::<&Soldier>()
            .iter(app.world())
            .map(|soldier| soldier.position)
            .collect()
    }

    #[test]
    fn a_restart_replaces_the_warband_at_the_bottom_of_the_map() {
        let mut app = App::new();
        app.insert_resource(settings(5, &"..........\n".repeat(20)))
            .add_systems(Update, spawn_warband);

        app.update();
        app.update();

        let health = app.world().resource::<Settings>().warband.health;
        let ready: Vec<f32> = app
            .world_mut()
            .query::<(&Health, &Reload, &Soldier)>()
            .iter(app.world())
            .map(|(health, ..)| health.left)
            .collect();
        assert_eq!(ready, [health; 5]);
        let soldiers = positions(&mut app);
        assert_eq!(soldiers.len(), 5);
        assert!(soldiers.contains(&Vec2::new(0.0, 6.0)), "{soldiers:?}");
    }

    #[test]
    fn spawns_only_the_soldiers_that_fit() {
        let mut app = App::new();
        app.insert_resource(settings(5, "..\n"))
            .add_systems(Update, spawn_warband);

        app.update();

        assert_eq!(positions(&mut app).len(), 2);
    }

    #[test]
    fn an_order_sends_each_soldier_to_its_own_place() {
        let settings = settings(2, &"..........\n".repeat(10));
        let mut first = Soldier::at(Vec2::new(-3.0, 0.0));
        let mut second = Soldier::at(Vec2::new(-2.0, 0.0));

        let target = Vec2::new(2.0, 0.0);
        order_move(
            &settings.map,
            &settings.terrain,
            [&mut first, &mut second],
            target,
            |_| true,
        );

        let ends = [first.route.back().unwrap(), second.route.back().unwrap()];
        assert!(ends[0].distance(*ends[1]) > 0.7, "{ends:?}");
        assert!(
            ends.iter().all(|end| end.distance(target) < 1.0),
            "{ends:?}"
        );
    }

    #[test]
    fn an_order_stops_a_soldier_that_gets_no_place() {
        let settings = settings(1, ".\n");
        let old = Vec2::new(0.1, 0.1);
        let mut soldiers = [-0.1, 0.1].map(|x| {
            let mut soldier = Soldier::at(Vec2::new(x, 0.0));
            soldier.route.push_back(old);
            soldier
        });

        order_move(
            &settings.map,
            &settings.terrain,
            &mut soldiers,
            Vec2::ZERO,
            |_| true,
        );

        let routes = soldiers.map(|soldier| soldier.route);
        assert_eq!(routes.iter().filter(|route| route.is_empty()).count(), 1);
        assert!(
            routes.iter().all(|route| !route.contains(&old)),
            "{routes:?}"
        );
    }

    #[test]
    fn an_order_with_no_way_there_stops_the_soldier() {
        let settings = settings(1, "..\n~~\n..\n");
        let mut soldier = Soldier::at(Vec2::new(-0.5, -1.0));
        soldier.route.push_back(Vec2::new(0.5, -1.0));

        order_move(
            &settings.map,
            &settings.terrain,
            [&mut soldier],
            Vec2::new(0.0, 1.0),
            |_| true,
        );

        assert_eq!(soldier.route.len(), 0);
    }
}
