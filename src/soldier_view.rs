//! Draws the soldiers, a ring under each selected one and the box of a drag.

use std::f32::consts::FRAC_PI_2;

use bevy::prelude::*;

use crate::{
    control::Drag,
    map_view::tile_top,
    settings::Settings,
    soldier::{SOLDIER_HEIGHT, Selected, Soldier},
};

const SOLDIER_WIDTH: f32 = 0.5;
const RING_RADIUS: f32 = 0.42;
/// Lifts the ring off the ground, so that the tile does not cover it.
const RING_LIFT: f32 = 0.03;

#[derive(Component)]
pub struct DragBox;

pub fn spawn_drag_box(mut commands: Commands) {
    commands.spawn((
        DragBox,
        Node {
            position_type: PositionType::Absolute,
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BorderColor::all(Color::WHITE),
        BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.1)),
        Visibility::Hidden,
    ));
}

/// Gives each new soldier its box.
pub fn dress_soldiers(
    mut commands: Commands,
    new_soldiers: Query<Entity, Added<Soldier>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if new_soldiers.is_empty() {
        return;
    }
    let mesh = meshes.add(Cuboid::new(SOLDIER_WIDTH, SOLDIER_HEIGHT, SOLDIER_WIDTH));
    let material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.75, 0.16, 0.14),
        perceptual_roughness: 0.8,
        ..default()
    });
    for soldier in &new_soldiers {
        commands
            .entity(soldier)
            .insert((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
    }
}

pub fn place_soldiers(settings: Res<Settings>, mut soldiers: Query<(&Soldier, &mut Transform)>) {
    for (soldier, mut transform) in &mut soldiers {
        let ground = ground_at(&settings, soldier.position);
        transform.translation = Vec3::new(
            soldier.position.x,
            ground + SOLDIER_HEIGHT / 2.0,
            soldier.position.y,
        );
    }
}

pub fn ring_selected(
    settings: Res<Settings>,
    selected: Query<&Soldier, With<Selected>>,
    mut gizmos: Gizmos,
) {
    let flat = Quat::from_rotation_x(FRAC_PI_2);
    for soldier in &selected {
        let height = ground_at(&settings, soldier.position) + RING_LIFT;
        let centre = Vec3::new(soldier.position.x, height, soldier.position.y);
        gizmos.circle(
            Isometry3d::new(centre, flat),
            RING_RADIUS,
            Color::srgb(1.0, 0.9, 0.2),
        );
    }
}

pub fn show_drag_box(drag: Res<Drag>, frame: Single<(&mut Node, &mut Visibility), With<DragBox>>) {
    let (mut node, mut visibility) = frame.into_inner();
    let Some(area) = drag.area() else {
        *visibility = Visibility::Hidden;
        return;
    };
    node.left = Val::Px(area.min.x);
    node.top = Val::Px(area.min.y);
    node.width = Val::Px(area.width());
    node.height = Val::Px(area.height());
    *visibility = Visibility::Inherited;
}

fn ground_at(settings: &Settings, point: Vec2) -> f32 {
    settings.map.tile_at(point).map_or(0.0, tile_top)
}
