use bevy::math::Vec2;

use crate::error::SettingsError;

/// Half of the width of a soldier. No part of a standing soldier hangs over deep water.
pub const BODY_RADIUS: f32 = 0.3;

const MAX_SIDE: usize = 200;
/// The distance between the points that a line check reads.
const LINE_SAMPLE: f32 = 0.1;

/// A tile position as (column, row).
pub type Cell = (u16, u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    Grass,
    Bog,
    DeepWater,
    Ford,
}

impl Tile {
    /// The height of the ground on the tile. Water and bog sit lower than grass.
    #[must_use]
    pub fn top(self) -> f32 {
        match self {
            Self::Grass => 0.0,
            Self::Bog => -0.08,
            Self::DeepWater => -0.3,
            Self::Ford => -0.15,
        }
    }
}

/// A rectangle of tiles. One tile is one world unit, and the map centre is the world origin.
#[derive(Debug, Clone, PartialEq)]
pub struct TileMap {
    width: u16,
    height: u16,
    tiles: Vec<Tile>,
}

impl TileMap {
    /// Reads one line per row and one character per tile.
    ///
    /// # Errors
    /// Returns an error when the map is empty, too large, not a rectangle or has an unknown tile.
    pub fn parse(rows: &str) -> Result<Self, SettingsError> {
        let mut tiles = Vec::new();
        let mut width = 0;
        let mut height = 0;
        for (index, line) in rows.lines().enumerate() {
            let row = index + 1;
            let length = line.chars().count();
            if length > MAX_SIDE || row > MAX_SIDE {
                return Err(SettingsError::MapTooLarge);
            }
            if row == 1 {
                width = length;
            } else if length != width {
                return Err(SettingsError::MapRowWidth { row });
            }
            for tile in line.chars() {
                tiles.push(match tile {
                    '.' => Tile::Grass,
                    'b' => Tile::Bog,
                    '~' => Tile::DeepWater,
                    '=' => Tile::Ford,
                    _ => return Err(SettingsError::MapUnknownTile { row, tile }),
                });
            }
            height = row;
        }
        if tiles.is_empty() {
            return Err(SettingsError::MapEmpty);
        }
        Ok(Self {
            width: u16::try_from(width).map_err(|_| SettingsError::MapTooLarge)?,
            height: u16::try_from(height).map_err(|_| SettingsError::MapTooLarge)?,
            tiles,
        })
    }

    #[must_use]
    pub fn size(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    /// The tile that holds the point, or `None` off the map.
    #[must_use]
    pub fn cell_at(&self, point: Vec2) -> Option<Cell> {
        let from_corner = point + self.half_extent();
        let size = self.half_extent() * 2.0;
        // A NaN fails both comparisons.
        if !(from_corner.cmpge(Vec2::ZERO).all() && from_corner.cmplt(size).all()) {
            return None;
        }
        // In range, so the casts cannot truncate or lose a sign.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let cell = (from_corner.x as u16, from_corner.y as u16);
        Some(cell)
    }

    /// The centre of a tile on the world X and Z axes.
    #[must_use]
    pub fn centre(&self, cell: Cell) -> Vec2 {
        Vec2::new(f32::from(cell.0), f32::from(cell.1)) + Vec2::splat(0.5) - self.half_extent()
    }

    /// The tile under the point, or `None` off the map.
    #[must_use]
    pub fn tile_at(&self, point: Vec2) -> Option<Tile> {
        let (column, row) = self.cell_at(point)?;
        let index = usize::from(row) * usize::from(self.width) + usize::from(column);
        self.tiles.get(index).copied()
    }

    /// The height of the ground at the point. Off the map counts as grass.
    #[must_use]
    pub fn ground_height(&self, point: Vec2) -> f32 {
        self.tile_at(point).map_or(0.0, Tile::top)
    }

    /// True when the point is on the map and not in deep water.
    #[must_use]
    pub fn walkable(&self, point: Vec2) -> bool {
        self.tile_at(point)
            .is_some_and(|tile| tile != Tile::DeepWater)
    }

    /// True when a whole soldier fits at the point.
    #[must_use]
    pub fn standable(&self, point: Vec2) -> bool {
        // A soldier is narrower than a tile, so the four corners find every tile under it.
        [
            Vec2::ONE,
            Vec2::NEG_ONE,
            Vec2::new(1.0, -1.0),
            Vec2::new(-1.0, 1.0),
        ]
        .into_iter()
        .all(|corner| self.walkable(point + corner * BODY_RADIUS))
    }

    /// True when a soldier can walk straight from one point to the other.
    #[must_use]
    pub fn clear_line(&self, from: Vec2, to: Vec2) -> bool {
        line_points(from, to).all(|point| self.standable(point))
    }

    /// True when no point of the straight line is in deep water or off the map.
    #[must_use]
    pub fn dry_line(&self, from: Vec2, to: Vec2) -> bool {
        line_points(from, to).all(|point| self.walkable(point))
    }

    /// Half of the map size on the world X and Z axes.
    #[must_use]
    pub fn half_extent(&self) -> Vec2 {
        Vec2::new(f32::from(self.width), f32::from(self.height)) / 2.0
    }

    /// Each tile with its centre on the world X and Z axes. The first row has the lowest Z.
    pub fn tiles(&self) -> impl Iterator<Item = (Vec2, Tile)> {
        (0..self.height)
            .flat_map(move |row| (0..self.width).map(move |column| (column, row)))
            .zip(&self.tiles)
            .map(move |(cell, tile)| (self.centre(cell), *tile))
    }
}

/// Points from one end of a line to the other, no further apart than `LINE_SAMPLE`.
fn line_points(from: Vec2, to: Vec2) -> impl Iterator<Item = Vec2> {
    let steps = line_steps(from.distance(to));
    (0..=steps).map(move |step| from.lerp(to, f32::from(step) / f32::from(steps)))
}

/// How many steps a line of this length needs, so that no step is longer than `LINE_SAMPLE`.
#[must_use]
pub fn line_steps(length: f32) -> u16 {
    // The longest line on the largest map needs far fewer steps than `u16` holds.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let steps = (length / LINE_SAMPLE).ceil().max(1.0) as u16;
    steps
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use rstest::rstest;

    use super::*;
    use crate::error::ErrorCode;

    #[test]
    fn reads_every_tile_at_its_place() {
        let map = TileMap::parse(".b.\n~=.\n").unwrap();

        let tiles: Vec<_> = map.tiles().collect();

        assert_eq!(
            tiles,
            [
                (Vec2::new(-1.0, -0.5), Tile::Grass),
                (Vec2::new(0.0, -0.5), Tile::Bog),
                (Vec2::new(1.0, -0.5), Tile::Grass),
                (Vec2::new(-1.0, 0.5), Tile::DeepWater),
                (Vec2::new(0.0, 0.5), Tile::Ford),
                (Vec2::new(1.0, 0.5), Tile::Grass),
            ]
        );
        assert_eq!(map.half_extent(), Vec2::new(1.5, 1.0));
    }

    #[rstest]
    #[case::no_text("", ErrorCode::MapEmpty)]
    #[case::blank_row("\n", ErrorCode::MapEmpty)]
    #[case::short_row("..\n.\n", ErrorCode::MapRowWidth)]
    #[case::blank_middle_row("..\n\n..\n", ErrorCode::MapRowWidth)]
    #[case::unknown_tile("..\n.x\n", ErrorCode::MapUnknownTile)]
    #[case::indented_row("  ..\n", ErrorCode::MapUnknownTile)]
    #[case::non_ascii_tile("é\n", ErrorCode::MapUnknownTile)]
    fn rejects_a_bad_map(#[case] rows: &str, #[case] code: ErrorCode) {
        assert_eq!(TileMap::parse(rows).unwrap_err().code(), code);
    }

    #[rstest]
    #[case::widest_allowed(MAX_SIDE, 1, true)]
    #[case::too_wide(MAX_SIDE + 1, 1, false)]
    #[case::tallest_allowed(1, MAX_SIDE, true)]
    #[case::too_tall(1, MAX_SIDE + 1, false)]
    fn limits_the_map_size(#[case] width: usize, #[case] height: usize, #[case] allowed: bool) {
        let rows = format!("{}\n", ".".repeat(width)).repeat(height);

        let result = TileMap::parse(&rows);

        match result {
            Ok(_) => assert!(allowed),
            Err(error) => {
                assert!(!allowed);
                assert_eq!(error.code(), ErrorCode::MapTooLarge);
            }
        }
    }

    /// 4 by 3 tiles, so x runs from -2 to 2 and z from -1.5 to 1.5. Water is at column 2, row 1.
    fn pond() -> TileMap {
        TileMap::parse("....\nb.~=\n....\n").unwrap()
    }

    #[rstest]
    #[case::first_tile(Vec2::new(-2.0, -1.5), Some((0, 0)))]
    #[case::inside(Vec2::new(0.5, 0.2), Some((2, 1)))]
    #[case::last_tile(Vec2::new(1.99, 1.49), Some((3, 2)))]
    #[case::left_of_the_map(Vec2::new(-2.01, 0.0), None)]
    #[case::right_of_the_map(Vec2::new(2.0, 0.0), None)]
    #[case::above_the_map(Vec2::new(0.0, -1.51), None)]
    #[case::below_the_map(Vec2::new(0.0, 1.5), None)]
    #[case::not_a_number(Vec2::new(f32::NAN, 0.0), None)]
    fn finds_the_tile_under_a_point(#[case] point: Vec2, #[case] cell: Option<Cell>) {
        assert_eq!(pond().cell_at(point), cell);
    }

    #[test]
    fn gives_the_centre_and_kind_of_a_tile() {
        let map = pond();

        assert_eq!(map.size(), (4, 3));
        assert_eq!(map.centre((3, 1)), Vec2::new(1.5, 0.0));
        assert_eq!(map.tile_at(Vec2::new(-1.5, 0.0)), Some(Tile::Bog));
        assert_eq!(map.tile_at(Vec2::new(1.5, 0.0)), Some(Tile::Ford));
        assert_eq!(map.tile_at(Vec2::new(9.0, 0.0)), None);
    }

    #[rstest]
    #[case::grass(Vec2::new(-0.5, 0.0), true, true)]
    #[case::ford(Vec2::new(1.5, 0.0), true, true)]
    #[case::water(Vec2::new(0.5, 0.0), false, false)]
    #[case::off_the_map(Vec2::new(3.0, 0.0), false, false)]
    #[case::beside_water(Vec2::new(-0.2, 0.0), true, false)]
    #[case::clear_of_water(Vec2::new(-0.35, 0.0), true, true)]
    #[case::at_the_map_edge(Vec2::new(-1.8, 1.0), true, false)]
    #[case::corner_over_water(Vec2::new(-0.2, -0.7), true, false)]
    #[case::other_side_over_water(Vec2::new(1.2, 0.7), true, false)]
    #[case::far_side_over_water(Vec2::new(-0.2, 0.7), true, false)]
    #[case::last_corner_over_water(Vec2::new(1.2, -0.7), true, false)]
    fn knows_where_a_soldier_can_be(
        #[case] point: Vec2,
        #[case] walkable: bool,
        #[case] standable: bool,
    ) {
        assert_eq!(pond().walkable(point), walkable);
        assert_eq!(pond().standable(point), standable);
    }

    #[rstest]
    #[case::along_grass(Vec2::new(-1.5, -1.0), Vec2::new(1.5, -1.0), true)]
    #[case::over_water(Vec2::new(-0.5, 0.0), Vec2::new(1.5, 0.0), false)]
    #[case::ends_in_water(Vec2::new(-0.5, 0.0), Vec2::new(0.5, 0.0), false)]
    #[case::clips_the_water(Vec2::new(-0.5, -1.0), Vec2::new(1.5, 0.0), false)]
    #[case::no_length(Vec2::new(-0.5, 0.0), Vec2::new(-0.5, 0.0), true)]
    fn checks_a_straight_walk(#[case] from: Vec2, #[case] to: Vec2, #[case] clear: bool) {
        assert_eq!(pond().clear_line(from, to), clear);
        assert_eq!(pond().clear_line(to, from), clear);
    }

    proptest! {
        #[test]
        fn a_parsed_map_has_one_tile_for_each_character(rows in "([.b~=x]{0,6}\n){0,6}") {
            if let Ok(map) = TileMap::parse(&rows) {
                let characters = rows.chars().filter(|character| *character != '\n').count();
                prop_assert_eq!(map.tiles().count(), characters);
            }
        }

        #[test]
        fn every_valid_rectangle_parses(width in 1..20_usize, height in 1..20_usize) {
            let rows = format!("{}\n", "=".repeat(width)).repeat(height);

            let map = TileMap::parse(&rows);

            prop_assert_eq!(map.map(|map| map.tiles().count()).ok(), Some(width * height));
        }
    }
}
