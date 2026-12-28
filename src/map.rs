use bevy::math::Vec2;

use crate::error::SettingsError;

const MAX_SIDE: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    Grass,
    Bog,
    DeepWater,
    Ford,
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

    /// Half of the map size on the world X and Z axes.
    #[must_use]
    pub fn half_extent(&self) -> Vec2 {
        Vec2::new(f32::from(self.width), f32::from(self.height)) / 2.0
    }

    /// Each tile with its centre on the world X and Z axes. The first row has the lowest Z.
    pub fn tiles(&self) -> impl Iterator<Item = (Vec2, Tile)> {
        let first_centre = Vec2::splat(0.5) - self.half_extent();
        (0..self.height)
            .flat_map(move |row| (0..self.width).map(move |column| (column, row)))
            .zip(&self.tiles)
            .map(move |((column, row), tile)| {
                let offset = Vec2::new(f32::from(column), f32::from(row));
                (first_centre + offset, *tile)
            })
    }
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
