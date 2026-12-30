//! The shield wall: where its places are, who takes them and how it keeps its shape.

use bevy::{ecs::system::SystemParam, prelude::*};

use crate::{
    attack::{Attacking, Following},
    map::{BODY_RADIUS, TileMap},
    route::plan,
    settings::Settings,
    soldier::{Soldier, order_move},
    spots::{assign, spots},
};

/// The fewest soldiers that make a wall.
pub const MIN_WALL: usize = 2;
/// A soldier this close to their place stays there. Further away, they walk back.
/// A tighter value jams more, because standing soldiers must give way to one who passes.
pub(crate) const HOLD_SLACK: f32 = 0.2;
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

    /// A front of the same width with its middle at `middle`, facing `facing`, a unit vector.
    #[must_use]
    pub fn turned_to(&self, middle: Vec2, facing: Vec2) -> Self {
        let along = facing.perp();
        let half = f32::from(self.files - 1) * self.spacing / 2.0;
        Self {
            start: middle - along * half,
            along,
            ..*self
        }
    }

    /// The fronts as one line with its middle at `centre`, facing `facing`, a unit vector. They
    /// stand side by side in the given order, from the start of the line.
    #[must_use]
    pub fn in_line(fronts: &[Front], centre: Vec2, facing: Vec2) -> Vec<Front> {
        let along = facing.perp();
        // Each front takes its own width, and one gap to the next one.
        let width = |front: &Front| f32::from(front.files) * front.spacing;
        let mut taken = -fronts.iter().map(width).sum::<f32>() / 2.0;
        fronts
            .iter()
            .map(|front| {
                let middle = centre + along * (taken + width(front) / 2.0);
                taken += width(front);
                front.turned_to(middle, facing)
            })
            .collect()
    }

    /// The middle of fronts that stand in one line. A wide front counts for more, so that the fronts
    /// of `in_line` give back its `centre`.
    #[must_use]
    pub fn centre_of(fronts: &[Front]) -> Vec2 {
        let files: f32 = fronts.iter().map(|front| f32::from(front.files)).sum();
        fronts
            .iter()
            .map(|front| front.middle() * f32::from(front.files))
            .sum::<Vec2>()
            / files
    }

    /// The same front, `offset` away.
    #[must_use]
    pub fn moved_by(&self, offset: Vec2) -> Self {
        Self {
            start: self.start + offset,
            ..*self
        }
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
                (map.standable(position) && map.dry_line(front, position)).then_some(Place {
                    rank,
                    file,
                    position,
                })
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
    /// 0 is the end where the line was started.
    pub file: u16,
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
    /// The walls whose soldiers are all among `chosen`.
    #[must_use]
    pub fn whole_walls(&self, chosen: &[Entity]) -> Vec<(Entity, &Wall)> {
        self.walls
            .iter()
            .filter(|&(id, _)| {
                let mut members = self
                    .members
                    .iter()
                    .filter(|(_, member)| member.wall == id)
                    .peekable();
                members.peek().is_some() && members.all(|(soldier, _)| chosen.contains(&soldier))
            })
            .collect()
    }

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
            // Too few to stay a wall, so whoever is left holds no more ground than a loose soldier.
            if taken.len() < MIN_WALL {
                continue;
            }
            let deepest = taken.iter().map(|&place| wall.places[place].rank).max();
            fill_gaps(&wall.places, wall.front.files, &[], &mut taken);
            // Each column that keeps a soldier, back to the rearmost rank that a soldier stands in now.
            // A soldier who steps up walks through that ground.
            let columns = wall.places.iter().filter(|other| {
                taken
                    .iter()
                    .any(|&place| wall.places[place].file == other.file)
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
    /// The seconds that are left of a change of places with a comrade, 0 without one.
    pub changing: f32,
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
            changing: 0.0,
            still_at: Vec2::ZERO,
            still_for: 0.0,
        }
    }

    /// Gives the soldier the place of a comrade, with `seconds` to get there.
    pub(crate) fn change_to(&mut self, place: usize, seconds: f32) {
        self.place = place;
        self.changing = seconds;
        self.still_for = 0.0;
    }
}

/// The spot of a loose soldier who was sent behind walls on the move. Until the walls have arrived,
/// the soldier walks at their pace. The walls can still push them on, so they then walk back.
#[derive(Component)]
pub struct Post(pub Vec2);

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
    if places.len() < MIN_WALL {
        return;
    }
    let positions: Vec<Vec2> = soldiers
        .iter()
        .map(|(_, soldier, _)| soldier.position)
        .collect();
    let wall = commands.spawn_empty().id();
    let soldiers = soldiers
        .into_iter()
        .map(|(id, soldier, old)| (id, soldier, old.is_some_and(|old| old.formed)));
    take_places(commands, settings, (wall, &places), &positions, soldiers);
    commands.entity(wall).insert(Wall { front, places });
}

/// Gives each soldier the place of `wall` nearest to where `from` has them, and a route to it.
/// A soldier who gets no place stops and leaves their wall. The `bool` is `InWall::formed`.
pub(crate) fn take_places<'a>(
    commands: &mut Commands,
    settings: &Settings,
    (wall, places): (Entity, &[Place]),
    from: &[Vec2],
    soldiers: impl IntoIterator<Item = (Entity, &'a mut Soldier, bool)>,
) {
    let spots = assign(from, places.iter().map(|place| place.position).collect());
    for ((id, soldier, formed), spot) in soldiers.into_iter().zip(spots) {
        let way = spot.and_then(|spot| {
            let place = places.iter().position(|place| place.position == spot)?;
            let route = plan(&settings.map, &settings.terrain, soldier.position, spot)?;
            Some((place, route))
        });
        let mut entity = commands.entity(id);
        entity.remove::<(Post, Attacking)>();
        if let Some((place, route)) = way {
            soldier.route = route;
            entity.insert(InWall::new(wall, place, formed));
        } else {
            soldier.route.clear();
            entity.remove::<InWall>();
        }
    }
}

/// Sends the chosen soldiers to `target`. A wall with all of its soldiers chosen moves as one: the
/// middle of its front goes there, with the same width and facing. Where there is little room it
/// squeezes in, with rows behind for the rest. The other chosen soldiers leave their walls. They walk
/// there, or behind the walls that move.
pub fn order_to_point<'a>(
    commands: &mut Commands,
    settings: &Settings,
    standing: &StandingWalls,
    soldiers: impl IntoIterator<Item = (Entity, &'a mut Soldier, Option<&'a InWall>)>,
    target: Vec2,
) {
    let chosen: Vec<_> = soldiers.into_iter().collect();
    let ids: Vec<Entity> = chosen.iter().map(|&(id, ..)| id).collect();
    let whole = standing.whole_walls(&ids);
    for &(wall, _) in &whole {
        commands.entity(wall).remove::<Following>();
    }
    let mut held = standing.held_without(&ids);
    // The soldiers of each whole wall, and the others.
    let mut groups: Vec<Vec<(Entity, &mut Soldier, InWall)>> =
        whole.iter().map(|_| Vec::new()).collect();
    let mut free = Vec::new();
    for (id, soldier, member) in chosen {
        let whole_wall = member.and_then(|member| {
            let group = whole.iter().position(|&(wall, _)| wall == member.wall)?;
            Some((group, *member))
        });
        if let Some((group, member)) = whole_wall {
            groups[group].push((id, soldier, member));
        } else {
            commands.entity(id).remove::<(InWall, Post, Attacking)>();
            free.push((id, soldier));
        }
    }

    let count = u16::try_from(whole.len()).map_or(f32::MAX, f32::from);
    let middles = whole.iter().map(|(_, wall)| wall.front.middle());
    let offset = target - middles.sum::<Vec2>() / count;
    let counts: Vec<usize> = groups.iter().map(Vec::len).collect();
    let moves = plan_moves(&settings.map, &whole, &counts, offset, &held);
    // The way the moving walls face, and the ground that they will stand on.
    let behind = moves.as_ref().zip(whole.first()).map(|(moves, (_, wall))| {
        let places = moves.iter().flat_map(|(_, places)| places);
        let ground: Vec<Vec2> = places.map(|place| place.position).collect();
        (wall.front.facing(), ground)
    });
    if let Some(moves) = moves {
        for ((&(id, wall), members), (front, places)) in whole.iter().zip(groups).zip(moves) {
            // Where their own places would go. Each takes the new place nearest to that.
            let from: Vec<Vec2> = members
                .iter()
                .map(|(.., member)| wall.places[member.place].position + offset)
                .collect();
            let members = members
                .into_iter()
                .map(|(id, soldier, member)| (id, soldier, member.formed));
            take_places(commands, settings, (id, &places), &from, members);
            held.extend(places.iter().map(|place| place.position));
            commands.entity(id).insert(Wall { front, places });
        }
    } else {
        let stays = whole.iter().flat_map(|(_, wall)| &wall.places);
        held.extend(stays.map(|place| place.position));
    }

    send_loose(commands, settings, free, target, &held, behind);
}

/// Each wall moved by `offset` and laid out there as if drawn, for its number of `soldiers`. All of
/// them go, or none, when one has no room for all.
fn plan_moves(
    map: &TileMap,
    walls: &[(Entity, &Wall)],
    soldiers: &[usize],
    offset: Vec2,
    held: &[Vec2],
) -> Option<Vec<(Front, Vec<Place>)>> {
    let mut held = held.to_vec();
    walls
        .iter()
        .zip(soldiers)
        .map(|(&(_, wall), &soldiers)| {
            let front = wall.front.moved_by(offset);
            let places = front.places(map, soldiers, &held);
            held.extend(places.iter().map(|place| place.position));
            (places.len() == soldiers).then_some((front, places))
        })
        .collect()
}

/// Sends the soldiers who are in no wall to `target`, off the `held` ground. `behind` is the way that
/// moving walls face and the ground they go to. The soldiers then stay behind the rearmost of it, so
/// that none is in front of the shields, or behind the front rank when there is no room further back.
fn send_loose(
    commands: &mut Commands,
    settings: &Settings,
    mut soldiers: Vec<(Entity, &mut Soldier)>,
    target: Vec2,
    held: &[Vec2],
    behind: Option<(Vec2, Vec<Vec2>)>,
) {
    let off_walls = |spot: Vec2| {
        held.iter()
            .all(|other| other.distance(spot) >= 2.0 * BODY_RADIUS)
    };
    // How far along their facing the walls let a loose soldier stand.
    let limit = behind.map(|(facing, ground)| {
        let depths = ground.iter().map(|place| place.dot(facing));
        let rear = depths.clone().fold(f32::MAX, f32::min);
        let front = depths.fold(f32::MIN, f32::max);
        let room = spots(&settings.map, target, soldiers.len(), |spot| {
            spot.dot(facing) <= rear && off_walls(spot)
        });
        let short = room.len() < soldiers.len();
        (facing, if short { front } else { rear })
    });
    let free = soldiers.iter_mut().map(|(_, soldier)| &mut **soldier);
    order_move(&settings.map, &settings.terrain, free, target, |spot| {
        limit.is_none_or(|(facing, limit)| spot.dot(facing) <= limit) && off_walls(spot)
    });
    if limit.is_some() {
        for (id, soldier) in soldiers {
            if let Some(&spot) = soldier.route.back() {
                commands.entity(id).insert(Post(spot));
            }
        }
    }
}

/// Once no soldier of a wall is walking, sends the loose soldiers back to their posts.
// shortcut: one try, so soldiers who are still walking can push one back in front of the wall
// afterwards, in a few moves in a hundred. Trying until they arrive left some still walking 90 s
// later.
pub fn return_to_posts(
    mut commands: Commands,
    settings: Res<Settings>,
    walled: Query<&Soldier, With<InWall>>,
    mut loose: Query<(Entity, &Post, &mut Soldier), Without<InWall>>,
) {
    if walled.iter().any(|soldier| !soldier.route.is_empty()) {
        return;
    }
    for (id, &Post(spot), mut soldier) in &mut loose {
        if soldier.position.distance(spot) > HOLD_SLACK {
            soldier.route =
                plan(&settings.map, &settings.terrain, soldier.position, spot).unwrap_or_default();
        }
        commands.entity(id).remove::<Post>();
    }
}

/// Soldiers from behind take the empty places. A place that a loose soldier stands on is not empty,
/// because whoever took it would shove them away. A wall with fewer than `MIN_WALL` soldiers is removed,
/// and whoever is left in it is a loose soldier again.
pub fn close_ranks(
    mut commands: Commands,
    walls: Query<(Entity, &Wall)>,
    mut members: Query<(Entity, &mut InWall, &mut Soldier)>,
    loose: Query<&Soldier, Without<InWall>>,
) {
    let standing: Vec<Vec2> = loose
        .iter()
        .filter(|soldier| soldier.route.is_empty())
        .map(|soldier| soldier.position)
        .collect();
    for (id, wall) in &walls {
        let mut taken: Vec<usize> = members
            .iter()
            .filter(|(_, member, _)| member.wall == id)
            .map(|(_, member, _)| member.place)
            .collect();
        if taken.len() < MIN_WALL {
            for (soldier, ..) in members.iter().filter(|(_, member, _)| member.wall == id) {
                commands.entity(soldier).remove::<InWall>();
            }
            commands.entity(id).despawn();
            continue;
        }
        let blocked: Vec<usize> = (0..wall.places.len())
            .filter(|&place| {
                let at = wall.places[place].position;
                standing
                    .iter()
                    .any(|other| other.distance(at) < 2.0 * BODY_RADIUS)
            })
            .collect();
        fill_gaps(&wall.places, wall.front.files, &blocked, &mut taken);
        let in_this_wall = members
            .iter_mut()
            .filter(|(_, member, _)| member.wall == id);
        for ((_, mut member, mut soldier), place) in in_this_wall.zip(taken) {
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
        // A trade would undo a change of places that is half done.
        let changing = first.changing > 0.0 || second.changing > 0.0;
        if changing || first.wall != second.wall || one.position.distance(other.position) > TOUCH {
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

/// True when a soldier is on their place, or beside it: another soldier can stand on it for a while.
#[must_use]
pub fn on_place(soldier: Vec2, place: Vec2) -> bool {
    soldier.distance(place) < 2.0 * BODY_RADIUS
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
        if on_place(soldier.position, place.position) {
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

/// Moves soldiers forward to the empty places, and draws the rearmost rank together in the middle.
/// `taken` holds the place of each soldier. `files` is the width of the wall.
fn fill_gaps(places: &[Place], files: u16, blocked: &[usize], taken: &mut [usize]) {
    // The front rank first, so that a place which empties behind is filled in turn.
    for (gap, empty) in places.iter().enumerate() {
        if taken.contains(&gap) || blocked.contains(&gap) {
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
    centre_last_rank(places, files, blocked, taken);
}

/// Puts the soldiers of the rearmost rank side by side, as near the middle as they can be.
/// Of two places that are as near, it takes the one with the shorter walk. The order stays.
fn centre_last_rank(places: &[Place], files: u16, blocked: &[usize], taken: &mut [usize]) {
    let Some(rank) = taken.iter().map(|&place| places[place].rank).max() else {
        return;
    };
    let file = |place: usize| places[place].file;
    let mut soldiers: Vec<usize> = (0..taken.len())
        .filter(|&soldier| places[taken[soldier]].rank == rank)
        .collect();
    soldiers.sort_by_key(|&soldier| file(taken[soldier]));
    let mut free: Vec<usize> = (0..places.len())
        .filter(|&place| places[place].rank == rank)
        .filter(|place| taken.contains(place) || !blocked.contains(place))
        .collect();
    free.sort_by_key(|&place| file(place));
    // A walk along the row that goes through a loose soldier would shove them.
    let passes = |soldier: usize, place: usize| {
        let (from, to) = (file(taken[soldier]), file(place));
        blocked.iter().any(|&other| {
            places[other].rank == rank && from.min(to) < file(other) && file(other) < from.max(to)
        })
    };
    let runs = free.windows(soldiers.len()).filter(|run| {
        !soldiers
            .iter()
            .zip(*run)
            .any(|(&soldier, &place)| passes(soldier, place))
    });
    let nearest_the_middle = runs.min_by_key(|run| {
        let ends = i32::from(file(run[0])) + i32::from(file(run[run.len() - 1]));
        let walk: u32 = soldiers
            .iter()
            .zip(*run)
            .map(|(&soldier, &place)| u32::from(file(taken[soldier]).abs_diff(file(place))))
            .sum();
        ((ends - i32::from(files - 1)).abs(), walk)
    });
    if let Some(run) = nearest_the_middle {
        for (&soldier, &place) in soldiers.iter().zip(run) {
            taken[soldier] = place;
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
    use crate::{
        movement::MovementPlugin,
        soldier::{Selected, spawn_warband},
    };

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

    #[rstest]
    #[case::up_the_screen(Vec2::NEG_Y)]
    #[case::down_the_screen(Vec2::Y)]
    #[case::to_the_right(Vec2::X)]
    #[case::at_a_slant(Vec2::new(-0.6, 0.8))]
    fn a_turned_front_keeps_its_width(#[case] facing: Vec2) {
        let front = Front::new(Vec2::ZERO, Vec2::X * 3.0, 4, 1.0).unwrap();

        let turned = front.turned_to(Vec2::new(2.0, 1.0), facing);

        assert_near(turned.facing(), facing);
        assert_near(turned.middle(), Vec2::new(2.0, 1.0));
        assert!((turned.start().distance(turned.end()) - 3.0).abs() < 1e-4);
    }

    #[test]
    fn fronts_in_one_line_stand_side_by_side_around_its_centre() {
        // Three files and five files, one tile apart.
        let narrow = Front::new(Vec2::ZERO, Vec2::X * 2.0, 3, 1.0).unwrap();
        let wide = Front::new(Vec2::ZERO, Vec2::X * 4.0, 5, 1.0).unwrap();
        let centre = Vec2::new(2.0, 1.0);

        // Facing up the screen, so the line runs to the right.
        let line = Front::in_line(&[narrow, wide], centre, Vec2::NEG_Y);

        let ends: Vec<(Vec2, Vec2)> = line.iter().map(|f| (f.start(), f.end())).collect();
        assert_near(ends[0].0, Vec2::new(-1.5, 1.0));
        assert_near(ends[0].1, Vec2::new(0.5, 1.0));
        assert_near(ends[1].0, Vec2::new(1.5, 1.0));
        assert_near(ends[1].1, Vec2::new(5.5, 1.0));
        assert_near(Front::centre_of(&line), centre);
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

    // A soldier can stand a little off their place, having given up on it, when they change places.
    #[test]
    fn a_soldier_who_had_given_up_walks_to_the_place_that_they_change_to() {
        let mut world = World::new();
        world.insert_resource(settings(open_ground()));
        world.init_resource::<Time>();
        let front = Front::new(Vec2::ZERO, Vec2::X, 2, 1.0).unwrap();
        let places = front.places(&open_ground(), 2, &[]);
        let to = places[1].position;
        let wall = world.spawn(Wall { front, places }).id();
        let at = Vec2::new(0.0, 0.3);
        let mut member = InWall::new(wall, 0, true);
        member.still_at = at;
        member.still_for = STALL_SECONDS + 1.0;
        let soldier = world.spawn((Soldier::at(at), member)).id();

        world.get_mut::<InWall>(soldier).unwrap().change_to(1, 1.0);
        world.run_system_once(hold_places).unwrap();

        let route = &world.get::<Soldier>(soldier).unwrap().route;
        assert_eq!(route.back(), Some(&to));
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

    /// The places of a wall with this many files and soldiers, one tile apart.
    fn block(files: u16, soldiers: usize) -> Vec<Place> {
        let map = TileMap::parse(&format!("{}\n", ".".repeat(60)).repeat(60)).unwrap();
        let half = f32::from(files - 1) / 2.0;
        // A line of no length has no direction, so one file gets a short one.
        let from = Vec2::new(-half, -28.0);
        let to = Vec2::new(half.max(0.5 - half), -28.0);
        Front::new(from, to, soldiers, 1.0)
            .unwrap()
            .places(&map, soldiers, &[])
    }

    /// A wall is never wider than it has soldiers.
    fn width(files: u16, soldiers: usize) -> u16 {
        files.min(u16::try_from(soldiers).unwrap())
    }

    /// The (rank, file) of each soldier after the wall closes ranks without those in `leaving`.
    fn closed(files: u16, soldiers: usize, leaving: &[(u16, u16)]) -> Vec<(u16, u16)> {
        let places = block(files, soldiers);
        let mut taken: Vec<usize> = (0..places.len())
            .filter(|&place| !leaving.contains(&(places[place].rank, places[place].file)))
            .collect();
        fill_gaps(&places, width(files, soldiers), &[], &mut taken);
        let mut stand: Vec<(u16, u16)> = taken
            .iter()
            .map(|&place| (places[place].rank, places[place].file))
            .collect();
        stand.sort_unstable();
        stand
    }

    /// Five soldiers in front, and these files behind them.
    fn five_and(rear: &[u16]) -> Vec<(u16, u16)> {
        (0..5)
            .map(|file| (0, file))
            .chain(rear.iter().map(|&file| (1, file)))
            .collect()
    }

    #[rstest]
    #[case::no_one_leaves(8, &[], five_and(&[1, 2, 3]))]
    #[case::an_end_of_the_front(8, &[(0, 0)], five_and(&[2, 3]))]
    #[case::the_middle_of_the_front(8, &[(0, 2)], five_and(&[1, 2]))]
    #[case::an_end_of_the_back(8, &[(1, 1)], five_and(&[2, 3]))]
    #[case::the_middle_of_the_back(10, &[(1, 2)], five_and(&[0, 1, 2, 3]))]
    #[case::a_whole_side(10, &[(0, 0), (0, 1), (1, 0), (1, 1)], five_and(&[2]))]
    #[case::an_end_of_a_single_rank(5, &[(0, 0)], vec![(0, 1), (0, 2), (0, 3), (0, 4)])]
    #[case::the_middle_of_a_single_rank(5, &[(0, 2)], vec![(0, 0), (0, 1), (0, 2), (0, 3)])]
    fn the_back_rank_stays_together_in_the_middle(
        #[case] soldiers: usize,
        #[case] leaving: &[(u16, u16)],
        #[case] stand: Vec<(u16, u16)>,
    ) {
        assert_eq!(closed(5, soldiers, leaving), stand);
    }

    proptest! {
        #[test]
        fn closed_ranks_are_full_but_for_a_block_in_the_middle_of_the_last(
            files in 1..7_u16,
            soldiers in 1..25_usize,
            keep in prop::collection::vec(any::<bool>(), 25),
        ) {
            let places = block(files, soldiers);
            let mut taken: Vec<usize> = (0..places.len()).filter(|&place| keep[place]).collect();
            prop_assume!(!taken.is_empty());
            let count = taken.len();
            let files = width(files, soldiers);

            fill_gaps(&places, files, &[], &mut taken);

            let last = taken.iter().map(|&place| places[place].rank).max().unwrap();
            let mut in_last: Vec<u16> = taken
                .iter()
                .filter(|&&place| places[place].rank == last)
                .map(|&place| places[place].file)
                .collect();
            in_last.sort_unstable();
            let (low, high) = (in_last[0], in_last[in_last.len() - 1]);
            prop_assert_eq!(usize::from(high - low) + 1, in_last.len(), "{:?}", in_last);
            prop_assert!((i32::from(low + high) - i32::from(files - 1)).abs() <= 1, "{:?}", in_last);
            for (place, ahead) in places.iter().enumerate() {
                prop_assert!(ahead.rank >= last || taken.contains(&place));
            }
            let once = taken.clone();
            fill_gaps(&places, files, &[], &mut taken);
            prop_assert_eq!(&taken, &once);
            let mut unique = once;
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

    #[rstest]
    #[case::on_it(0.0, true)]
    #[case::beside_it(0.59, true)]
    #[case::a_body_away(0.61, false)]
    fn a_soldier_is_on_a_place_that_they_stand_on_or_beside(#[case] away: f32, #[case] on: bool) {
        assert_eq!(on_place(Vec2::new(away, 2.0), Vec2::new(0.0, 2.0)), on);
    }

    #[test]
    fn a_new_line_keeps_a_formed_soldier_slow_and_a_loose_one_fast() {
        let mut app = app(open_ground());
        let [formed, _] = spawn_soldiers(&mut app, [Vec2::new(-1.0, 3.0), Vec2::new(0.0, 3.0)]);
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

    /// A wall of two files and two ranks: the front places at y 0, the rear ones at y 1.
    fn two_by_two(app: &mut App) -> Entity {
        let places = [(0, 0), (0, 1), (1, 0), (1, 1)].map(|(rank, file)| Place {
            rank,
            file,
            position: Vec2::new(file.into(), rank.into()),
        });
        app.world_mut()
            .spawn(Wall {
                front: Front::new(Vec2::ZERO, Vec2::X, 2, 1.0).unwrap(),
                places: places.to_vec(),
            })
            .id()
    }

    /// A wall with a front and a rear place, one behind the other.
    fn two_deep(app: &mut App) -> Entity {
        let front = Front::new(Vec2::ZERO, Vec2::X, 1, 1.0).unwrap();
        let places = [0, 1].map(|rank| Place {
            rank,
            file: 0,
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
        let wall = two_by_two(&mut app);
        join(&mut app, Vec2::X, wall, 1);
        let rear = join(&mut app, Vec2::Y, wall, 2);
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
    fn a_wall_that_goes_leaves_the_other_walls_standing() {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let other = two_deep(&mut app);
        let ids = [wall, wall, other, other].map(|wall| join(&mut app, Vec2::ZERO, wall, 0));
        app.world_mut().entity_mut(ids[0]).despawn();

        app.world_mut().run_system_once(close_ranks).unwrap();

        assert!(app.world().get::<Wall>(wall).is_none());
        assert!(in_wall(&app, ids[1]).is_none());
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

    /// A right-click at `target` with the `chosen` soldiers selected.
    fn send(app: &mut App, chosen: &[Entity], target: Vec2) {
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
                    order_to_point(&mut commands, &settings, &standing, ordered, target);
                },
            )
            .unwrap();
    }

    fn position(app: &App, id: Entity) -> Vec2 {
        soldier(app, id).position
    }

    /// The middle of the front of the wall that this soldier is in.
    fn front_middle(app: &App, id: Entity) -> Vec2 {
        let wall = in_wall(app, id).unwrap().wall;
        app.world().get::<Wall>(wall).unwrap().front.middle()
    }

    /// A settled wall of the whole warband, and where each soldier stands in it.
    fn settled_wall(app: &mut App, line: [f32; 4]) -> (Vec<Entity>, Vec<Vec2>) {
        draw(
            app,
            Vec2::new(line[0], line[1]),
            Vec2::new(line[2], line[3]),
        );
        run(app, 30);
        let ids = soldier_ids(app);
        let stands = ids.iter().map(|&id| position(app, id)).collect();
        (ids, stands)
    }

    /// That a soldier now stands `offset` from each of the places where one stood.
    fn assert_moved_as_one(app: &App, ids: &[Entity], stands: &[Vec2], offset: Vec2) {
        for &stood in stands {
            let went = stood + offset;
            let filled = ids.iter().any(|&id| position(app, id).distance(went) < 0.3);
            assert!(filled, "no soldier went from {stood} to {went}");
        }
    }

    #[rstest]
    #[case::forward(Vec2::new(0.0, 4.0))]
    #[case::sideways_and_back(Vec2::new(7.0, 9.0))]
    fn a_whole_wall_moves_as_one_block(#[case] target: Vec2) {
        let mut app = battlefield();
        let (ids, stands) = settled_wall(&mut app, [-3.0, 6.0, 3.0, 6.0]);
        let offset = target - front_middle(&app, ids[0]);

        send(&mut app, &ids, target);
        run(&mut app, 30);

        assert_eq!(members(&mut app), 30);
        assert_eq!(walls(&mut app), 1);
        assert_near(front_middle(&app, ids[0]), target);
        assert_eq!(walking(&mut app), 0);
        for (&id, stood) in ids.iter().zip(&stands) {
            let moved = position(&app, id);
            assert!(
                moved.distance(*stood + offset) < 0.3,
                "{stood} went to {moved}"
            );
        }
    }

    // The walk over the crossing is long, so soldiers can trade places on the way.
    #[test]
    fn a_whole_wall_moves_to_the_far_bank() {
        let mut app = battlefield();
        let (ids, stands) = settled_wall(&mut app, [-3.0, 6.0, 3.0, 6.0]);
        let target = Vec2::new(-10.0, -5.0);
        let offset = target - front_middle(&app, ids[0]);

        send(&mut app, &ids, target);
        run(&mut app, 60);

        assert_near(front_middle(&app, ids[0]), target);
        assert_eq!(walking(&mut app), 0);
        assert_moved_as_one(&app, &ids, &stands, offset);
    }

    /// The number of ranks of the wall that this soldier is in.
    fn ranks(app: &App, id: Entity) -> u16 {
        let wall = in_wall(app, id).unwrap().wall;
        let places = &app.world().get::<Wall>(wall).unwrap().places;
        1 + places.iter().map(|place| place.rank).max().unwrap()
    }

    // A wall of 30 that stands 3 ranks deep in the open.
    #[rstest]
    #[case::across_the_crossing(Vec2::new(0.0, 0.5))]
    #[case::beside_the_crossing(Vec2::new(-5.0, 0.5))]
    #[case::mostly_in_the_water(Vec2::new(-6.0, -0.5))]
    fn a_wall_squeezes_in_and_the_rest_go_in_rows_behind(#[case] target: Vec2) {
        let mut app = battlefield();
        let (ids, _) = settled_wall(&mut app, [-4.0, 6.0, 4.0, 6.0]);

        send(&mut app, &ids, target);
        run(&mut app, 60);

        assert_eq!(members(&mut app), 30);
        assert_near(front_middle(&app, ids[0]), target);
        assert!(ranks(&app, ids[0]) > 3);
        assert_eq!(walking(&mut app), 0);
        assert_eq!(out_of_place(&mut app).len(), 0);
    }

    #[test]
    fn a_squeezed_wall_spreads_out_again_in_the_open() {
        let mut app = battlefield();
        let (ids, _) = settled_wall(&mut app, [-4.0, 6.0, 4.0, 6.0]);
        send(&mut app, &ids, Vec2::new(0.0, 0.5));
        run(&mut app, 60);

        send(&mut app, &ids, Vec2::new(0.0, 8.0));
        run(&mut app, 60);

        assert_eq!(ranks(&app, ids[0]), 3);
        assert_eq!(walking(&mut app), 0);
        assert_eq!(out_of_place(&mut app).len(), 0);
    }

    #[test]
    fn a_wall_that_lost_soldiers_moves_with_those_it_has() {
        let mut app = battlefield();
        let (ids, _) = settled_wall(&mut app, [-3.0, 6.0, 3.0, 6.0]);
        send(&mut app, &ids[..5], Vec2::new(10.0, 9.0));
        run(&mut app, 30);
        let rest = &ids[5..];
        let stands: Vec<Vec2> = rest.iter().map(|&id| position(&app, id)).collect();
        let offset = Vec2::new(-4.0, -2.0);
        let target = front_middle(&app, rest[0]) + offset;

        send(&mut app, rest, target);
        run(&mut app, 30);

        assert_eq!(out_of_place(&mut app).len(), 0);
        assert_moved_as_one(&app, rest, &stands, offset);
        let wall = in_wall(&app, rest[0]).unwrap().wall;
        let places = &app.world().get::<Wall>(wall).unwrap().places;
        assert!(places.is_sorted_by_key(|place| place.rank), "{places:?}");
    }

    #[test]
    fn a_wall_that_moves_walks_slowly() {
        let mut app = battlefield();
        let (ids, stands) = settled_wall(&mut app, [-3.0, 6.0, 3.0, 6.0]);

        send(&mut app, &ids, Vec2::new(0.0, 0.0) + Vec2::new(0.0, 3.0));
        run(&mut app, 1);

        for (&id, stood) in ids.iter().zip(&stands) {
            let walked = position(&app, id).distance(*stood);
            assert!((1.2..1.6).contains(&walked), "{walked}");
        }
    }

    #[test]
    fn a_move_order_to_part_of_a_wall_pulls_those_soldiers_out() {
        let mut app = battlefield();
        let (ids, _) = settled_wall(&mut app, [-3.0, 6.0, 3.0, 6.0]);
        let part: Vec<Entity> = ids[..5].to_vec();

        send(&mut app, &part, Vec2::new(8.0, 9.0));
        run(&mut app, 30);

        assert_eq!(members(&mut app), 25);
        for &id in &part {
            assert!(in_wall(&app, id).is_none());
            assert!(position(&app, id).distance(Vec2::new(8.0, 9.0)) < 3.0);
        }
    }

    #[test]
    fn two_whole_walls_move_together_and_keep_their_distance() {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..15], [-6.0, 6.0, -2.0, 6.0]);
        draw_some(&mut app, &ids[15..], [2.0, 6.0, 6.0, 6.0]);
        run(&mut app, 30);
        let gap = front_middle(&app, ids[15]) - front_middle(&app, ids[0]);

        send(&mut app, &ids, Vec2::new(1.0, 9.0));
        run(&mut app, 30);

        assert_eq!(members(&mut app), 30);
        assert_near(
            front_middle(&app, ids[15]) - front_middle(&app, ids[0]),
            gap,
        );
        let between = front_middle(&app, ids[0]).midpoint(front_middle(&app, ids[15]));
        assert_near(between, Vec2::new(1.0, 9.0));
    }

    #[test]
    fn a_wall_sent_into_deep_water_stays_where_it_is() {
        let mut app = battlefield();
        let (ids, stands) = settled_wall(&mut app, [-4.0, 6.0, 4.0, 6.0]);
        let middle = front_middle(&app, ids[0]);

        send(&mut app, &ids, Vec2::new(-12.0, -0.5));
        run(&mut app, 10);

        assert_eq!(members(&mut app), 30);
        assert_near(front_middle(&app, ids[0]), middle);
        let now: Vec<Vec2> = ids.iter().map(|&id| position(&app, id)).collect();
        assert_eq!(now, stands);
    }

    #[test]
    fn a_wall_with_no_room_behind_for_everyone_stays_where_it_is() {
        // One row of water across the map, from y = 0 to 1, and ranks 2 tiles apart.
        let map = TileMap::parse(&format!(
            "{}~~~~~~~~~~\n{}",
            "..........\n".repeat(5),
            "..........\n".repeat(4)
        ))
        .unwrap();
        let mut app = app(map);
        app.world_mut().resource_mut::<Settings>().wall.spacing = 2.0;
        let ids = spawn_soldiers(&mut app, [0.0; 4].map(|x| Vec2::new(x, 3.0)));
        draw(&mut app, Vec2::new(-1.0, 2.0), Vec2::new(1.0, 2.0));
        let before = front_middle(&app, ids[0]);

        // There is room for the front rank, but the water is behind it.
        send(&mut app, &ids, Vec2::new(0.0, -0.6));

        assert_eq!(members(&mut app), 4);
        assert_eq!(front_middle(&app, ids[0]), before);
    }

    #[test]
    fn a_wall_moved_onto_another_squeezes_in_around_it() {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..15], [-6.0, 6.0, -2.0, 6.0]);
        draw_some(&mut app, &ids[15..], [2.0, 6.0, 6.0, 6.0]);
        run(&mut app, 30);
        let onto = front_middle(&app, ids[15]);

        send(&mut app, &ids[..15], onto);
        run(&mut app, 60);

        assert_near(front_middle(&app, ids[0]), onto);
        assert_eq!(members(&mut app), 30);
        assert_eq!(walking(&mut app), 0);
        let place = |app: &App, id: Entity| {
            let member = in_wall(app, id).unwrap();
            app.world().get::<Wall>(member.wall).unwrap().places[member.place].position
        };
        // The wall that stood there can be left ragged by those who walk past it.
        for &id in &ids[..15] {
            let mine = place(&app, id);
            assert!(position(&app, id).distance(mine) <= HOLD_SLACK);
            assert!(mine.y > onto.y - 0.1, "{mine} is in front of the click");
            for &other in &ids[15..] {
                assert!(mine.distance(place(&app, other)) >= 0.6, "{mine}");
            }
        }
    }

    // Water below y = 2. The wall that stands lower has no room to go down by 2.
    #[rstest]
    #[case::the_stuck_wall_drawn_first(false)]
    #[case::the_stuck_wall_drawn_last(true)]
    fn walls_that_move_together_all_go_or_all_stay(#[case] stuck_last: bool) {
        let map = TileMap::parse(&format!(
            "{}{}",
            "..........\n".repeat(7),
            "~~~~~~~~~~\n".repeat(3)
        ))
        .unwrap();
        let mut app = app(map);
        let ids = spawn_soldiers(&mut app, [0.0; 8].map(|x| Vec2::new(x, -4.0)));
        let low = [-0.5, 0.0, 0.5, 0.0];
        let high = [-0.5, -3.0, 0.5, -3.0];
        let lines = if stuck_last { [high, low] } else { [low, high] };
        draw_some(&mut app, &ids[..4], lines[0]);
        draw_some(&mut app, &ids[4..], lines[1]);
        app.world_mut().run_system_once(close_ranks).unwrap();
        let before = [ids[0], ids[4]].map(|id| front_middle(&app, id));

        let target = before[0].midpoint(before[1]) + Vec2::new(0.0, 2.0);
        send(&mut app, &ids, target);

        assert_eq!([ids[0], ids[4]].map(|id| front_middle(&app, id)), before);
        assert_eq!(members(&mut app), 8);
    }

    #[test]
    fn a_wall_with_no_soldiers_does_not_pull_the_others_off_the_target() {
        let mut app = app(open_ground());
        let ids = spawn_soldiers(&mut app, [Vec2::new(0.0, 3.0), Vec2::new(1.0, 3.0)]);
        draw(&mut app, Vec2::new(-1.0, 2.0), Vec2::new(1.0, 2.0));
        two_deep(&mut app);

        send(&mut app, &ids, Vec2::new(2.0, 0.0));

        assert_near(front_middle(&app, ids[0]), Vec2::new(2.0, 0.0));
    }

    // The soldiers are numbered from the front left corner of a wall of 13 files, along each rank.
    #[rstest]
    #[case::back_past_the_left_end(0..5, Vec2::new(-10.0, 7.0))]
    #[case::back_past_the_right_end(8..13, Vec2::new(10.0, 7.0))]
    #[case::from_the_middle_of_the_front(4..9, Vec2::new(-9.0, 10.0))]
    fn soldiers_pulled_out_of_a_wall_get_away(
        #[case] pulled: std::ops::Range<usize>,
        #[case] target: Vec2,
    ) {
        let mut app = battlefield();
        draw(&mut app, Vec2::new(-4.0, 6.0), Vec2::new(4.0, 6.0));
        run(&mut app, 20);
        let mut ids = soldier_ids(&mut app);
        ids.sort_by(|&a, &b| {
            let (a, b) = (position(&app, a), position(&app, b));
            a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
        });
        // A selected soldier is processed in another order, and the order can wedge a walker.
        for &id in &ids {
            app.world_mut().entity_mut(id).insert(Selected);
        }
        run(&mut app, 2);

        send(&mut app, &ids[pulled.clone()], target);
        run(&mut app, 30);

        for &id in &ids[pulled] {
            let at = position(&app, id);
            assert!(at.distance(target) < 2.0, "stuck at {at}");
        }
        assert_eq!(walking(&mut app), 0);
        assert_eq!(out_of_place(&mut app).len(), 0);
    }

    /// No soldier stands on the ground of a wall that is not theirs, and every wall is in order.
    fn assert_walls_left_alone(app: &mut App, loose: &[Entity]) {
        let places: Vec<Vec2> = app
            .world_mut()
            .query::<&Wall>()
            .iter(app.world())
            .flat_map(|wall| wall.places.iter().map(|place| place.position))
            .collect();
        for &id in loose {
            let at = position(app, id);
            let near = places.iter().any(|place| place.distance(at) < 0.5);
            assert!(!near, "{at} is on a wall");
        }
        assert_eq!(walking(app), 0);
        assert_eq!(out_of_place(app).len(), 0);
    }

    #[test]
    fn a_crowd_of_loose_soldiers_keeps_off_the_wall_that_moves() {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..10], [-3.0, 6.0, 3.0, 6.0]);
        run(&mut app, 30);

        send(&mut app, &ids, Vec2::new(0.0, 4.0));
        run(&mut app, 30);

        assert_walls_left_alone(&mut app, &ids[10..]);
    }

    #[test]
    fn loose_soldiers_keep_off_a_wall_that_cannot_move() {
        // Water above y = -2, in the direction that the wall faces.
        let map = TileMap::parse(&format!(
            "{}{}",
            "~~~~~~~~~~\n".repeat(3),
            "..........\n".repeat(7)
        ))
        .unwrap();
        let mut app = app(map);
        app.add_plugins((MinimalPlugins, MovementPlugin))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::ZERO));
        app.update();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            100,
        )));
        let ids = spawn_soldiers(&mut app, [0.0; 15].map(|x| Vec2::new(x, 3.0)));
        draw_some(&mut app, &ids[..3], [-1.0, 0.0, 1.0, 0.0]);
        run(&mut app, 20);
        let stands = front_middle(&app, ids[0]);

        // In the water. The loose go to the nearest ground, near enough to reach the wall.
        send(&mut app, &ids, Vec2::new(0.0, -2.5));
        run(&mut app, 20);

        assert_eq!(front_middle(&app, ids[0]), stands);
        assert_walls_left_alone(&mut app, &ids[3..]);
    }

    #[test]
    fn walls_that_move_together_do_not_take_the_same_ground() {
        // One pond, under an end of where the front wall goes.
        let map = TileMap::parse(&format!(
            "{}{}{}",
            "..........\n".repeat(2),
            "..~.......\n",
            "..........\n".repeat(7)
        ))
        .unwrap();
        let mut app = app(map);
        let ids = spawn_soldiers(&mut app, [0.0; 8].map(|x| Vec2::new(x, 3.0)));
        draw_some(&mut app, &ids[..4], [-2.0, 0.5, 1.0, 0.5]);
        draw_some(&mut app, &ids[4..], [-2.0, 1.5, 1.0, 1.5]);

        send(&mut app, &ids, Vec2::new(-0.5, -2.0));

        assert_near(front_middle(&app, ids[4]), Vec2::new(-0.5, -1.5));
        let places: Vec<Vec2> = ids
            .iter()
            .map(|&id| {
                let member = in_wall(&app, id).unwrap();
                app.world().get::<Wall>(member.wall).unwrap().places[member.place].position
            })
            .collect();
        for (first, place) in places.iter().enumerate() {
            for other in &places[first + 1..] {
                assert!(place.distance(*other) >= 0.6, "{place} and {other}");
            }
        }
    }

    #[rstest]
    #[case::a_small_wall(5, [-2.0, 6.0, 2.0, 6.0], Vec2::new(0.0, 5.0))]
    #[case::a_wide_wall(20, [-3.0, 6.0, 3.0, 6.0], Vec2::new(0.0, 4.0))]
    #[case::a_deep_wall(20, [-1.0, 6.0, 0.4, 6.0], Vec2::new(0.0, 4.0))]
    #[case::with_the_river_at_its_back(5, [2.0, 6.0, -2.0, 6.0], Vec2::new(-12.0, 2.2))]
    fn no_loose_soldier_gathers_in_front_of_a_wall_that_moves(
        #[case] size: usize,
        #[case] line: [f32; 4],
        #[case] target: Vec2,
    ) {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..size], line);
        run(&mut app, 30);

        send(&mut app, &ids, target);
        run(&mut app, 60);

        assert_eq!(members(&mut app), size);
        assert_near(front_middle(&app, ids[0]), target);
        assert_eq!(walking(&mut app), 0);
        assert_eq!(out_of_place(&mut app).len(), 0);
        let wall = in_wall(&app, ids[0]).unwrap().wall;
        let facing = app.world().get::<Wall>(wall).unwrap().front.facing();
        let rear = ids[..size]
            .iter()
            .map(|&id| position(&app, id).dot(facing))
            .fold(f32::MAX, f32::min);
        for &id in &ids[size..] {
            let at = position(&app, id);
            assert!(at.dot(facing) < rear + 0.3, "{at} is not behind the wall");
        }
    }

    // The wall must not send anyone onto them, because that shoves them out of the way.
    #[rstest]
    #[case::one_of_the_front(30, |place: &Place| place.rank == 0 && place.position.x.abs() < 0.3)]
    #[case::the_whole_front(30, |place: &Place| place.rank == 0)]
    #[case::the_left_half(30, |place: &Place| place.position.x < 0.0)]
    #[case::the_middle_of_a_single_rank(10, |place: &Place| place.file == 5)]
    fn a_soldier_who_leaves_and_stands_still_is_not_shoved(
        #[case] size: usize,
        #[case] leaves: fn(&Place) -> bool,
    ) {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..size], [-3.0, 6.0, 3.0, 6.0]);
        run(&mut app, 30);
        let leaving: Vec<(Entity, Vec2)> = ids[..size]
            .iter()
            .filter(|&&id| {
                let member = in_wall(&app, id).unwrap();
                leaves(&app.world().get::<Wall>(member.wall).unwrap().places[member.place])
            })
            .map(|&id| (id, position(&app, id)))
            .collect();
        assert_ne!(leaving.len(), 0);

        for &(id, _) in &leaving {
            app.world_mut().entity_mut(id).remove::<InWall>();
        }
        run(&mut app, 10);

        for (id, stood) in leaving {
            let now = position(&app, id);
            assert!(now.distance(stood) < 0.05, "{stood} -> {now}");
        }
    }

    // The soldier in the rear takes the empty front place, unless a loose one is in the way.
    #[rstest]
    #[case::one_stands_on_it(Vec2::ZERO, false, 2)]
    #[case::one_stands_close_by(Vec2::new(-0.5, 0.0), false, 2)]
    #[case::one_stands_clear_of_it(Vec2::new(-0.7, 0.0), false, 0)]
    #[case::one_walks_past(Vec2::ZERO, true, 0)]
    fn a_place_with_a_loose_soldier_on_it_is_not_filled(
        #[case] loose: Vec2,
        #[case] walking: bool,
        #[case] place: usize,
    ) {
        let mut app = app(open_ground());
        let wall = two_by_two(&mut app);
        join(&mut app, Vec2::X, wall, 1);
        let rear = join(&mut app, Vec2::Y, wall, 2);
        let mut bystander = Soldier::at(loose);
        if walking {
            bystander.route.push_back(Vec2::new(-5.0, 0.0));
        }
        app.world_mut().spawn(bystander);

        app.world_mut().run_system_once(close_ranks).unwrap();

        assert_eq!(in_wall(&app, rear).unwrap().place, place);
    }

    // Three places in front, and three behind them. The rear soldier belongs in the middle.
    #[rstest]
    #[case::the_middle_is_free(None, 3, 4)]
    #[case::one_stands_in_the_middle(Some(Vec2::new(1.0, 1.0)), 3, 3)]
    #[case::one_stands_where_the_rear_soldier_is_going(Some(Vec2::new(1.0, 1.0)), 4, 4)]
    fn the_rear_row_closes_up_around_a_loose_soldier(
        #[case] loose: Option<Vec2>,
        #[case] starts_at: usize,
        #[case] ends_at: usize,
    ) {
        let mut app = app(open_ground());
        let places = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2)].map(|(rank, file)| Place {
            rank,
            file,
            position: Vec2::new(file.into(), rank.into()),
        });
        let wall = app
            .world_mut()
            .spawn(Wall {
                front: Front::new(Vec2::ZERO, Vec2::X * 2.0, 3, 1.0).unwrap(),
                places: places.to_vec(),
            })
            .id();
        for (place, at) in places.iter().enumerate().take(3) {
            join(&mut app, at.position, wall, place);
        }
        let rear = join(&mut app, places[starts_at].position, wall, starts_at);
        if let Some(position) = loose {
            app.world_mut().spawn(Soldier::at(position));
        }

        app.world_mut().run_system_once(close_ranks).unwrap();

        assert_eq!(in_wall(&app, rear).unwrap().place, ends_at);
    }

    // One rank of two soldiers. Re-centring must not take either of them through the loose one.
    #[rstest]
    #[case::the_middle_is_past_them(5, 2, [0, 1], [0, 1])]
    #[case::the_middle_is_past_them_the_other_way(5, 2, [3, 4], [3, 4])]
    #[case::the_middle_is_on_this_side(7, 6, [0, 1], [2, 3])]
    #[case::one_stands_where_a_soldier_starts_from(5, 0, [0, 1], [1, 2])]
    #[case::the_same_at_the_other_end(5, 4, [3, 4], [2, 3])]
    fn a_rank_does_not_close_up_through_a_loose_soldier(
        #[case] files: u16,
        #[case] loose: u16,
        #[case] starts_at: [usize; 2],
        #[case] ends_at: [usize; 2],
    ) {
        let mut app = app(open_ground());
        let at = |file: u16| Vec2::new(file.into(), 0.0);
        let places: Vec<Place> = (0..files)
            .map(|file| Place {
                rank: 0,
                file,
                position: at(file),
            })
            .collect();
        let wall = app
            .world_mut()
            .spawn(Wall {
                front: Front::new(Vec2::ZERO, at(files - 1), files.into(), 1.0).unwrap(),
                places: places.clone(),
            })
            .id();
        let ids = starts_at.map(|place| join(&mut app, places[place].position, wall, place));
        app.world_mut().spawn(Soldier::at(at(loose)));

        app.world_mut().run_system_once(close_ranks).unwrap();

        assert_eq!(ids.map(|id| in_wall(&app, id).unwrap().place), ends_at);
    }

    // Only a loose soldier in the row itself is in the way of it.
    #[test]
    fn a_loose_soldier_in_front_does_not_stop_the_rear_row_closing_up() {
        let mut app = app(open_ground());
        let places: Vec<Place> = [0, 1]
            .into_iter()
            .flat_map(|rank| {
                (0..5_u16).map(move |file| Place {
                    rank,
                    file,
                    position: Vec2::new(file.into(), rank.into()),
                })
            })
            .collect();
        let wall = app
            .world_mut()
            .spawn(Wall {
                front: Front::new(Vec2::ZERO, Vec2::X * 4.0, 5, 1.0).unwrap(),
                places: places.clone(),
            })
            .id();
        for place in [0, 2, 3, 4] {
            join(&mut app, places[place].position, wall, place);
        }
        let rear = join(&mut app, places[5].position, wall, 5);
        app.world_mut().spawn(Soldier::at(places[1].position));

        app.world_mut().run_system_once(close_ranks).unwrap();

        assert_eq!(in_wall(&app, rear).unwrap().place, 7);
    }

    // One rank. The one beside the middle stops, and everyone on one side of them is sent away.
    #[rstest]
    #[case::ten(10)]
    #[case::twenty(20)]
    fn a_row_that_loses_one_end_does_not_shove_the_stopped_soldier(#[case] size: usize) {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..size], [-6.2, 6.0, 6.2, 6.0]);
        run(&mut app, 40);
        let file = |app: &App, id: Entity| {
            let member = in_wall(app, id).unwrap();
            usize::from(app.world().get::<Wall>(member.wall).unwrap().places[member.place].file)
        };
        let stopped = *ids[..size]
            .iter()
            .find(|&&id| file(&app, id) == size / 2)
            .unwrap();
        let sent: Vec<Entity> = ids[..size]
            .iter()
            .copied()
            .filter(|&id| file(&app, id) > size / 2)
            .collect();
        let stood = position(&app, stopped);

        app.world_mut().entity_mut(stopped).remove::<InWall>();
        send(&mut app, &sent, Vec2::new(5.0, 11.0));
        run(&mut app, 10);

        let now = position(&app, stopped);
        assert!(now.distance(stood) < 0.05, "{stood} -> {now}");
    }

    #[rstest]
    #[case::three_are_a_wall(3, 3, 1)]
    #[case::two_are_a_wall(2, 2, 1)]
    #[case::one_alone_is_not(1, 0, 0)]
    #[case::no_one(0, 0, 0)]
    fn a_wall_needs_two_soldiers_to_stand(
        #[case] stay: usize,
        #[case] in_a_wall: usize,
        #[case] walls_left: usize,
    ) {
        let mut app = app(open_ground());
        let ids = spawn_soldiers(&mut app, [-1.0, 0.0, 1.0].map(|x| Vec2::new(x, 3.0)));
        draw(&mut app, Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0));
        for &id in &ids[stay..] {
            app.world_mut().entity_mut(id).remove::<InWall>();
        }

        app.world_mut().run_system_once(close_ranks).unwrap();

        assert_eq!(members(&mut app), in_a_wall);
        assert_eq!(walls(&mut app), walls_left);
    }

    // One dry tile in the sea has room for one soldier.
    #[rstest]
    #[case::one_soldier("...\n...\n...\n", 1)]
    #[case::room_for_one("~~~\n~.~\n~~~\n", 3)]
    fn no_wall_forms_for_fewer_than_two_soldiers(#[case] rows: &str, #[case] count: usize) {
        let mut app = app(TileMap::parse(rows).unwrap());
        let ids: Vec<Entity> = (0..count)
            .map(|_| spawn_soldiers(&mut app, [Vec2::ZERO])[0])
            .collect();

        draw(&mut app, Vec2::ZERO, Vec2::X);

        assert_eq!(members(&mut app), 0);
        assert_eq!(walls(&mut app), 0);
        for id in ids {
            assert_eq!(soldier(&app, id).route.len(), 0);
        }
    }

    // The one left over is in no wall any more, and a new wall treats them like any loose soldier.
    #[test]
    fn no_ground_is_held_for_a_wall_that_is_down_to_one_soldier() {
        let mut app = app(open_ground());
        let ids = spawn_soldiers(&mut app, [-1.0, 0.0].map(|x| Vec2::new(x, 3.0)));
        draw(&mut app, Vec2::new(-1.0, 0.0), Vec2::new(0.0, 0.0));
        assert_eq!(held_without(&mut app, vec![]).len(), 2);

        assert_eq!(held_without(&mut app, vec![ids[0]]), []);
    }

    #[rstest]
    #[case::a_wall_soldier_still_walks(true, Vec2::ZERO, false, true)]
    #[case::the_walls_have_arrived(false, Vec2::ZERO, true, false)]
    #[case::already_at_the_post(false, Vec2::new(3.0, 3.0), false, false)]
    fn a_loose_soldier_goes_back_once_the_walls_have_arrived(
        #[case] wall_walks: bool,
        #[case] stands: Vec2,
        #[case] goes: bool,
        #[case] keeps_the_post: bool,
    ) {
        let mut app = app(open_ground());
        let wall = two_deep(&mut app);
        let walled = join(&mut app, Vec2::ZERO, wall, 0);
        if wall_walks {
            let mut soldier = app.world_mut().get_mut::<Soldier>(walled).unwrap();
            soldier.route.push_back(Vec2::ONE);
        }
        let [id] = spawn_soldiers(&mut app, [stands]);
        let post = Vec2::new(3.0, 3.0);
        app.world_mut().entity_mut(id).insert(Post(post));

        app.world_mut().run_system_once(return_to_posts).unwrap();

        let back = soldier(&app, id).route.back().copied();
        assert_eq!(back, goes.then_some(post));
        assert_eq!(app.world().get::<Post>(id).is_some(), keeps_the_post);
    }

    #[rstest]
    #[case::a_new_wall(true)]
    #[case::a_move_order(false)]
    fn a_new_order_takes_the_post_away(#[case] draws: bool) {
        let mut app = app(open_ground());
        let [id, _] = spawn_soldiers(&mut app, [Vec2::ZERO, Vec2::X]);
        app.world_mut()
            .entity_mut(id)
            .insert(Post(Vec2::new(3.0, 3.0)));

        if draws {
            draw(&mut app, Vec2::new(-1.0, 0.0), Vec2::new(1.0, 0.0));
        } else {
            send(&mut app, &[id], Vec2::new(2.0, 0.0));
        }

        assert!(app.world().get::<Post>(id).is_none());
    }

    // The loose soldiers are faster than the wall, so they stand in its way before it arrives.
    #[test]
    fn loose_soldiers_in_the_way_of_a_wall_end_up_behind_it() {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..20], [-3.0, 11.0, 3.0, 11.0]);
        run(&mut app, 30);
        for &id in &ids {
            app.world_mut().entity_mut(id).insert(Selected);
        }

        send(&mut app, &ids, Vec2::new(0.0, 5.0));
        run(&mut app, 60);

        assert_eq!(walking(&mut app), 0);
        assert_eq!(out_of_place(&mut app).len(), 0);
        let rear = ids[..20]
            .iter()
            .map(|&id| position(&app, id).y)
            .fold(f32::MIN, f32::max);
        for &id in &ids[20..] {
            let at = position(&app, id);
            assert!(at.y > rear - 0.3, "{at} is not behind {rear}");
        }
    }

    #[test]
    fn loose_soldiers_stand_beside_a_wall_with_no_room_behind_it() {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..20], [-3.0, 6.0, 3.0, 6.0]);
        run(&mut app, 30);

        // The rear rank is at the edge of the map.
        send(&mut app, &ids, Vec2::new(0.0, 14.0));
        run(&mut app, 60);

        assert_near(front_middle(&app, ids[0]), Vec2::new(0.0, 14.0));
        assert_eq!(walking(&mut app), 0);
        for &id in &ids[20..] {
            let at = position(&app, id);
            assert!(at.y > 13.7, "{at} is in front of the wall");
        }
    }

    #[test]
    fn loose_soldiers_go_where_clicked_when_the_wall_stays() {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        // A short line, so a deep wall.
        draw_some(&mut app, &ids[..20], [-1.0, 6.0, 0.4, 6.0]);
        run(&mut app, 30);
        let stands = front_middle(&app, ids[0]);
        let target = Vec2::new(-12.0, -0.5);

        send(&mut app, &ids, target);
        run(&mut app, 60);

        assert_eq!(front_middle(&app, ids[0]), stands);
        for &id in &ids[20..] {
            let at = position(&app, id);
            assert!(at.distance(target) < 5.0, "{at} is far from {target}");
        }
    }

    #[test]
    fn a_loose_soldier_is_not_sent_onto_a_wall() {
        let mut app = battlefield();
        let ids = soldier_ids(&mut app);
        draw_some(&mut app, &ids[..20], [-3.0, 6.0, 3.0, 6.0]);
        run(&mut app, 30);

        let onto = front_middle(&app, ids[0]);
        send(&mut app, &ids[20..], onto);
        run(&mut app, 30);

        // Those who walk past can push the wall, but every place in it is taken again.
        assert_eq!(members(&mut app), 20);
        assert_eq!(walking(&mut app), 0);
        let out = out_of_place(&mut app);
        assert!(out.is_empty(), "{} out of place: {out:?}", out.len());
        for &id in &ids[20..] {
            let (at, spot) = (position(&app, id), onto);
            assert!(at.distance(spot) < 3.0, "{at} is far from {spot}");
        }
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
        let [id, _] = spawn_soldiers(&mut app, [Vec2::new(-1.0, 3.0), Vec2::new(1.0, 3.0)]);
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
    #[case::front_soldiers_need_no_ground_behind([(Vec2::ZERO, 0), (Vec2::X, 1)], &[Vec2::ZERO, Vec2::X])]
    #[case::a_rear_soldier_steps_up_through_it(
        [(Vec2::ZERO, 0), (Vec2::ONE, 3)],
        &[Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE]
    )]
    fn the_ground_is_held_as_far_back_as_the_soldiers_stand(
        #[case] soldiers: [(Vec2, usize); 2],
        #[case] held: &[Vec2],
    ) {
        let mut app = app(open_ground());
        let wall = two_by_two(&mut app);
        for (position, place) in soldiers {
            join(&mut app, position, wall, place);
        }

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
        // Three places in front, and one behind the third of them.
        let places = [(0, 0), (0, 1), (0, 2), (1, 2)].map(|(rank, file)| Place {
            rank,
            file,
            position: Vec2::new(file.into(), rank.into()),
        });
        let wall = app
            .world_mut()
            .spawn(Wall {
                front: Front::new(Vec2::ZERO, Vec2::X * 2.0, 3, 1.0).unwrap(),
                places: places.to_vec(),
            })
            .id();
        join(&mut app, Vec2::X, wall, 1);
        join(&mut app, Vec2::new(2.0, 1.0), wall, 3);

        // The rear soldier steps across to the first place, so the third column is not held.
        assert_eq!(held_without(&mut app, vec![]), [Vec2::ZERO, Vec2::X]);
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
            app.world_mut().get_mut::<Soldier>(id).unwrap().position += Vec2::new(0.0, -2.0);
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
