use std::{
    cmp::Reverse,
    collections::{BinaryHeap, VecDeque},
    iter,
};

use bevy::math::{FloatOrd, Vec2};

use crate::{
    map::{Cell, TileMap, line_steps},
    settings::TerrainSettings,
};

/// How much longer a straight line can take than the path that it replaces.
const TIME_SLACK: f32 = 0.01;

/// The points that take a soldier from `from` to `to` in the least time, or `None` when there is no way.
// TODO: path soldiers round shield walls. The route sees only the ground, so a soldier heads straight
// at a wall and tries to walk through it.
#[must_use]
pub fn plan(
    map: &TileMap,
    terrain: &TerrainSettings,
    from: Vec2,
    to: Vec2,
) -> Option<VecDeque<Vec2>> {
    let start = map.cell_at(from).filter(|_| map.walkable(from))?;
    let goal = map.cell_at(to).filter(|_| map.standable(to))?;
    let centres = cheapest_cells(map, terrain, start, goal)?
        .into_iter()
        .map(|cell| map.centre(cell));
    let points: Vec<Vec2> = iter::once(from)
        .chain(centres)
        .chain(iter::once(to))
        .collect();
    Some(smooth(map, terrain, &points))
}

/// True when the straight walk is open and takes no longer than `time`.
#[must_use]
pub fn is_shortcut(
    map: &TileMap,
    terrain: &TerrainSettings,
    from: Vec2,
    to: Vec2,
    time: f32,
) -> bool {
    map.clear_line(from, to) && travel_time(map, terrain, from, to) <= time + TIME_SLACK
}

/// The tiles from `start` to `goal` that take the least time (A*).
fn cheapest_cells(
    map: &TileMap,
    terrain: &TerrainSettings,
    start: Cell,
    goal: Cell,
) -> Option<Vec<Cell>> {
    let (width, height) = map.size();
    let index = |(column, row): Cell| usize::from(row) * usize::from(width) + usize::from(column);
    let count = usize::from(width) * usize::from(height);
    let mut cost = vec![f32::INFINITY; count];
    let mut came_from = vec![None; count];
    let mut done = vec![false; count];
    cost[index(start)] = 0.0;
    let mut open = BinaryHeap::from([(Reverse(FloatOrd(0.0)), start)]);

    while let Some((_, cell)) = open.pop() {
        if cell == goal {
            let mut cells: Vec<Cell> =
                iter::successors(Some(goal), |&cell| came_from[index(cell)]).collect();
            cells.reverse();
            return Some(cells);
        }
        if std::mem::replace(&mut done[index(cell)], true) {
            continue;
        }
        for next in neighbours(map, cell) {
            let (here, there) = (map.centre(cell), map.centre(next));
            let total = cost[index(cell)] + travel_time(map, terrain, here, there);
            if total < cost[index(next)] {
                cost[index(next)] = total;
                came_from[index(next)] = Some(cell);
                // No ground is faster than grass, so the straight distance never guesses too high.
                let estimate = total + there.distance(map.centre(goal));
                open.push((Reverse(FloatOrd(estimate)), next));
            }
        }
    }
    None
}

/// The dry tiles that a soldier can step to. A diagonal step needs dry ground on both sides.
fn neighbours(map: &TileMap, (column, row): Cell) -> impl Iterator<Item = Cell> {
    let (width, height) = map.size();
    let dry = move |cell: Cell| cell.0 < width && cell.1 < height && map.walkable(map.centre(cell));
    [-1, 0, 1]
        .into_iter()
        .flat_map(|across| [-1, 0, 1].into_iter().map(move |down| (across, down)))
        .filter(|&step| step != (0, 0))
        .filter_map(move |(across, down)| {
            let next = (
                column.checked_add_signed(across)?,
                row.checked_add_signed(down)?,
            );
            (dry(next) && dry((next.0, row)) && dry((column, next.1))).then_some(next)
        })
}

/// The quickest way along `points`, in straight legs from one point to any later point in sight.
fn smooth(map: &TileMap, terrain: &TerrainSettings, points: &[Vec2]) -> VecDeque<Vec2> {
    // For each point: the least time to it, and the point that the last leg starts at.
    let mut best = vec![(f32::INFINITY, 0); points.len()];
    best[0].0 = 0.0;
    for next in 1..points.len() {
        for last in 0..next {
            // No ground is faster than grass. A leg that loses on grass needs no look at the ground.
            if best[last].0 + points[last].distance(points[next]) >= best[next].0 - TIME_SLACK {
                continue;
            }
            // The step between two neighbours is always open, also from the water edge.
            if last + 1 == next || map.clear_line(points[last], points[next]) {
                let time = best[last].0 + travel_time(map, terrain, points[last], points[next]);
                // The slack keeps the longer leg when two ways take about the same time.
                if time < best[next].0 - TIME_SLACK {
                    best[next] = (time, last);
                }
            }
        }
    }
    let mut route = VecDeque::new();
    let mut point = points.len() - 1;
    while point > 0 {
        route.push_front(points[point]);
        point = best[point].1;
    }
    route
}

/// The time to walk a straight line at a speed of one tile each second on grass.
#[must_use]
pub fn travel_time(map: &TileMap, terrain: &TerrainSettings, from: Vec2, to: Vec2) -> f32 {
    let length = from.distance(to);
    let steps = line_steps(length);
    (0..steps)
        .map(|step| {
            let middle = from.lerp(to, (f32::from(step) + 0.5) / f32::from(steps));
            length / f32::from(steps) / terrain.speed_at(map, middle)
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use rstest::rstest;

    use super::*;

    const TERRAIN: TerrainSettings = TerrainSettings {
        bog_speed: 0.4,
        crossing_speed: 0.6,
    };
    const RIVER: &str = ".......\n~~~~~=~\n.......\n";

    fn map(rows: &str) -> TileMap {
        TileMap::parse(rows).unwrap()
    }

    fn route_time(
        map: &TileMap,
        terrain: &TerrainSettings,
        from: Vec2,
        route: &VecDeque<Vec2>,
    ) -> f32 {
        iter::once(&from)
            .chain(route)
            .zip(route)
            .map(|(start, end)| travel_time(map, terrain, *start, *end))
            .sum()
    }

    /// True when every leg of the route, from the start, is a straight walk on dry ground.
    fn every_leg_is_clear(map: &TileMap, from: Vec2, route: &VecDeque<Vec2>) -> bool {
        iter::once(&from)
            .chain(route)
            .zip(route)
            .all(|(start, end)| map.clear_line(*start, *end))
    }

    #[rstest]
    #[case::across_open_ground((0, 0), (6, 4))]
    #[case::inside_one_tile((2, 2), (2, 2))]
    #[case::to_the_next_tile((2, 2), (3, 2))]
    fn walks_straight_over_open_ground(#[case] from: Cell, #[case] to: Cell) {
        let map = map(&".......\n".repeat(5));
        let (from, to) = (map.centre(from), map.centre(to) + Vec2::splat(0.1));

        let route = plan(&map, &TERRAIN, from, to).unwrap();

        assert_eq!(route, [to]);
    }

    #[test]
    fn goes_round_the_river_through_the_crossing() {
        let map = map(RIVER);
        let (from, to) = (map.centre((0, 0)), map.centre((0, 2)));

        let route = plan(&map, &TERRAIN, from, to).unwrap();

        assert!(every_leg_is_clear(&map, from, &route), "{route:?}");
        assert_eq!(route.back(), Some(&to));
        assert!(route.iter().any(|point| point.x > 1.4), "{route:?}");
    }

    #[rstest]
    #[case::other_bank("..\n~~\n..\n", (0, 0), (0, 2))]
    #[case::between_two_water_corners(".~\n~.\n", (0, 0), (1, 1))]
    fn finds_no_way_without_dry_ground(#[case] rows: &str, #[case] from: Cell, #[case] to: Cell) {
        let map = map(rows);

        assert_eq!(plan(&map, &TERRAIN, map.centre(from), map.centre(to)), None);
    }

    #[rstest]
    #[case::from_off_the_map(Vec2::new(-9.0, 0.0), Vec2::new(0.0, -1.0))]
    #[case::from_water(Vec2::new(-3.0, 0.0), Vec2::new(0.0, -1.0))]
    #[case::to_off_the_map(Vec2::new(0.0, -1.0), Vec2::new(-9.0, 0.0))]
    #[case::to_water(Vec2::new(0.0, -1.0), Vec2::new(-3.0, 0.0))]
    #[case::to_the_water_edge(Vec2::new(0.0, -1.0), Vec2::new(0.0, -0.6))]
    fn refuses_an_end_that_is_not_dry(#[case] from: Vec2, #[case] to: Vec2) {
        assert_eq!(plan(&map(RIVER), &TERRAIN, from, to), None);
    }

    #[test]
    fn does_not_start_a_route_in_water() {
        // A diagonal step from this water tile has dry ground on both sides.
        let map = map("~.\n..\n");
        let (from, to) = (map.centre((0, 0)), map.centre((1, 1)));

        assert_eq!(plan(&map, &TERRAIN, from, to), None);
    }

    #[test]
    fn leaves_the_water_edge_by_way_of_its_own_tile() {
        let map = map(RIVER);
        // Walkable, but part of the soldier hangs over the river.
        let from = Vec2::new(-1.0, -0.6);

        let route = plan(&map, &TERRAIN, from, map.centre((6, 0))).unwrap();

        assert_eq!(route.front(), Some(&map.centre((2, 0))));
    }

    #[test]
    fn walks_round_bog_when_that_is_quicker() {
        let map = map(".......\n..bbb..\n.......\n");
        let (from, to) = (map.centre((0, 1)), map.centre((6, 1)));

        let route = plan(&map, &TERRAIN, from, to).unwrap();

        // Straight through takes 10.5, and round takes less than 7.5.
        assert!(route_time(&map, &TERRAIN, from, &route) < 7.5, "{route:?}");
        assert_eq!(route.back(), Some(&to));
    }

    #[rstest]
    #[case::no_way_round("...b...\n...b...\n...b...\n", 0.4)]
    #[case::bog_that_does_not_slow(".......\n..bbb..\n.......\n", 1.0)]
    fn walks_straight_through_bog(#[case] rows: &str, #[case] bog_speed: f32) {
        let map = map(rows);
        let terrain = TerrainSettings {
            bog_speed,
            ..TERRAIN
        };
        let (from, to) = (map.centre((0, 1)), map.centre((6, 1)));

        assert_eq!(plan(&map, &terrain, from, to).unwrap(), [to]);
    }

    #[test]
    fn is_never_slower_than_an_open_straight_line() {
        let map = map(".................\n\
             .................\n\
             ......bbbbb......\n\
             .....bbbbbbb.....\n\
             ....bbbbbbbbb....\n\
             .....bbbbbbb.....\n\
             ......bbbbb......\n\
             .................\n\
             .................\n");
        let (from, to) = (Vec2::new(-2.37, 2.01), Vec2::new(-2.67, -0.55));

        let route = plan(&map, &TERRAIN, from, to).unwrap();

        let straight = travel_time(&map, &TERRAIN, from, to);
        let time = route_time(&map, &TERRAIN, from, &route);
        assert!(time <= straight + TIME_SLACK, "{time} is over {straight}");
    }

    /// Dry tiles that touch along a side, starting at `start`.
    fn joined_to(map: &TileMap, start: Cell) -> Vec<Cell> {
        let (width, height) = map.size();
        let mut found = vec![start];
        let mut next = 0;
        while let Some(&(column, row)) = found.get(next) {
            next += 1;
            for cell in [
                (column.wrapping_sub(1), row),
                (column + 1, row),
                (column, row.wrapping_sub(1)),
                (column, row + 1),
            ] {
                if cell.0 < width
                    && cell.1 < height
                    && map.walkable(map.centre(cell))
                    && !found.contains(&cell)
                {
                    found.push(cell);
                }
            }
        }
        found
    }

    proptest! {
        #[test]
        fn no_straight_walk_beats_the_part_of_the_route_that_it_replaces(
            rows in "([....bbbb=~]{12}\n){12}",
            from in any::<prop::sample::Index>(),
            to in any::<prop::sample::Index>(),
        ) {
            let map = map(&rows);
            let dry: Vec<Vec2> = map
                .tiles()
                .map(|(centre, _)| centre)
                .filter(|&centre| map.walkable(centre))
                .collect();
            prop_assume!(!dry.is_empty());
            let (from, to) = (dry[from.index(dry.len())], dry[to.index(dry.len())]);
            let Some(route) = plan(&map, &TERRAIN, from, to) else {
                return Ok(());
            };
            let points: Vec<Vec2> = iter::once(from).chain(route).collect();

            for (start, first) in points.iter().enumerate() {
                let mut along = 0.0;
                let mut legs = 0.0;
                for pair in points[start..].windows(2) {
                    along += travel_time(&map, &TERRAIN, pair[0], pair[1]);
                    legs += 1.0;
                    if map.clear_line(*first, pair[1]) {
                        let direct = travel_time(&map, &TERRAIN, *first, pair[1]);
                        prop_assert!(
                            direct >= along - legs * TIME_SLACK - 1e-3,
                            "{} to {} takes {}, not {}",
                            first,
                            pair[1],
                            direct,
                            along
                        );
                    }
                }
            }
        }

        #[test]
        fn a_route_exists_exactly_when_the_ground_joins_and_stays_dry(
            rows in "([.....bb=~~~]{7}\n){7}",
            from in any::<prop::sample::Index>(),
            to in any::<prop::sample::Index>(),
            offset in (-0.2..0.2_f32, -0.2..0.2_f32),
        ) {
            let map = map(&rows);
            let dry: Vec<Cell> = (0..7_u16)
                .flat_map(|row| (0..7_u16).map(move |column| (column, row)))
                .filter(|&cell| map.walkable(map.centre(cell)))
                .collect();
            prop_assume!(!dry.is_empty());
            let (start, goal) = (dry[from.index(dry.len())], dry[to.index(dry.len())]);
            let offset = Vec2::new(offset.0, offset.1);
            let (from, to) = (map.centre(start) + offset, map.centre(goal) - offset);
            prop_assume!(map.standable(from) && map.standable(to));

            let route = plan(&map, &TERRAIN, from, to);

            prop_assert_eq!(route.is_some(), joined_to(&map, start).contains(&goal));
            if let Some(route) = route {
                prop_assert!(every_leg_is_clear(&map, from, &route), "{:?}", route);
                prop_assert_eq!(route.back(), Some(&to));
            }
        }
    }
}
