//! A soldier whom a swing throws back slides away from the giant, and drowns in deep water.

use bevy::prelude::*;

use crate::{
    map::{Tile, TileMap, line_steps},
    settings::Settings,
    soldier::Soldier,
};

/// The tiles each second of a slide.
pub const KNOCK_SPEED: f32 = 8.0;

/// A soldier on the way to where a swing throws them.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct Knocked {
    pub to: Vec2,
    /// The seconds that are left of the slide.
    pub left: f32,
    pub drowns: bool,
}

impl Knocked {
    /// The slide of a soldier at `from` who is thrown `distance` tiles along `away`, a unit vector.
    /// It ends on the last ground that holds them, or where their middle goes over deep water.
    #[must_use]
    pub fn thrown(map: &TileMap, from: Vec2, away: Vec2, distance: f32) -> Self {
        let steps = line_steps(distance);
        let mut to = from;
        let mut drowns = false;
        for step in 1..=steps {
            let point = from + away * (distance * f32::from(step) / f32::from(steps));
            match map.tile_at(point) {
                None => break,
                Some(Tile::DeepWater) => {
                    to = point;
                    drowns = true;
                    break;
                }
                Some(_) if map.standable(point) => to = point,
                // Over the edge of the water, but not in it.
                Some(_) => {}
            }
        }
        Self {
            to,
            left: from.distance(to) / KNOCK_SPEED,
            drowns,
        }
    }

    /// Takes the soldier at `position` on for `seconds` of the slide. A push can move them to where
    /// the end is behind the water. A slide that is to end on dry ground stops there.
    pub fn slide(&mut self, map: &TileMap, position: &mut Vec2, seconds: f32) {
        self.left -= seconds;
        let next = position.move_towards(self.to, KNOCK_SPEED * seconds);
        if self.drowns || map.dry_line(*position, next) {
            *position = next;
        } else {
            self.left = 0.0;
        }
    }
}

/// Where a soldier went under, for as long as the splash shows.
#[derive(Component)]
pub struct Splash {
    pub at: Vec2,
    pub age: f32,
}

/// Ends each slide that is over. A soldier who is then over deep water is gone.
pub fn land(
    mut commands: Commands,
    settings: Res<Settings>,
    knocked: Query<(Entity, &Knocked, &Soldier)>,
) {
    for (soldier, knocked, body) in &knocked {
        if knocked.left > 0.0 {
            continue;
        }
        // Others in the way can stop the slide short of the water.
        if knocked.drowns && !settings.map.standable(body.position) {
            commands.entity(soldier).despawn();
            commands.spawn(Splash {
                at: body.position,
                age: 0.0,
            });
            info!(?soldier, at = ?body.position, "a soldier drowns");
        } else {
            commands.entity(soldier).remove::<Knocked>();
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use rstest::rstest;

    use super::*;

    /// 10 by 4 tiles, so x runs from -5 to 5. A ford from x = 0 to 1, deep water from 2 to 3.
    fn shore() -> TileMap {
        TileMap::parse(&".....=.~..\n".repeat(4)).unwrap()
    }

    #[rstest]
    #[case::on_open_ground(Vec2::new(-3.0, 0.0), Vec2::X, 1.5, Vec2::new(-1.5, 0.0))]
    #[case::through_the_ford(Vec2::new(-0.5, 0.0), Vec2::X, 1.5, Vec2::new(1.0, 0.0))]
    // The body would hang over the water, so the slide ends on the last ground that holds it.
    #[case::just_short_of_the_water(Vec2::new(0.5, 0.0), Vec2::X, 1.3, Vec2::new(1.7, 0.0))]
    #[case::against_the_edge_of_the_map(Vec2::new(-4.0, 0.0), Vec2::NEG_X, 1.5, Vec2::new(-4.7, 0.0))]
    #[case::nowhere(Vec2::new(-3.0, 0.0), Vec2::X, 0.0, Vec2::new(-3.0, 0.0))]
    fn a_soldier_slides_as_far_as_the_ground_holds(
        #[case] from: Vec2,
        #[case] away: Vec2,
        #[case] distance: f32,
        #[case] to: Vec2,
    ) {
        let slide = Knocked::thrown(&shore(), from, away, distance);

        assert!(slide.to.distance(to) < 0.11, "{}", slide.to);
        assert!(shore().standable(slide.to), "{}", slide.to);
        assert!(!slide.drowns);
        let seconds = from.distance(slide.to) / KNOCK_SPEED;
        assert!((slide.left - seconds).abs() < 1e-5, "{}", slide.left);
    }

    #[rstest]
    #[case::from_the_bank(Vec2::new(1.0, 0.0), 1.5)]
    // A soldier can be thrown right over a narrow stream, but not dry.
    #[case::over_the_stream_and_beyond(Vec2::new(1.0, 0.0), 4.0)]
    fn a_soldier_who_is_thrown_into_deep_water_drowns(#[case] from: Vec2, #[case] distance: f32) {
        let slide = Knocked::thrown(&shore(), from, Vec2::X, distance);

        assert!(slide.drowns);
        assert_eq!(shore().tile_at(slide.to), Some(Tile::DeepWater));
        assert!(slide.to.x < 2.2, "{}", slide.to);
    }

    #[test]
    fn a_slide_past_the_corner_of_the_water_goes_on() {
        // Water in one tile, from x = 0 to 1 and y = -0.5 to 0.5.
        let map =
            TileMap::parse("..........\n..........\n.....~....\n..........\n..........\n").unwrap();
        // Just under it, so that the body hangs over the corner on the way.
        let from = Vec2::new(-1.5, 0.65);

        let slide = Knocked::thrown(&map, from, Vec2::X, 4.0);

        assert!(!slide.drowns);
        assert!(slide.to.x > 2.4, "{}", slide.to);
    }

    #[rstest]
    #[case::part_of_the_way(Vec2::new(-3.0, 0.0), false, 0.1, Vec2::new(-2.2, 0.0), true)]
    #[case::to_the_end(Vec2::new(-3.0, 0.0), false, 0.3, Vec2::new(-1.0, 0.0), false)]
    // A push put the soldier across the water from where the slide was to end.
    #[case::not_over_the_water(Vec2::new(3.5, 0.0), false, 0.3, Vec2::new(3.5, 0.0), false)]
    #[case::into_the_water(Vec2::new(3.5, 0.0), true, 0.3, Vec2::new(1.1, 0.0), false)]
    fn a_slide_moves_the_soldier(
        #[case] from: Vec2,
        #[case] drowns: bool,
        #[case] seconds: f32,
        #[case] ends: Vec2,
        #[case] goes_on: bool,
    ) {
        let to = Vec2::new(-1.0, 0.0);
        let mut knocked = Knocked {
            to,
            left: 0.25,
            drowns,
        };
        let mut position = from;

        knocked.slide(&shore(), &mut position, seconds);

        assert!(position.distance(ends) < 0.11, "{position}");
        assert_eq!(knocked.left > 0.0, goes_on, "{}", knocked.left);
    }

    fn slide(left: f32, drowns: bool) -> Knocked {
        Knocked {
            to: Vec2::new(2.5, 1.0),
            left,
            drowns,
        }
    }

    const DRY: Vec2 = Vec2::new(0.0, 0.0);
    // Pushed along the water, so not quite where the slide was to end.
    const WET: Vec2 = Vec2::new(2.5, 0.0);

    #[rstest]
    #[case::still_on_the_way(0.1, false, DRY, true, true)]
    #[case::on_dry_ground(0.0, false, DRY, true, false)]
    #[case::in_the_water(-0.01, true, WET, false, false)]
    #[case::stopped_short_of_the_water(0.0, true, DRY, true, false)]
    #[case::not_yet_in_the_water(0.1, true, WET, true, true)]
    // A second swing at a corner can leave a body over the water, with nowhere to slide to.
    #[case::not_bound_for_the_water(0.0, false, WET, true, false)]
    fn a_slide_ends_when_its_time_is_up(
        #[case] left: f32,
        #[case] drowns: bool,
        #[case] at: Vec2,
        #[case] alive: bool,
        #[case] sliding: bool,
    ) {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.map = shore();
        let mut world = World::new();
        world.insert_resource(settings);
        let id = world.spawn((Soldier::at(at), slide(left, drowns))).id();

        world.run_system_once(land).unwrap();

        assert_eq!(world.get_entity(id).is_ok(), alive);
        assert_eq!(world.get::<Knocked>(id).is_some(), sliding);
        let splashes: Vec<Vec2> = world
            .query::<&Splash>()
            .iter(&world)
            .map(|splash| splash.at)
            .collect();
        let expected: &[Vec2] = if alive { &[] } else { &[WET] };
        assert_eq!(splashes, expected);
    }
}
