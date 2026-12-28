use std::path::PathBuf;

/// Stable codes for settings errors. Never renumber or reuse a code.
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    Unreadable = 1001,
    TooLarge = 1002,
    Syntax = 1003,
    BadValue = 1004,
    MapEmpty = 1101,
    MapRowWidth = 1102,
    MapUnknownTile = 1103,
    MapTooLarge = 1104,
}

#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error("cannot read {path:?}: {source}")]
    Unreadable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("the settings file is too large")]
    TooLarge,
    #[error("{0}")]
    Syntax(#[from] toml::de::Error),
    #[error("`{field}` is out of range")]
    BadValue { field: &'static str },
    #[error("the map has no tiles")]
    MapEmpty,
    #[error("map row {row} does not have the same width as row 1")]
    MapRowWidth { row: usize },
    #[error("map row {row} has the unknown tile {tile:?}")]
    MapUnknownTile { row: usize, tile: char },
    #[error("the map is too large")]
    MapTooLarge,
}

impl SettingsError {
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Unreadable { .. } => ErrorCode::Unreadable,
            Self::TooLarge => ErrorCode::TooLarge,
            Self::Syntax(_) => ErrorCode::Syntax,
            Self::BadValue { .. } => ErrorCode::BadValue,
            Self::MapEmpty => ErrorCode::MapEmpty,
            Self::MapRowWidth { .. } => ErrorCode::MapRowWidth,
            Self::MapUnknownTile { .. } => ErrorCode::MapUnknownTile,
            Self::MapTooLarge => ErrorCode::MapTooLarge,
        }
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(ErrorCode::Unreadable, 1001)]
    #[case(ErrorCode::TooLarge, 1002)]
    #[case(ErrorCode::Syntax, 1003)]
    #[case(ErrorCode::BadValue, 1004)]
    #[case(ErrorCode::MapEmpty, 1101)]
    #[case(ErrorCode::MapRowWidth, 1102)]
    #[case(ErrorCode::MapUnknownTile, 1103)]
    #[case(ErrorCode::MapTooLarge, 1104)]
    fn error_codes_never_change(#[case] code: ErrorCode, #[case] number: u32) {
        assert_eq!(code as u32, number);
    }
}
