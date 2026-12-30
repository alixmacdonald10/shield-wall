//! Draws the giants, the fan of a swing, the thrusts of the soldiers, the splash of a drowned
//! soldier, the health and stamina bars, the ring round a target and the end of the battle.

use std::{f32::consts::FRAC_PI_2, iter};

use bevy::prelude::*;

use crate::{
    attack::{Attacking, Following},
    battle::{Health, Outcome, Reload, nearest_in_reach, outcome},
    giant::{Act, GIANT_HEIGHT, GIANT_RADIUS, Giant, SWING_HALF_ANGLE, giant_centre},
    knockback::Splash,
    settings::Settings,
    soldier::{SOLDIER_HEIGHT, Selected, Soldier},
    stamina::Stamina,
    wall::InWall,
};

/// Lifts what lies on the ground, so that the tile does not cover it.
const GROUND_LIFT: f32 = 0.05;
/// A health bar, in tiles: its length for a soldier and a giant, and its height above the box.
const SOLDIER_BAR: f32 = 0.6;
const GIANT_BAR: f32 = 1.4;
const BAR_GAP: f32 = 0.25;
/// How far the stamina bar sits under the health bar, as a part of the distance to the camera, so
/// that the gap on the screen is the same at every zoom.
const STAMINA_DROP: f32 = 0.006;
const TARGET_RADIUS: f32 = GIANT_RADIUS + 0.35;
/// The seconds that the thrust of a hit stays on the screen.
const STAB_SECONDS: f32 = 0.2;
/// How far a thrust rises on its way, in tiles.
const STAB_RISE: f32 = 0.5;
/// The number of straight lines in the round edge of a fan.
const FAN_STEPS: u16 = 12;
/// The seconds that a splash stays, and how wide its ring gets, in tiles.
const SPLASH_SECONDS: f32 = 1.0;
const SPLASH_RADIUS: f32 = 0.8;

/// The lines of the battle. They are thick, and show in front of the boxes.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct BattleLines;

#[derive(Component)]
pub struct EndText;

pub fn spawn_end_text(mut commands: Commands) {
    commands.spawn((
        EndText,
        Text::default(),
        TextFont {
            font_size: FontSize::Px(56.0),
            ..default()
        },
        TextLayout::justify(Justify::Center),
        Node {
            position_type: PositionType::Absolute,
            top: Val::Percent(20.0),
            width: Val::Percent(100.0),
            ..default()
        },
        Visibility::Hidden,
    ));
}

/// Gives each new giant its box, with a face on the front.
pub fn dress_giants(
    mut commands: Commands,
    new_giants: Query<Entity, Added<Giant>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if new_giants.is_empty() {
        return;
    }
    let body = meshes.add(Cuboid::new(
        2.0 * GIANT_RADIUS,
        GIANT_HEIGHT,
        2.0 * GIANT_RADIUS,
    ));
    let skin = materials.add(StandardMaterial {
        base_color: Color::srgb(0.55, 0.52, 0.62),
        perceptual_roughness: 0.9,
        ..default()
    });
    // It juts out at the top, so that it shows from above whichever way the giant is turned.
    let face = meshes.add(Cuboid::new(1.4 * GIANT_RADIUS, 0.4, 0.4));
    let dark = materials.add(StandardMaterial {
        base_color: Color::srgb(0.16, 0.11, 0.13),
        perceptual_roughness: 0.9,
        ..default()
    });
    for giant in &new_giants {
        commands
            .entity(giant)
            .insert((Mesh3d(body.clone()), MeshMaterial3d(skin.clone())))
            .with_child((
                Mesh3d(face.clone()),
                MeshMaterial3d(dark.clone()),
                // A look turns the negative Z of a box to the front.
                Transform::from_xyz(0.0, GIANT_HEIGHT / 2.0, -GIANT_RADIUS),
            ));
    }
}

pub fn place_giants(settings: Res<Settings>, mut giants: Query<(&Giant, &mut Transform)>) {
    for (giant, mut transform) in &mut giants {
        transform.translation = giant_centre(&settings.map, giant.position);
        transform.look_to(Vec3::new(giant.facing.x, 0.0, giant.facing.y), Vec3::Y);
    }
}

/// The corners of the fan that a swing covers, from the giant and back to it.
fn fan_outline(from: Vec2, facing: Vec2, reach: f32) -> Vec<Vec2> {
    let edge = (0..=FAN_STEPS).map(|step| {
        let part = f32::from(step) / f32::from(FAN_STEPS);
        let turn = Vec2::from_angle(SWING_HALF_ANGLE * (2.0 * part - 1.0));
        from + turn.rotate(facing) * reach
    });
    iter::once(from)
        .chain(edge)
        .chain(iter::once(from))
        .collect()
}

/// Shows the fan of each giant that winds up a swing. It shows over the soldiers who stand in it.
pub fn show_swings(
    settings: Res<Settings>,
    giants: Query<&Giant>,
    mut gizmos: Gizmos<BattleLines>,
) {
    for giant in &giants {
        if !matches!(giant.act, Act::WindingUp { .. }) {
            continue;
        }
        let height = settings.map.ground_height(giant.position) + GROUND_LIFT;
        let points = fan_outline(giant.position, giant.facing, settings.giants.reach);
        gizmos.linestrip(
            points
                .into_iter()
                .map(|point| Vec3::new(point.x, height, point.y)),
            Color::srgb(1.0, 0.1, 0.05),
        );
    }
}

/// Shows a thrust from each soldier who has just hit a giant, red for a hit from behind.
pub fn show_stabs(
    settings: Res<Settings>,
    soldiers: Query<(&Soldier, &Reload)>,
    giants: Query<&Giant>,
    mut gizmos: Gizmos<BattleLines>,
) {
    // A hit starts the wait for the next one, so a long wait means a fresh hit.
    let fresh = settings.warband.hit_seconds - STAB_SECONDS;
    for (soldier, reload) in &soldiers {
        if reload.0 <= fresh {
            continue;
        }
        let at = soldier.position;
        let Some(giant) = nearest_in_reach(at, giants.iter().map(|g| (g.position, g))) else {
            continue;
        };
        let color = if giant.behind(at) {
            Color::srgb(1.0, 0.35, 0.0)
        } else {
            Color::srgb(1.0, 0.95, 0.6)
        };
        // Over the shield and into the giant. A line that stops at its side is too short to see.
        let height = settings.map.ground_height(at) + SOLDIER_HEIGHT;
        gizmos.line(
            Vec3::new(at.x, height, at.y),
            Vec3::new(giant.position.x, height + STAB_RISE, giant.position.y),
            color,
        );
    }
}

/// Shows rings that grow where a soldier went under.
pub fn show_splashes(
    mut commands: Commands,
    time: Res<Time>,
    settings: Res<Settings>,
    mut splashes: Query<(Entity, &mut Splash)>,
    mut gizmos: Gizmos<BattleLines>,
) {
    for (id, mut splash) in &mut splashes {
        splash.age += time.delta_secs();
        if splash.age > SPLASH_SECONDS {
            commands.entity(id).despawn();
            continue;
        }
        let height = settings.map.ground_height(splash.at) + GROUND_LIFT;
        let centre = Isometry3d::new(
            Vec3::new(splash.at.x, height, splash.at.y),
            Quat::from_rotation_x(FRAC_PI_2),
        );
        let radius = SPLASH_RADIUS * splash.age / SPLASH_SECONDS;
        for ring in [radius, radius / 2.0] {
            gizmos.circle(centre, ring + 0.15, Color::srgb(0.85, 0.95, 1.0));
        }
    }
}

/// Shows a bar over each soldier and giant who is hurt.
pub fn show_health(
    settings: Res<Settings>,
    soldiers: Query<(&Soldier, &Health)>,
    giants: Query<(&Giant, &Health)>,
    camera: Single<&GlobalTransform, With<Camera3d>>,
    mut gizmos: Gizmos<BattleLines>,
) {
    // Across the screen, however the camera is turned.
    let across = camera.right();
    let soldiers = soldiers
        .iter()
        .map(|(soldier, health)| (soldier.position, SOLDIER_HEIGHT, SOLDIER_BAR, health));
    let giants = giants
        .iter()
        .map(|(giant, health)| (giant.position, GIANT_HEIGHT, GIANT_BAR, health));
    for (position, height, length, health) in soldiers.chain(giants) {
        if health.left >= health.full {
            continue;
        }
        let top = settings.map.ground_height(position) + height + BAR_GAP;
        draw_bar(
            &mut gizmos,
            Vec3::new(position.x, top, position.y),
            across * length,
            health.left / health.full,
            [Color::srgb(0.2, 0.95, 0.2), Color::srgb(0.25, 0.0, 0.0)],
        );
    }
}

/// Shows a bar under the health bar of each soldier whose stamina is not full, orange for one who is
/// tired.
pub fn show_stamina(
    settings: Res<Settings>,
    soldiers: Query<(&Soldier, &Stamina)>,
    camera: Single<&GlobalTransform, With<Camera3d>>,
    mut gizmos: Gizmos<BattleLines>,
) {
    let (across, up) = (camera.right(), camera.up());
    for (soldier, stamina) in &soldiers {
        if stamina.spent <= 0.0 {
            continue;
        }
        let position = soldier.position;
        let top = settings.map.ground_height(position) + SOLDIER_HEIGHT + BAR_GAP;
        let health_bar = Vec3::new(position.x, top, position.y);
        // Down the screen, not down in the world, where a tilted camera shows less of it.
        let drop = up * (camera.translation().distance(health_bar) * STAMINA_DROP);
        let color = if stamina.tired {
            Color::srgb(1.0, 0.55, 0.0)
        } else {
            Color::srgb(0.35, 0.75, 1.0)
        };
        draw_bar(
            &mut gizmos,
            health_bar - drop,
            across * SOLDIER_BAR,
            1.0 - stamina.spent,
            [color, Color::srgb(0.05, 0.08, 0.2)],
        );
    }
}

/// A bar with its middle at `middle`, as long and as turned as `along`, filled to `part`.
fn draw_bar(
    gizmos: &mut Gizmos<BattleLines>,
    middle: Vec3,
    along: Vec3,
    part: f32,
    [filled, empty]: [Color; 2],
) {
    let start = middle - along / 2.0;
    let turning_point = start + along * part.clamp(0.0, 1.0);
    gizmos.line(start, turning_point, filled);
    gizmos.line(turning_point, start + along, empty);
}

/// Rings each giant that a selected soldier attacks, alone or in a wall.
pub fn ring_targets(
    settings: Res<Settings>,
    selected: Query<(Option<&Attacking>, Option<&InWall>), With<Selected>>,
    walls: Query<&Following>,
    giants: Query<&Giant>,
    mut gizmos: Gizmos<BattleLines>,
) {
    let mut targets: Vec<Entity> = selected
        .iter()
        .filter_map(|(alone, member)| {
            let of_wall = || walls.get(member?.wall).ok().map(|order| order.0);
            alone.map(|order| order.0).or_else(of_wall)
        })
        .collect();
    targets.sort_unstable();
    targets.dedup();
    for giant in targets
        .into_iter()
        .filter_map(|giant| giants.get(giant).ok())
    {
        let height = settings.map.ground_height(giant.position) + GROUND_LIFT;
        gizmos.circle(
            Isometry3d::new(
                Vec3::new(giant.position.x, height, giant.position.y),
                Quat::from_rotation_x(FRAC_PI_2),
            ),
            TARGET_RADIUS,
            Color::srgb(1.0, 0.1, 0.1),
        );
    }
}

/// Says who won, once one side is dead.
pub fn show_outcome(
    soldiers: Query<(), With<Soldier>>,
    giants: Query<(), With<Giant>>,
    end: Single<(&mut Text, &mut Visibility), With<EndText>>,
) {
    let (mut text, mut visibility) = end.into_inner();
    let Some(ended) = outcome(soldiers.iter().count(), giants.iter().count()) else {
        *visibility = Visibility::Hidden;
        return;
    };
    if *visibility == Visibility::Hidden {
        info!(outcome = ?ended, "the battle ends");
    }
    let title = match ended {
        Outcome::Victory => "Victory",
        Outcome::Defeat => "Defeat",
    };
    text.0 = format!("{title}\nPress R to restart");
    *visibility = Visibility::Inherited;
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::up_the_screen(Vec2::NEG_Y)]
    #[case::to_the_right(Vec2::X)]
    #[case::at_a_slant(Vec2::new(-0.6, 0.8))]
    fn the_fan_shows_the_ground_that_the_swing_covers(#[case] facing: Vec2) {
        let from = Vec2::new(3.0, -2.0);

        let outline = fan_outline(from, facing, 2.0);

        assert_eq!(outline.first(), Some(&from));
        assert_eq!(outline.last(), Some(&from));
        let edge = &outline[1..outline.len() - 1];
        let turns: Vec<f32> = edge
            .iter()
            .map(|point| facing.angle_to(*point - from))
            .collect();
        assert!(
            edge.iter()
                .all(|point| (point.distance(from) - 2.0).abs() < 1e-4)
        );
        assert!(
            turns
                .iter()
                .all(|turn| turn.abs() <= SWING_HALF_ANGLE + 1e-4)
        );
        assert!((turns[0] + SWING_HALF_ANGLE).abs() < 1e-4, "{turns:?}");
        assert!(
            (turns[turns.len() - 1] - SWING_HALF_ANGLE).abs() < 1e-4,
            "{turns:?}"
        );
    }
}
