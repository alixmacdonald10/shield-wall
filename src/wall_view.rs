//! Draws the front of a wall, which way it faces and the shields of its soldiers.

use bevy::prelude::*;

use crate::{
    battle_view::BattleLines,
    control::RightDrag,
    knockback::Knocked,
    map::BODY_RADIUS,
    settings::Settings,
    shields::shields_of,
    soldier::{SOLDIER_HEIGHT, Selected, Soldier},
    wall::{Front, InWall, MIN_WALL, Wall},
};

/// The length of the facing arrow and of its head, in tiles. It reaches past the boxes that hide it.
const ARROW_LENGTH: f32 = 2.2;
const ARROW_HEAD: f32 = 0.6;
/// Lifts the lines off the ground, so that the tile does not cover them.
const LINE_LIFT: f32 = 0.05;
/// Half of the width of the line that shows a shield, in tiles.
const SHIELD_HALF_WIDTH: f32 = 0.24;

/// Shows a shield at the front of each soldier who has one, white when their column is braced.
pub fn show_shields(
    settings: Res<Settings>,
    walls: Query<&Wall>,
    soldiers: Query<(&Soldier, Option<&InWall>, Has<Knocked>)>,
    mut gizmos: Gizmos<BattleLines>,
) {
    let ranks = soldiers
        .iter()
        .map(|(soldier, in_wall, in_air)| (soldier.position, in_wall, in_air));
    let covers = shields_of(ranks, &walls, settings.wall.spacing);
    for ((soldier, ..), cover) in soldiers.iter().zip(covers) {
        let Some(cover) = cover else {
            continue;
        };
        let height = settings.map.ground_height(soldier.position) + SOLDIER_HEIGHT;
        let middle = soldier.position + cover.facing * BODY_RADIUS;
        let half = cover.facing.perp() * SHIELD_HALF_WIDTH;
        let color = if cover.braced() {
            Color::WHITE
        } else {
            Color::srgb(0.15, 0.4, 1.0)
        };
        gizmos.line(
            Vec3::new(middle.x - half.x, height, middle.y - half.y),
            Vec3::new(middle.x + half.x, height, middle.y + half.y),
            color,
        );
    }
}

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
