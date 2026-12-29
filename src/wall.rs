//! The shield wall: where its places are, who takes them and how it keeps its shape.

use bevy::{ecs::system::SystemParam, prelude::*};

use crate::{
    map::{BODY_RADIUS, TileMap},
    route::plan,
    settings::Settings,
    soldier::Soldier,
    spots::assign,
};

/// A soldier this close to their place stays there. Further away, they walk back.
/// A tighter value jams more, because standing soldiers must give way to one who passes.
const HOLD_SLACK: f32 = 0.2;
/// Soldiers this close are in each other's way.
const TOUCH: f32 = 2.0 * BODY_RADIUS + 0.1;
/// The least that a trade of places must save, in squared tiles.
/// Without it, a small push can start an endless loop of trades.
const TRADE_GAIN: f32 = 0.1;
/// A soldier off their place who stays within `STALL_STEP` for this long gets nowhere.
// shortcut: a soldier who rocks further than the step is not caught. In 180 random redraws with
// several walls, 8 still had a soldier walking after a minute (71 without this rule).
// Measure the walk that is left if play finds it.
const STALL_SECONDS: f32 = 10.0;
const STALL_STEP: f32 = 0.25;

/// The line that a wall stands on. It goes only as far as the soldiers reach.
#[derive(Debug, Clone, Copy)]
pub struct Front {
    start: Vec2,
    along: Vec2,
    files: u16,
    spacing: f32,
}

impl Front {
    /// The front of a wall drawn from `from` to `to`, or `None` without soldiers or a direction.
    #[must_use]
    pub fn new(from: Vec2, to: Vec2, soldiers: usize, spacing: f32) -> Option<Self> {
        let along = (to - from).try_normalize()?;
        let length = from.distance(to);
        let soldiers = u16::try_from(soldiers).unwrap_or(u16::MAX);
        // One file for each step that the line holds, but no more files than soldiers.
        let files = (1..=soldiers)
            .take_while(|&file| f32::from(file - 1) * spacing <= length)
            .last()?;
        Some(Self {
            start: from,
            along,
            files,
            spacing,
        })
    }

    #[must_use]
    pub fn start(&self) -> Vec2 {
        self.start
    }

    #[must_use]
    pub fn end(&self) -> Vec2 {
        self.start + self.along * (f32::from(self.files - 1) * self.spacing)
    }

    #[must_use]
    pub fn middle(&self) -> Vec2 {
        self.start.midpoint(self.end())
    }

    /// A line drawn from left to right faces up the screen.
    #[must_use]
    pub fn facing(&self) -> Vec2 {
        -self.along.perp()
    }

    /// Where the front soldier of a file stands. At the water's edge, that is a step off the line.
    fn front_of(&self, map: &TileMap, file: u16) -> Vec2 {
        let on_line = self.start + self.along * (f32::from(file) * self.spacing);
        let step = self.facing() * BODY_RADIUS;
        [on_line, on_line + step, on_line - step]
            .into_iter()
            .find(|&point| map.standable(point))
            .unwrap_or(on_line)
    }

    /// Up to `soldiers` places, the front rank first. No place is in deep water or behind it,
    /// or on ground that another wall holds.
    #[must_use]
    pub fn places(&self, map: &TileMap, soldiers: usize, held: &[Vec2]) -> Vec<Place> {
        // The middle files first, so that a rank that is not full stands in the middle.
        let mut files: Vec<u16> = (0..self.files).collect();
        files.sort_by_key(|&file| (2 * i32::from(file) + 1 - i32::from(self.files)).abs());
        let back = -self.facing() * self.spacing;
        // A held place can push a file one rank further back.
        let ranks = 0..=u16::try_from(soldiers + held.len()).unwrap_or(u16::MAX);
        ranks
            .flat_map(|rank| files.iter().map(move |&file| (rank, file)))
            .filter_map(|(rank, file)| {
                let front = self.front_of(map, file);
                let position = front + back * f32::from(rank);
                // A file stops at deep water, so no soldier stands on the far bank.
                (map.standable(position) && map.dry_line(front, position))
                    .then_some(Place { rank, position })
            })
            .filter(|place| {
                held.iter()
                    .all(|other| other.distance(place.position) >= 2.0 * BODY_RADIUS)
            })
            .take(soldiers)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// 0 is the front rank.
    pub rank: u16,
    pub position: Vec2,
}

/// A shield wall on the map. Its soldiers point to it.
#[derive(Component)]
pub struct Wall {
    pub front: Front,
    /// The front rank first.
    pub places: Vec<Place>,
}

/// The walls that stand now, and who is in each.
#[derive(SystemParam)]
pub struct StandingWalls<'w, 's> {
    walls: Query<'w, 's, (Entity, &'static Wall)>,
    members: Query<'w, 's, (Entity, &'static InWall)>,
}

impl StandingWalls<'_, '_> {
    /// The ground that the walls need once they close ranks without the `leaving` soldiers.
    #[must_use]
    pub fn held_without(&self, leaving: &[Entity]) -> Vec<Vec2> {
        let mut held = Vec::new();
        for (id, wall) in &self.walls {
            let mut taken: Vec<usize> = self
                .members
                .iter()
                .filter(|(soldier, member)| member.wall == id && !leaving.contains(soldier))
                .map(|(_, member)| member.place)
                .collect();
            let deepest = taken.iter().map(|&place| wall.places[place].rank).max();
            fill_gaps(&wall.places, &mut taken);
            // Each column that keeps a soldier, back to the rearmost rank that a soldier stands in now.
            // A soldier who steps up walks through that ground.
            let along = wall.front.along;
            let columns = wall.places.iter().filter(|other| {
                taken.iter().any(|&place| {
                    (other.position - wall.places[place].position)
                        .dot(along)
                        .abs()
                        < 0.1
                })
            });
            held.extend(
                columns
                    .filter(|other| Some(other.rank) <= deepest)
                    .map(|other| other.position),
            );
        }
        held
    }
}

/// The place that a soldier has in a wall.
#[derive(Component, Debug, Clone, Copy)]
pub struct InWall {
    pub wall: Entity,
    /// The index in `Wall::places`.
    pub place: usize,
    /// True once the soldier has reached the wall. From then on, they walk at the wall speed.
    pub formed: bool,
    /// Where the soldier last got somewhere, and the seconds since then.
    still_at: Vec2,
    still_for: f32,
}

impl InWall {
    #[must_use]
    pub fn new(wall: Entity, place: usize, formed: bool) -> Self {
        Self {
            wall,
            place,
            formed,
            still_at: Vec2::ZERO,
            still_for: 0.0,
        }
    }
}

/// Forms a wall on the line from `from` to `to`. A line with no dry ground changes nothing.
/// A soldier who gets no place stops and leaves their wall.
pub fn order_wall<'a>(
    commands: &mut Commands,
    settings: &Settings,
    standing: &StandingWalls,
    soldiers: impl IntoIterator<Item = (Entity, &'a mut Soldier, Option<&'a InWall>)>,
    from: Vec2,
    to: Vec2,
) {
    let soldiers: Vec<_> = soldiers.into_iter().collect();
    let Some(front) = Front::new(from, to, soldiers.len(), settings.wall.spacing) else {
        return;
    };
    let ordered: Vec<Entity> = soldiers.iter().map(|&(id, ..)| id).collect();
    let held = standing.held_without(&ordered);
    let places = front.places(&settings.map, soldiers.len(), &held);
    if places.is_empty() {
        return;
    }
    let positions: Vec<Vec2> = soldiers
        .iter()
        .map(|(_, soldier, _)| soldier.position)
        .collect();
    let spots = assign(
        &positions,
        places.iter().map(|place| place.position).collect(),
    );
    let wall = commands.spawn_empty().id();
    for ((id, soldier, old), spot) in soldiers.into_iter().zip(spots) {
        let way = spot.and_then(|spot| {
            let place = places.iter().position(|place| place.position == spot)?;
            let route = plan(&settings.map, &settings.terrain, soldier.position, spot)?;
            Some((place, route))
        });
        if let Some((place, route)) = way {
            soldier.route = route;
            let formed = old.is_some_and(|old| old.formed);
            commands.entity(id).insert(InWall::new(wall, place, formed));
        } else {
            soldier.route.clear();
            commands.entity(id).remove::<InWall>();
        }
    }
    commands.entity(wall).insert(Wall { front, places });
}

/// Soldiers from behind take the empty places. A wall with no soldiers is removed.
pub fn close_ranks(
    mut commands: Commands,
    walls: Query<(Entity, &Wall)>,
    mut members: Query<(&mut InWall, &mut Soldier)>,
) {
    for (id, wall) in &walls {
        let mut taken: Vec<usize> = members
            .iter()
            .filter(|(member, _)| member.wall == id)
            .map(|(member, _)| member.place)
            .collect();
        if taken.is_empty() {
            commands.entity(id).despawn();
            continue;
        }
        fill_gaps(&wall.places, &mut taken);
        let in_this_wall = members.iter_mut().filter(|(member, _)| member.wall == id);
        for ((mut member, mut soldier), place) in in_this_wall.zip(taken) {
            if member.place != place {
                member.place = place;
                member.still_for = 0.0;
                soldier.route.clear();
            }
        }
    }
}

/// Two soldiers of a wall who touch trade places when that shortens their walks. The one in the
/// way walks on to the far place, and the one who was blocked takes the near place.
pub fn trade_places(walls: Query<&Wall>, mut members: Query<(&mut InWall, &mut Soldier)>) {
    let mut pairs = members.iter_combinations_mut::<2>();
    while let Some([(mut first, mut one), (mut second, mut other)]) = pairs.fetch_next() {
        if first.wall != second.wall || one.position.distance(other.position) > TOUCH {
            continue;
        }
        let Ok(wall) = walls.get(first.wall) else {
            continue;
        };
        let (here, there) = (
            wall.places[first.place].position,
            wall.places[second.place].position,
        );
        let now = one.position.distance_squared(here) + other.position.distance_squared(there);
        let traded = one.position.distance_squared(there) + other.position.distance_squared(here);
        if traded + TRADE_GAIN < now {
            std::mem::swap(&mut first.place, &mut second.place);
            first.still_for = 0.0;
            second.still_for = 0.0;
            one.route.clear();
            other.route.clear();
        }
    }
}

/// Sends a soldier who was pushed off their place back to it. A soldier who gets nowhere stops,
/// until the place changes or something moves them.
pub fn hold_places(
    time: Res<Time>,
    settings: Res<Settings>,
    walls: Query<&Wall>,
    mut members: Query<(&mut InWall, &mut Soldier)>,
) {
    for (mut member, mut soldier) in &mut members {
        let Some(place) = walls
            .get(member.wall)
            .ok()
            .and_then(|wall| wall.places.get(member.place))
        else {
            continue;
        };
        let away = soldier.position.distance(place.position);
        if away <= HOLD_SLACK || soldier.position.distance(member.still_at) > STALL_STEP {
            member.still_at = soldier.position;
            member.still_for = 0.0;
        } else {
            member.still_for += time.delta_secs();
        }
        if member.still_for > STALL_SECONDS {
            soldier.route.clear();
            continue;
        }
        if !soldier.route.is_empty() {
            continue;
        }
        // Beside the place counts, because another soldier can stand on it for a while.
        if away < 2.0 * BODY_RADIUS {
            member.formed = true;
        }
        if away > HOLD_SLACK {
            soldier.route = plan(
                &settings.map,
                &settings.terrain,
                soldier.position,
                place.position,
            )
            .unwrap_or_default();
        }
    }
}

/// Moves soldiers from the rear to the empty places. `taken` holds the place of each soldier.
fn fill_gaps(places: &[Place], taken: &mut [usize]) {
    // The front rank first, so that a place which empties behind is filled in turn.
    for (gap, empty) in places.iter().enumerate() {
        if taken.contains(&gap) {
            continue;
        }
        let distance = |place: usize| places[place].position.distance_squared(empty.position);
        let nearest_behind = (0..taken.len())
            .filter(|&soldier| places[taken[soldier]].rank > empty.rank)
            .min_by(|&a, &b| distance(taken[a]).total_cmp(&distance(taken[b])));
        if let Some(soldier) = nearest_behind {
            taken[soldier] = gap;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};
    use proptest::prelude::*;
    use rstest::rstest;

    use super::*;
    use crate::{movement::MovementPlugin, soldier::spawn_warband};

    /// 10 by 10 tiles of grass, so x and y run from -5 to 5.
    fn open_ground() -> TileMap {
        TileMap::parse(&"..........\n".repeat(10)).unwrap()
    }

    fn settings(map: TileMap) -> Settings {
        let mut settings = Settings::parse(include_str!("../settings.toml")).unwrap();
        settings.wall.spacing = 1.0;
        settings.map = map;
        settings
    }

    fn assert_near(actual: Vec2, expected: Vec2) {
        assert!(actual.abs_diff_eq(expected, 1e-4), "{actual} != {expected}");
    }

    fn ranks_and_places(places: &[Place]) -> Vec<(u16, f32, f32)> {
        places
            .iter()
            .map(|place| (place.rank, place.position.x, place.position.y))
            .collect()
    }

    #[rstest]
    #[case::drawn_to_the_right_faces_up_the_screen(Vec2::X, Vec2::NEG_Y)]
    #[case::drawn_to_the_left_faces_the_player(Vec2::NEG_X, Vec2::Y)]
    #[case::drawn_down_the_screen_faces_right(Vec2::Y, Vec2::X)]
    #[case::drawn_up_the_screen_faces_left(Vec2::NEG_Y, Vec2::NEG_X)]
    fn the_drag_direction_sets_the_facing(#[case] drag: Vec2, #[case] facing: Vec2) {
        let front = Front::new(Vec2::ZERO, drag * 3.0, 4, 1.0).unwrap();

        assert_near(front.facing(), facing);
    }

    #[rstest]
    #[case::fewer_soldiers_than_the_line_holds(3, 9.0, 2.0)]
    #[case::more_soldiers_than_the_line_holds(10, 3.5, 3.0)]
    #[case::a_line_shorter_than_one_step(10, 0.5, 0.0)]
    #[case::one_soldier(1, 9.0, 0.0)]
    fn the_front_stops_where_the_soldiers_or_the_line_run_out(
        #[case] soldiers: usize,
        #[case] drawn: f32,
        #[case] length: f32,
    ) {
        let from = Vec2::new(-4.0, 0.0);

        let front = Front::new(from, from + Vec2::X * drawn, soldiers, 1.0).unwrap();

        assert_near(front.start(), from);
        assert_near(front.end(), from + Vec2::X * length);
        assert_near(front.middle(), from + Vec2::X * length / 2.0);
    }

    #[rstest]
    #[case::no_soldiers(Vec2::ZERO, Vec2::X, 0)]
    #[case::no_length(Vec2::ONE, Vec2::ONE, 5)]
    #[case::not_a_number(Vec2::ZERO, Vec2::new(f32::NAN, 0.0), 5)]
    fn there_is_no_front_without_soldiers_and_a_line(
        #[case] from: Vec2,
        #[case] to: Vec2,
        #[case] soldiers: usize,
    ) {
        assert!(Front::new(from, to, soldiers, 1.0).is_none());
    }

    #[test]
    fn a_short_line_makes_a_deep_wall_with_the_rear_rank_in_the_middle() {
        let front = Front::new(Vec2::new(-2.0, 0.0), Vec2::new(1.0, 0.0), 10, 1.0).unwrap();

        let mut places = ranks_and_places(&front.places(&open_ground(), 10, &[]));

        places.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        #[rustfmt::skip]
        assert_eq!(
            places,
            [
                (0, -2.0, 0.0), (0, -1.0, 0.0), (0, 0.0, 0.0), (0, 1.0, 0.0),
                (1, -2.0, 1.0), (1, -1.0, 1.0), (1, 0.0, 1.0), (1, 1.0, 1.0),
                (2, -1.0, 2.0), (2, 0.0, 2.0),
            ]
        );
    }

    #[test]
    fn a_line_past_the_water_puts_the_rest_further_back() {
        // Water in the two right columns, so x from 3 to 5 is wet.
        let map = TileMap::parse(&"........~~\n".repeat(10)).unwrap();
        // The files are at x = 0.9, 1.9, 2.9 (dry, but no room for a body), 3.9 and 4.9 (wet).
        let front = Front::new(Vec2::new(0.9, 0.0), Vec2::new(4.9, 0.0), 8, 1.0).unwrap();

        let places = front.places(&map, 8, &[]);

        assert_eq!(places.len(), 8);
        for place in &places {
            assert!(map.standable(place.position), "{}", place.position);
        }
        assert_eq!(places.iter().map(|place| place.rank).max(), Some(3));
    }

    #[test]
    fn a_rank_does_not_stand_on_the_far_side_of_water() {
        // A wall on the north bank that faces north, with the river behind it.
        let map = TileMap::parse(&format!(
            "{0}{0}{0}{0}{1}{0}{0}{0}{0}{0}",
            "..........\n", "~~~~~~~~~~\n"
        ))
        .unwrap();
        let front = Front::new(Vec2::new(-2.0, -2.0), Vec2::new(1.0, -2.0), 20, 1.0).unwrap();

        let places = front.places(&map, 20, &[]);

        assert_ne!(places.len(), 0);
        for place in &places {
            assert!(
                place.position.y < -1.0,
                "{} is over the river",
                place.position
            );
        }
    }

    #[rstest]
    #[case::water_just_behind("..........\n", "~~~~~~~~~~\n", -0.2, -0.5)]
    #[case::water_just_in_front("~~~~~~~~~~\n", "..........\n", 0.2, 0.5)]
    fn a_front_at_the_water_edge_steps_onto_dry_ground(
        #[case] upper: &str,
        #[case] lower: &str,
        #[case] line: f32,
        #[case] stands: f32,
    ) {
        let map = TileMap::parse(&format!("{}{}", upper.repeat(5), lower.repeat(5))).unwrap();
        let front = Front::new(Vec2::new(-2.0, line), Vec2::new(2.0, line), 5, 1.0).unwrap();

        let places = front.places(&map, 5, &[]);

        assert_eq!(places.len(), 5);
        for place in &places {
            assert_eq!(place.rank, 0);
            assert!(
                (place.position.y - stands).abs() < 1e-4,
                "{}",
                place.position
            );
        }
    }

    #[test]
    fn a_line_in_deep_water_has_no_places() {
        let map = TileMap::parse(&"~~~~~~~~~~\n".repeat(10)).unwrap();
        let front = Front::new(Vec2::new(-2.0, 0.0), Vec2::new(2.0, 0.0), 5, 1.0).unwrap();

        assert_eq!(front.places(&map, 5, &[]), []);
    }

    #[test]
    fn a_file_reaches_past_the_ground_that_another_wall_holds() {
        let front = Front::new(Vec2::ZERO, Vec2::X, 1, 1.0).unwrap();
        let held = [0.0, 1.0, 2.0].map(|y| Vec2::new(0.0, y));

        let places = front.places(&open_ground(), 1, &held);

        assert_eq!(ranks_and_places(&places), [(3, 0.0, 3.0)]);
    }

    /// Places for a wall of the given ranks and files, one tile apart.
    fn block(ranks: u16, files: u16) -> Vec<Place> {
        (0..ranks)
            .flat_map(|rank| {
                (0..files).map(move |file| Place {
                    rank,
                    position: Vec2::new(file.into(), rank.into()),
                })
            })
            .collect()
    }

    #[rstest]
    #[case::the_one_behind_steps_up((2, 2), &[1, 2, 3], &[1, 0, 3])]
    #[case::the_whole_file_steps_up((3, 1), &[1, 2], &[0, 1])]
    #[case::a_gap_in_the_rear_stays((2, 2), &[0, 1, 2], &[0, 1, 2])]
    #[case::the_one_beside_stays((1, 3), &[0, 2], &[0, 2])]
    #[case::no_gap((2, 2), &[3, 2, 1, 0], &[3, 2, 1, 0])]
    fn soldiers_behind_fill_the_gaps(
        #[case] shape: (u16, u16),
        #[case] before: &[usize],
        #[case] after: &[usize],
    ) {
        let mut taken = before.to_vec();

        fill_gaps(&block(shape.0, shape.1), &mut taken);

        assert_eq!(taken, after);
    }

    proptest! {
        #[test]
        fn after_the_gaps_fill_no_place_is_empty_in_front_of_a_soldier(
            ranks in 1..6_u16,
            files in 1..6_u16,
            keep in prop::collection::vec(any::<bool>(), 36),
        ) {
            let places = block(ranks, files);
            let mut taken: Vec<usize> = (0..places.len()).filter(|&place| keep[place]).collect();
            let count = taken.len();

            fill_gaps(&places, &mut taken);

            prop_assert_eq!(taken.len(), count);
            for (place, empty) in places.iter().enumerate() {
                if !taken.contains(&place) {
                    prop_assert!(taken.iter().all(|&held| places[held].rank <= empty.rank));
                }
            }
            let mut unique = taken.clone();
            unique.sort_unstable();
            unique.dedup();
            prop_assert_eq!(unique.len(), count);
        }
    }

    fn app(map: TileMap) -> App {
        let mut app = App::new();
        app.insert_resource(settings(map))
            .insert_resource(Time::<()>::default());
        app
    }

    fn spawn_soldiers<const N: usize>(app: &mut App, positions: [Vec2; N]) -> [Entity; N] {
        positions.map(|position| app.world_mut().spawn(Soldier::at(position)).id())
    }

    fn draw(app: &mut App, from: Vec2, to: Vec2) {
        let all = soldier_ids(app);
        draw_some(app, &all, [from.x, from.y, to.x, to.y]);
    }

    fn soldier(app: &App, id: Entity) -> &Soldier {
        app.world().get::<Soldier>(id).unwrap()
    }

    fn in_wall(app: &App, id: Entity) -> Option<InWall> {
        app.world().get::<InWall>(id).copied()
    }

    fn walls(app: &mut App) -> usize {
        app.world_mut().query::<&Wall>().iter(app.world()).count()
    }

    #[test]
    fn a_drawn_wall_sends_each_soldier_to_a_place_of_their_own() {
        let mut app = app(open_ground());
        let ids = spawn_soldiers(&mut app, [-2.0, -1.0, 0.0].map(|x| Vec2::new(x, 3.0)));

        draw(&mut app, Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0));

        let mut ends: Vec<f32> = ids
            .iter()
            .map(|&id| {
                let end = *soldier(&app, id).route.back().unwrap();
                let wall = app.world().get::<Wall>(in_wall(&app, id).unwrap().wall);
                assert_near(
                    end,
                    wall.unwrap().places[in_wall(&app, id).unwrap().place].position,
                );
                assert!(!in_wall(&app, id).unwrap().formed);
                end.x
            })
            .collect();
        ends.sort_by(f32::total_cmp);
        assert_eq!(ends, [-1.0, 0.0, 1.0]);
    }

    #[test]
    fn a_new_line_keeps_a_formed_soldier_slow_and_a_loose_one_fast() {
        let mut app = app(open_ground());
        let [formed] = spawn_soldiers(&mut app, [Vec2::new(-1.0, 3.0)]);
        draw(&mut app, Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0));
        app.world_mut().get_mut::<InWall>(formed).unwrap().formed = true;
        let [loose] = spawn_soldiers(&mut app, [Vec2::new(1.0, 3.0)]);

        draw(&mut app, Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0));

        assert!(in_wall(&app, formed).unwrap().formed);
        assert!(!in_wall(&app, loose).unwrap().formed);
    }

    #[test]
    fn a_line_in_the_water_changes_nothing() {
        let mut app = app(TileMap::parse(&"....~~~~~~\n".repeat(10)).unwrap());
        let [id] = spawn_soldiers(&mut app, [Vec2::new(-4.0, 0.0)]);
        app.world_mut()
            .get_mut::<Soldier>(id)
            .unwrap()
            .route
            .push_back(Vec2::new(-3.0, 0.0));

        draw(&mut app, Vec2::new(1.0, 0.0), Vec2::new(4.0, 0.0));

        assert_eq!(soldier(&app, id).route, [Vec2::new(-3.0, 0.0)]);
        assert_eq!(walls(&mut app), 0);
    }

    #[test]
    fn a_soldier_with_no_way_to_the_wall_stops_and_leaves_their_old_wall() {
        // A river with no crossing, and one soldier on each bank.
        let map = TileMap::parse(&format!(
            "{0}{0}{0}{0}{1}{0}{0}{0}{0}{0}",
            "..........\n", "~~~~~~~~~~\n"
        ))
        .unwrap();
        let mut app = app(map);
        let [cut_off] = spawn_soldiers(&mut app, [Vec2::new(0.0, -3.0)]);
        draw(&mut app, Vec2::new(-1.0, -3.0), Vec2::new(1.0, -3.0));
        let [near] = spawn_soldiers(&mut app, [Vec2::new(0.0, 3.0)]);

        draw(&mut app, Vec2::new(-1.0, 2.0), Vec2::new(1.0, 2.0));

        assert!(in_wall(&app, near).is_some());
        assert!(in_wall(&app, cut_off).is_none());
        assert_eq!(soldier(&app, cut_off).route.len(), 0);
    }

    /// A wall with a front and a rear place, one behind the other.
    fn two_deep(app: &mut App) -> Entity {
        let front = Front::new(Vec2::ZERO, Vec2::X, 1, 1.0).unwrap();
        let places = [0, 1].map(|rank| Place {
            rank,
            position: Vec2::new(0.0, rank.into()),
        });
        app.world_mut()
            .spawn(Wall {
                front,
                places: places.to_vec(),
            })
            .id()
    }

    fn join(app: &mut App, position: Vec2, wall: Entity, place: usize) -> Entity {
        let member = InWall::new(wall, place, false);
        app.world_mut().spawn((Soldier::at(position), member)).id()
    }

    #[test]
    fn the_rear_soldier_takes_an_empty_front_place_and_gets_no_old_route() {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let rear = join(&mut app, Vec2::new(0.0, 1.0), wall, 1);
        app.world_mut()
            .get_mut::<Soldier>(rear)
            .unwrap()
            .route
            .push_back(Vec2::ONE);
        app.world_mut().get_mut::<InWall>(rear).unwrap().still_for = 9.0;

        app.world_mut().run_system_once(close_ranks).unwrap();

        assert_eq!(in_wall(&app, rear).unwrap().place, 0);
        assert_eq!(soldier(&app, rear).route.len(), 0);
        assert_eq!(in_wall(&app, rear).unwrap().still_for.to_bits(), 0);
    }

    #[test]
    fn a_wall_goes_when_its_last_soldier_leaves() {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let other = two_deep(&mut app);
        let id = join(&mut app, Vec2::ZERO, wall, 0);
        join(&mut app, Vec2::ZERO, other, 0);
        app.world_mut().entity_mut(id).despawn();

        app.world_mut().run_system_once(close_ranks).unwrap();

        assert!(app.world().get::<Wall>(wall).is_none());
        assert!(app.world().get::<Wall>(other).is_some());
    }

    #[rstest]
    #[case::on_the_place(0.0, false, true)]
    #[case::barely_off(0.15, false, true)]
    #[case::pushed_off(0.25, true, true)]
    #[case::still_far_away(2.0, true, false)]
    fn a_soldier_off_their_place_walks_back(
        #[case] away: f32,
        #[case] walks: bool,
        #[case] formed: bool,
    ) {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let id = join(&mut app, Vec2::new(away, 0.0), wall, 0);

        app.world_mut().run_system_once(hold_places).unwrap();

        let route: Vec<Vec2> = soldier(&app, id).route.iter().copied().collect();
        assert_eq!(route, if walks { vec![Vec2::ZERO] } else { vec![] });
        assert_eq!(in_wall(&app, id).unwrap().formed, formed);
    }

    /// The demo's own map and warband, with the movement steps running.
    fn battlefield() -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, MovementPlugin))
            .insert_resource(Settings::parse(include_str!("../settings.toml")).unwrap())
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO))
            .add_systems(Startup, spawn_warband);
        app.update();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            100,
        )));
        app
    }

    fn run(app: &mut App, seconds: u16) {
        for _ in 0..u32::from(seconds) * 10 {
            app.update();
        }
    }

    /// The soldiers in a wall who are walking or are not on their place.
    fn out_of_place(app: &mut App) -> Vec<(Vec2, Vec2)> {
        let mut members = app.world_mut().query::<(&Soldier, &InWall)>();
        let world = app.world();
        members
            .iter(world)
            .filter_map(|(soldier, member)| {
                let place = world.get::<Wall>(member.wall).unwrap().places[member.place].position;
                let settled =
                    soldier.route.is_empty() && soldier.position.distance(place) <= HOLD_SLACK;
                (!settled || !member.formed).then_some((soldier.position, place))
            })
            .collect()
    }

    fn members(app: &mut App) -> usize {
        app.world_mut().query::<&InWall>().iter(app.world()).count()
    }

    #[rstest]
    #[case::wide(&[[-6.0, 6.0, 6.0, 6.0]])]
    #[case::deep(&[[-1.0, 6.0, 1.0, 6.0]])]
    #[case::moved_forward(&[[-4.0, 8.0, 4.0, 8.0], [-4.0, 5.0, 4.0, 5.0]])]
    #[case::turned_round(&[[-4.0, 8.0, 4.0, 8.0], [4.0, 8.0, -4.0, 8.0]])]
    #[case::turned_to_the_side(&[[-4.0, 8.0, 4.0, 8.0], [0.0, 4.0, 0.0, 12.0]])]
    #[case::south_of_the_crossing(&[[-3.0, 2.5, 2.0, 2.5]])]
    #[case::over_the_edges_of_the_crossing(&[[-5.0, 0.5, 4.0, 0.5]])]
    #[case::on_the_far_bank(&[[-3.0, -4.0, 2.0, -4.0]])]
    fn the_whole_warband_takes_its_places(#[case] lines: &[[f32; 4]]) {
        let mut app = battlefield();

        for &[from_x, from_y, to_x, to_y] in lines {
            draw(&mut app, Vec2::new(from_x, from_y), Vec2::new(to_x, to_y));
            run(&mut app, 60);
        }

        assert_eq!(members(&mut app), 30);
        let out = out_of_place(&mut app);
        assert!(out.is_empty(), "{} out of place: {out:?}", out.len());
        assert_eq!(walls(&mut app), 1);
    }

    /// Draws a wall with only the soldiers that `chosen` takes.
    fn draw_some(app: &mut App, chosen: &[Entity], line: [f32; 4]) {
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
                    let [from_x, from_y, to_x, to_y] = line;
                    let (from, to) = (Vec2::new(from_x, from_y), Vec2::new(to_x, to_y));
                    order_wall(&mut commands, &settings, &standing, ordered, from, to);
                },
            )
            .unwrap();
    }

    fn soldier_ids(app: &mut App) -> Vec<Entity> {
        app.world_mut()
            .query_filtered::<Entity, With<Soldier>>()
            .iter(app.world())
            .collect()
    }

    #[rstest]
    #[case::a_side_wall_from_the_end(20, [-3.0, 6.0, 3.0, 6.0], [3.0, 6.0, 3.0, 9.0])]
    #[case::the_same_line_twice(15, [-3.0, 6.0, 3.0, 6.0], [-3.0, 6.0, 3.0, 6.0])]
    #[case::end_to_end(15, [-6.0, 6.0, 0.0, 6.0], [0.0, 6.0, 6.0, 6.0])]
    #[case::a_little_ahead(15, [-3.0, 6.0, 3.0, 6.0], [-3.0, 5.7, 3.0, 5.7])]
    fn two_walls_that_share_ground_both_settle(
        #[case] first_wall: usize,
        #[case] first: [f32; 4],
        #[case] second: [f32; 4],
    ) {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..first_wall], first);
        run(&mut app, 60);

        draw_some(&mut app, &ids[first_wall..], second);
        run(&mut app, 60);

        assert_eq!(members(&mut app), 30);
        let out = out_of_place(&mut app);
        assert!(out.is_empty(), "{} out of place: {out:?}", out.len());
    }

    fn positions(app: &mut App) -> Vec<Vec2> {
        app.world_mut()
            .query::<&Soldier>()
            .iter(app.world())
            .map(|soldier| soldier.position)
            .collect()
    }

    fn walking(app: &mut App) -> usize {
        app.world_mut()
            .query::<&Soldier>()
            .iter(app.world())
            .filter(|soldier| !soldier.route.is_empty())
            .count()
    }

    // Half of a wall, picked with a box, slides along its own line.
    #[rstest]
    #[case::a_narrow_wall([-3.0, 6.0, 3.0, 6.0], [-6.0, 6.0, -1.0, 6.0])]
    #[case::by_one_tile([-4.0, 6.0, 4.0, 6.0], [-5.0, 6.0, -1.0, 6.0])]
    #[case::by_two_tiles([-5.0, 6.0, 5.0, 6.0], [-7.0, 6.0, -2.0, 6.0])]
    #[case::a_wide_wall([-6.0, 6.0, 6.0, 6.0], [-7.0, 6.0, -1.0, 6.0])]
    fn half_of_a_wall_slides_sideways_and_both_settle(
        #[case] first: [f32; 4],
        #[case] second: [f32; 4],
    ) {
        let mut app = battlefield();
        draw(
            &mut app,
            Vec2::new(first[0], first[1]),
            Vec2::new(first[2], first[3]),
        );
        run(&mut app, 60);
        // What a box around the left half takes.
        let mut left = soldier_ids(&mut app);
        left.retain(|&id| soldier(&app, id).position.x < 0.0);
        draw_some(&mut app, &left, second);
        run(&mut app, 60);

        assert_eq!(walking(&mut app), 0);
        let out = out_of_place(&mut app);
        assert!(out.is_empty(), "{} out of place: {out:?}", out.len());
    }

    #[test]
    fn a_wall_drawn_again_stands_on_the_same_line() {
        let mut app = app(open_ground());
        let [id] = spawn_soldiers(&mut app, [Vec2::new(-1.0, 3.0)]);
        draw(&mut app, Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0));

        draw(&mut app, Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0));

        assert_eq!(soldier(&app, id).route.back(), Some(&Vec2::new(-1.0, 0.0)));
    }

    fn held_without(app: &mut App, leaving: Vec<Entity>) -> Vec<Vec2> {
        app.world_mut()
            .run_system_once(move |standing: StandingWalls| standing.held_without(&leaving))
            .unwrap()
    }

    #[rstest]
    #[case::a_front_soldier_needs_no_ground_behind(Vec2::ZERO, 0, &[Vec2::ZERO])]
    #[case::a_rear_soldier_steps_up_through_it(Vec2::Y, 1, &[Vec2::ZERO, Vec2::Y])]
    fn the_ground_is_held_as_far_back_as_the_soldiers_stand(
        #[case] position: Vec2,
        #[case] place: usize,
        #[case] held: &[Vec2],
    ) {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        join(&mut app, position, wall, place);

        assert_eq!(held_without(&mut app, vec![]), held);
    }

    #[test]
    fn the_back_ranks_redrawn_where_they_stand_do_not_move_back() {
        let mut app = battlefield();
        draw(&mut app, Vec2::new(-4.0, 6.0), Vec2::new(4.0, 6.0));
        run(&mut app, 60);
        let mut back = soldier_ids(&mut app);
        back.retain(|&id| soldier(&app, id).position.y > 6.3);

        draw_some(&mut app, &back, [-4.0, 6.65, 4.0, 6.65]);
        run(&mut app, 60);

        assert_eq!(walking(&mut app), 0);
        let rearmost = back
            .iter()
            .map(|&id| soldier(&app, id).position.y)
            .fold(f32::MIN, f32::max);
        assert!(rearmost < 7.5, "{rearmost}");
    }

    #[test]
    fn the_ground_of_a_wall_is_held_as_it_will_be_after_it_closes_ranks() {
        let mut app = app(open_ground());
        // Two places in front, and one behind the second of them.
        let places = [(0, 0.0, 0.0), (0, 1.0, 0.0), (1, 1.0, 1.0)].map(|(rank, x, y)| Place {
            rank,
            position: Vec2::new(x, y),
        });
        let wall = app
            .world_mut()
            .spawn(Wall {
                front: Front::new(Vec2::ZERO, Vec2::X, 2, 1.0).unwrap(),
                places: places.to_vec(),
            })
            .id();
        join(&mut app, Vec2::ONE, wall, 2);

        // The rear soldier steps across to the first place, so only that column is held.
        assert_eq!(held_without(&mut app, vec![]), [Vec2::ZERO]);
    }

    // Some places of the second wall can only be reached through the first one.
    #[rstest]
    #[case::straight_across(15, [-3.0, 6.0, 3.0, 6.0], [0.0, 3.0, 0.0, 9.0])]
    #[case::the_front_half_redrawn_on_its_own_ground(16, [-5.0, 6.0, 5.0, 6.0], [-5.0, 6.0, 5.0, 6.0])]
    fn soldiers_who_cannot_get_through_another_wall_stop_trying(
        #[case] second_wall: usize,
        #[case] first: [f32; 4],
        #[case] second: [f32; 4],
    ) {
        let mut app = battlefield();
        draw(
            &mut app,
            Vec2::new(first[0], first[1]),
            Vec2::new(first[2], first[3]),
        );
        run(&mut app, 60);
        // The soldiers nearest the top of the map are the front of the first wall.
        let mut ids = soldier_ids(&mut app);
        ids.sort_by(|&a, &b| {
            soldier(&app, a)
                .position
                .y
                .total_cmp(&soldier(&app, b).position.y)
        });

        draw_some(&mut app, &ids[..second_wall], second);
        run(&mut app, 60);
        let before = positions(&mut app);
        run(&mut app, 5);

        assert_eq!(walking(&mut app), 0);
        assert_eq!(positions(&mut app), before);
    }

    #[rstest]
    #[case::not_for_long_enough(9.9, 0.0, true)]
    #[case::for_too_long(10.1, 0.0, false)]
    #[case::but_moved_on(10.1, 0.3, true)]
    fn a_soldier_who_gets_nowhere_stops_trying(
        #[case] seconds: f32,
        #[case] moved: f32,
        #[case] walks: bool,
    ) {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let id = join(&mut app, Vec2::new(2.0, 0.0), wall, 0);
        app.world_mut().run_system_once(hold_places).unwrap();
        app.world_mut().get_mut::<Soldier>(id).unwrap().position.x += moved;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs_f32(seconds));

        app.world_mut().run_system_once(hold_places).unwrap();

        assert_eq!(!soldier(&app, id).route.is_empty(), walks);
        // Nor is the soldier sent again in a later step.
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::ZERO);
        app.world_mut().run_system_once(hold_places).unwrap();
        assert_eq!(!soldier(&app, id).route.is_empty(), walks);
    }

    #[test]
    fn a_wall_closes_up_after_soldiers_leave_and_takes_back_a_pushed_one() {
        let mut app = battlefield();
        draw(&mut app, Vec2::new(-3.0, 6.0), Vec2::new(3.0, 6.0));
        run(&mut app, 30);
        let front: Vec<Entity> = app
            .world_mut()
            .query::<(Entity, &InWall)>()
            .iter(app.world())
            .filter(|(_, member)| member.place < 3)
            .map(|(id, _)| id)
            .collect();

        for &id in &front {
            app.world_mut().entity_mut(id).remove::<InWall>();
        }
        // Push one soldier of the wall well off their place.
        let pushed = app
            .world_mut()
            .query_filtered::<Entity, With<InWall>>()
            .iter(app.world())
            .next()
            .unwrap();
        app.world_mut().get_mut::<Soldier>(pushed).unwrap().position += Vec2::new(0.0, -2.0);
        run(&mut app, 30);

        assert_eq!(members(&mut app), 27);
        let mut taken: Vec<usize> = app
            .world_mut()
            .query::<&InWall>()
            .iter(app.world())
            .map(|member| member.place)
            .collect();
        taken.sort_unstable();
        // The three places that are free now are all in the rear rank.
        let wall = app
            .world_mut()
            .query::<&Wall>()
            .single(app.world())
            .unwrap();
        let rear = wall.places.iter().map(|place| place.rank).max().unwrap();
        for place in (0..wall.places.len()).filter(|place| !taken.contains(place)) {
            assert_eq!(wall.places[place].rank, rear, "place {place} is empty");
        }
    }

    // The first soldier heads for the front place at y = 0, the second for the rear one at y = 1.
    #[rstest]
    #[case::the_one_in_the_way_walks_on(1.5, 1.0, true, true)]
    #[case::not_in_each_others_way(2.0, 1.0, true, false)]
    #[case::a_longer_walk(0.2, 0.8, true, false)]
    #[case::too_small_a_gain(0.52, 0.48, true, false)]
    #[case::a_gain_that_counts(0.53, 0.47, true, true)]
    #[case::in_two_walls(1.5, 1.0, false, false)]
    fn soldiers_of_one_wall_trade_places_to_shorten_their_walks(
        #[case] first_y: f32,
        #[case] second_y: f32,
        #[case] same_wall: bool,
        #[case] trades: bool,
    ) {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let other = if same_wall { wall } else { two_deep(&mut app) };
        let ids = [
            join(&mut app, Vec2::new(0.0, first_y), wall, 0),
            join(&mut app, Vec2::new(0.0, second_y), other, 1),
        ];
        for id in ids {
            let mut soldier = app.world_mut().get_mut::<Soldier>(id).unwrap();
            soldier.route.push_back(Vec2::ONE);
            app.world_mut().get_mut::<InWall>(id).unwrap().still_for = 9.0;
        }

        app.world_mut().run_system_once(trade_places).unwrap();

        let places = ids.map(|id| in_wall(&app, id).unwrap().place);
        assert_eq!(places, if trades { [1, 0] } else { [0, 1] });
        let routes = ids.map(|id| soldier(&app, id).route.len());
        assert_eq!(routes, if trades { [0, 0] } else { [1, 1] });
        let waits = ids.map(|id| in_wall(&app, id).unwrap().still_for > 0.0);
        assert_eq!(waits, [!trades; 2]);
    }

    #[test]
    fn a_long_stand_on_the_place_does_not_count_against_a_soldier() {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let id = join(&mut app, Vec2::ZERO, wall, 0);
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_secs(20));
        app.world_mut().run_system_once(hold_places).unwrap();
        // Further than a soldier stands off, but less than the step that counts as moving.
        app.world_mut().get_mut::<Soldier>(id).unwrap().position.x += 0.23;
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::ZERO);

        app.world_mut().run_system_once(hold_places).unwrap();

        assert_eq!(soldier(&app, id).route, [Vec2::ZERO]);
    }

    #[test]
    fn a_soldier_who_moves_on_gets_the_whole_time_again() {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let id = join(&mut app, Vec2::new(2.0, 0.0), wall, 0);
        app.world_mut().run_system_once(hold_places).unwrap();
        for moved in [0.0, 0.3, 0.0] {
            app.world_mut().get_mut::<Soldier>(id).unwrap().position.x += moved;
            app.world_mut()
                .resource_mut::<Time>()
                .advance_by(Duration::from_secs(9));

            app.world_mut().run_system_once(hold_places).unwrap();
        }

        assert_ne!(soldier(&app, id).route.len(), 0);
    }

    #[test]
    fn a_soldier_on_the_way_is_left_to_walk() {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let id = join(&mut app, Vec2::new(3.0, 0.0), wall, 0);
        app.world_mut()
            .get_mut::<Soldier>(id)
            .unwrap()
            .route
            .push_back(Vec2::ONE);

        app.world_mut().run_system_once(hold_places).unwrap();

        assert_eq!(soldier(&app, id).route, [Vec2::ONE]);
        assert!(!in_wall(&app, id).unwrap().formed);
    }
}
