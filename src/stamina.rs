//! Stamina: what uses it, what gives it back and when a soldier is tired.

use bevy::prelude::*;

use crate::{
    battle::in_reach,
    giant::Giant,
    map::Tile,
    settings::{Settings, StaminaSettings},
    soldier::Soldier,
};

/// The stamina of a soldier.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct Stamina {
    /// The part of the whole that is used up, 0 to 1.
    pub spent: f32,
    /// True from when little is left until much is back. A tired soldier is exhausted.
    pub tired: bool,
}

impl Stamina {
    /// Uses `part` of the whole, or gives it back when `part` is negative.
    pub fn spend(&mut self, part: f32, marks: &StaminaSettings) {
        self.spent = (self.spent + part).clamp(0.0, 1.0);
        let left = 1.0 - self.spent;
        if left < marks.tired_below {
            self.tired = true;
        } else if left >= marks.fit_above {
            self.tired = false;
        }
    }
}

/// Walking in bog or the crossing uses stamina. A soldier out of the fight and on firm ground gets
/// it back.
pub fn tire(
    time: Res<Time>,
    settings: Res<Settings>,
    giants: Query<&Giant>,
    mut soldiers: Query<(&Soldier, &mut Stamina)>,
) {
    let marks = &settings.stamina;
    for (soldier, mut stamina) in &mut soldiers {
        let at = soldier.position;
        let wades = matches!(settings.map.tile_at(at), Some(Tile::Bog | Tile::Ford));
        let per_second = if wades && !soldier.route.is_empty() {
            marks.wade_cost
        } else if wades || giants.iter().any(|giant| in_reach(at, giant.position)) {
            0.0
        } else {
            -marks.rest
        };
        stamina.spend(per_second * time.delta_secs(), marks);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::ecs::system::RunSystemOnce;
    use rstest::rstest;

    use super::*;
    use crate::{battle::SOLDIER_REACH, map::TileMap};

    /// Tiles of grass, bog and the crossing, side by side, from x = -3 to 3.
    const GROUND: &str = "..bb==\n..bb==\n";
    const GRASS: Vec2 = Vec2::new(-2.0, 0.0);
    const BOG: Vec2 = Vec2::new(0.0, 0.0);
    const CROSSING: Vec2 = Vec2::new(2.0, 0.0);

    fn settings() -> Settings {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.stamina.wade_cost = 0.1;
        settings.stamina.rest = 0.2;
        settings.stamina.tired_below = 0.3;
        settings.stamina.fit_above = 0.7;
        settings.map = TileMap::parse(GROUND).unwrap();
        settings
    }

    /// The stamina that is left after one second, from half.
    fn after_a_second(position: Vec2, walks: bool, giant: Option<Vec2>) -> f32 {
        let mut world = World::new();
        world.insert_resource(settings());
        let mut time = Time::<()>::default();
        time.advance_by(Duration::from_secs(1));
        world.insert_resource(time);
        let mut soldier = Soldier::at(position);
        if walks {
            soldier.route.push_back(position);
        }
        let half = Stamina {
            spent: 0.5,
            tired: false,
        };
        let id = world.spawn((soldier, half)).id();
        if let Some(at) = giant {
            world.spawn(Giant::at(at));
        }

        world.run_system_once(tire).unwrap();

        1.0 - world.get::<Stamina>(id).unwrap().spent
    }

    #[rstest]
    #[case::rests_on_grass(GRASS, false, None, 0.7)]
    #[case::rests_as_they_walk_on_grass(GRASS, true, None, 0.7)]
    #[case::wades_through_bog(BOG, true, None, 0.4)]
    #[case::wades_through_the_crossing(CROSSING, true, None, 0.4)]
    #[case::stands_in_bog(BOG, false, None, 0.5)]
    #[case::stands_in_the_crossing(CROSSING, false, None, 0.5)]
    #[case::in_the_fight(GRASS, false, Some(SOLDIER_REACH - 0.01), 0.5)]
    #[case::a_giant_just_out_of_reach(GRASS, false, Some(SOLDIER_REACH + 0.01), 0.7)]
    fn stamina_goes_and_comes(
        #[case] position: Vec2,
        #[case] walks: bool,
        #[case] giant: Option<f32>,
        #[case] left: f32,
    ) {
        let giant = giant.map(|distance| position + Vec2::Y * distance);

        let after = after_a_second(position, walks, giant);

        assert!((after - left).abs() < 1e-5, "{after}");
    }

    /// Spends each part in turn and gives whether the soldier is tired after it.
    fn tired_after(parts: &[f32]) -> Vec<bool> {
        let marks = settings().stamina;
        let mut stamina = Stamina::default();
        parts
            .iter()
            .map(|&part| {
                stamina.spend(part, &marks);
                stamina.tired
            })
            .collect()
    }

    #[rstest]
    #[case::not_until_little_is_left(&[0.69], &[false])]
    #[case::with_little_left(&[0.71], &[true])]
    #[case::still_when_some_is_back(&[0.8, -0.3], &[true, true])]
    #[case::fit_when_much_is_back(&[0.8, -0.61], &[true, false])]
    // Fit again, then down to a part that did not tire them on the way back.
    #[case::fit_until_little_is_left_again(&[0.8, -0.8, 0.5], &[true, false, false])]
    fn a_soldier_is_tired_between_the_two_marks(#[case] parts: &[f32], #[case] tired: &[bool]) {
        assert_eq!(tired_after(parts), tired);
    }

    #[rstest]
    #[case::no_less_than_nothing(5.0, 1.0)]
    #[case::no_more_than_all(-5.0, 0.0)]
    fn stamina_stays_between_nothing_and_all(#[case] part: f32, #[case] spent: f32) {
        let mut stamina = Stamina::default();

        stamina.spend(part, &settings().stamina);

        assert!((stamina.spent - spent).abs() < f32::EPSILON);
    }
}
