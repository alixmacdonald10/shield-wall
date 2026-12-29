//! Draws the front of a wall and which way it faces.

use bevy::prelude::*;

use crate::{
    control::RightDrag,
    settings::Settings,
    soldier::Selected,
    wall::{Front, InWall, MIN_WALL, Wall},
};

/// The length of the facing arrow and of its head, in tiles. It reaches past the boxes that hide it.
const ARROW_LENGTH: f32 = 2.2;
const ARROW_HEAD: f32 = 0.6;
/// Lifts the lines off the ground, so that the tile does not cover them.
const LINE_LIFT: f32 = 0.05;

/// Shows the line that is being drawn, and the walls of the selected soldiers.
pub fn show_walls(
    drag: Res<RightDrag>,
    settings: Res<Settings>,
    selected: Query<Option<&InWall>, With<Selected>>,
    walls: Query<(Entity, &Wall)>,
    mut gizmos: Gizmos,
) {
    let spacing = settings.wall.spacing;
    let count = selected.iter().count();
    let drawn = drag
        .line()
        .filter(|_| count >= MIN_WALL)
        .and_then(|(from, to)| Front::new(from, to, count, spacing));
    let standing = walls
        .iter()
        .filter(|(id, _)| selected.iter().flatten().any(|member| member.wall == *id))
        .map(|(_, wall)| wall.front);
    let lift = |point: Vec2| {
        let height = settings.map.ground_height(point) + LINE_LIFT;
        Vec3::new(point.x, height, point.y)
    };
    let color = Color::srgb(0.3, 0.9, 1.0);
    for front in drawn.into_iter().chain(standing) {
        gizmos.line(lift(front.start()), lift(front.end()), color);
        let middle = lift(front.middle());
        let ahead = front.facing() * ARROW_LENGTH;
        gizmos
            .arrow(middle, middle + Vec3::new(ahead.x, 0.0, ahead.y), color)
            .with_tip_length(ARROW_HEAD);
    }
}
