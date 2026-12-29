//! Where each soldier of a group goes.

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashSet},
};

use bevy::math::Vec2;

use crate::map::{BODY_RADIUS, Tile, TileMap};

/// The distance between two soldiers of a group at rest.
const SPACING: f32 = 0.8;
/// Keeps a moved point inside its tile, because the far edge belongs to the next tile.
const EDGE: f32 = 0.01;

/// The point itself when a soldier fits there, or else the nearest point where one does.
#[must_use]
pub fn nearest_standable(map: &TileMap, point: Vec2) -> Option<Vec2> {
    if !point.is_finite() {
        return None;
    }
    if map.standable(point) {
        return Some(point);
    }
    let room = Vec2::splat(0.5 - BODY_RADIUS - EDGE);
    map.tiles()
        .filter(|(_, tile)| *tile != Tile::DeepWater)
        .map(|(centre, _)| point.clamp(centre - room, centre + room))
        .min_by(|a, b| {
            a.distance_squared(point)
                .total_cmp(&b.distance_squared(point))
        })
}

/// Up to `count` places for soldiers around `centre`, nearest first, all on the same piece of ground.
/// No place is on the `held` ground.
#[must_use]
pub fn spots(map: &TileMap, centre: Vec2, count: usize, held: &[Vec2]) -> Vec<Vec2> {
    let Some(first) = nearest_standable(map, centre) else {
        return Vec::new();
    };
    // Places on a square grid around the first one, as whole steps of `SPACING`.
    let place = |(x, y): (i16, i16)| first + Vec2::new(f32::from(x), f32::from(y)) * SPACING;
    let mut found = Vec::new();
    let mut seen = HashSet::from([(0, 0)]);
    let mut open = BinaryHeap::from([(Reverse(0), (0_i16, 0_i16))]);
    while found.len() < count
        && let Some((_, (x, y))) = open.pop()
    {
        let spot = place((x, y));
        if held
            .iter()
            .all(|other| other.distance(spot) >= 2.0 * BODY_RADIUS)
        {
            found.push(spot);
        }
        for next in [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)] {
            // A step is shorter than a tile, so the group cannot cross water to the other bank.
            if !seen.contains(&next) && map.standable(place(next)) {
                seen.insert(next);
                let distance = i32::from(next.0).pow(2) + i32::from(next.1).pow(2);
                open.push((Reverse(distance), next));
            }
        }
    }
    found
}

/// Gives each soldier at most one spot. The result has the order of `soldiers`.
#[must_use]
pub fn assign(soldiers: &[Vec2], mut spots: Vec<Vec2>) -> Vec<Option<Vec2>> {
    let count = u16::try_from(soldiers.len()).map_or(f32::MAX, f32::from);
    let middle = soldiers.iter().sum::<Vec2>() / count;
    // The far spots fill first, so the front soldiers go deep and do not block the others.
    spots.sort_by(|a, b| {
        b.distance_squared(middle)
            .total_cmp(&a.distance_squared(middle))
    });
    let mut given = vec![None; soldiers.len()];
    for spot in spots {
        let nearest = (0..soldiers.len())
            .filter(|&soldier| given[soldier].is_none())
            .min_by(|&a, &b| {
                soldiers[a]
                    .distance_squared(spot)
                    .total_cmp(&soldiers[b].distance_squared(spot))
            });
        if let Some(soldier) = nearest {
            given[soldier] = Some(spot);
        }
    }
    given
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use rstest::rstest;

    use super::*;

    /// 7 by 5 tiles with water down the middle column, so x runs from -3.5 to 3.5.
    fn split() -> TileMap {
        TileMap::parse(&"...~...\n".repeat(5)).unwrap()
    }

    #[rstest]
    #[case::dry(Vec2::new(-2.0, 0.3), Vec2::new(-2.0, 0.3))]
    #[case::in_the_water(Vec2::new(-0.3, 0.1), Vec2::new(-0.81, 0.1))]
    #[case::at_the_water_edge(Vec2::new(0.6, 0.1), Vec2::new(0.81, 0.1))]
    #[case::off_the_map(Vec2::new(-9.0, -9.0), Vec2::new(-3.19, -2.19))]
    fn moves_a_point_to_dry_ground(#[case] point: Vec2, #[case] expected: Vec2) {
        let found = nearest_standable(&split(), point).unwrap();

        assert!(found.abs_diff_eq(expected, 1e-4), "{found}");
        assert!(split().standable(found));
    }

    #[rstest]
    #[case::only_water("~~\n", Vec2::ZERO)]
    #[case::not_a_number("..\n", Vec2::new(f32::NAN, 0.0))]
    fn has_no_dry_point_to_give(#[case] rows: &str, #[case] point: Vec2) {
        let map = TileMap::parse(rows).unwrap();

        assert_eq!(nearest_standable(&map, point), None);
        assert_eq!(spots(&map, point, 3, &[]), []);
    }

    #[test]
    fn packs_a_group_around_the_point_on_one_side_of_the_water() {
        let centre = Vec2::new(-1.0, 0.0);

        let found = spots(&split(), centre, 9, &[]);

        assert_eq!(found.len(), 9);
        assert_eq!(found[0], centre);
        for spot in &found {
            assert!(spot.x < 0.0, "{spot} is over the water");
            assert!(spot.distance(centre) < 2.0, "{spot} is far away");
        }
    }

    #[rstest]
    #[case::no_soldiers(".....\n", 0, 0)]
    #[case::one_tile(".\n", 5, 1)]
    #[case::one_narrow_path("...\n", 9, 3)]
    fn gives_no_more_spots_than_fit(
        #[case] rows: &str,
        #[case] count: usize,
        #[case] spots_found: usize,
    ) {
        let map = TileMap::parse(rows).unwrap();

        assert_eq!(spots(&map, Vec2::ZERO, count, &[]).len(), spots_found);
    }

    #[test]
    fn gives_no_spot_on_held_ground() {
        let map = TileMap::parse(&"..........\n".repeat(10)).unwrap();

        let found = spots(&map, Vec2::ZERO, 5, &[Vec2::ZERO]);

        assert_eq!(found.len(), 5);
        assert!(found.iter().all(|spot| spot.length() > 0.6), "{found:?}");
    }

    #[test]
    fn sends_the_front_soldier_to_the_far_spot() {
        let soldiers = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0)];
        let places = vec![Vec2::new(10.0, 0.0), Vec2::new(11.0, 0.0)];

        let given = assign(&soldiers, places);

        assert_eq!(
            given,
            [Some(Vec2::new(10.0, 0.0)), Some(Vec2::new(11.0, 0.0))]
        );
    }

    #[rstest]
    #[case::fewer_spots_than_soldiers(3, 1, 1)]
    #[case::more_spots_than_soldiers(1, 3, 1)]
    #[case::no_soldiers(0, 2, 0)]
    fn gives_each_spot_to_one_soldier(
        #[case] soldiers: u8,
        #[case] places: u8,
        #[case] expected: usize,
    ) {
        let soldiers: Vec<Vec2> = (0..soldiers).map(|x| Vec2::new(x.into(), 0.0)).collect();
        let places = (0..places).map(|y| Vec2::new(0.0, y.into())).collect();

        let given = assign(&soldiers, places);

        assert_eq!(given.len(), soldiers.len());
        assert_eq!(given.iter().flatten().count(), expected);
    }

    proptest! {
        #[test]
        fn every_spot_is_dry_and_apart_from_the_others(
            rows in "([....b=~]{8}\n){8}",
            x in -5.0..5.0_f32,
            y in -5.0..5.0_f32,
            count in 0..40_usize,
        ) {
            let map = TileMap::parse(&rows).unwrap();

            let found = spots(&map, Vec2::new(x, y), count, &[]);

            prop_assert!(found.len() <= count);
            for (place, spot) in found.iter().enumerate() {
                prop_assert!(map.standable(*spot), "{}", spot);
                for other in &found[place + 1..] {
                    prop_assert!(spot.distance(*other) > SPACING - 1e-4);
                }
            }
        }
    }
}
