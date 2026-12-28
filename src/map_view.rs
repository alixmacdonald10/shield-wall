use bevy::prelude::*;

use crate::{map::Tile, settings::Settings};

const TILE_SIDE: f32 = 0.96;
const TILE_DEPTH: f32 = 0.5;

#[derive(Component)]
pub struct TileView;

/// The height of the ground on a tile. Water and bog sit lower than grass.
#[must_use]
pub fn tile_top(tile: Tile) -> f32 {
    match tile {
        Tile::Grass => 0.0,
        Tile::Bog => -0.08,
        Tile::DeepWater => -0.3,
        Tile::Ford => -0.15,
    }
}

pub fn spawn_light(mut commands: Commands, mut ambient: ResMut<GlobalAmbientLight>) {
    ambient.brightness = 250.0;
    commands.spawn((
        DirectionalLight {
            illuminance: 6_000.0,
            ..default()
        },
        Transform::from_xyz(8.0, 20.0, 12.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

/// Replaces the drawn tiles with the tiles of the current settings.
pub fn spawn_map(
    mut commands: Commands,
    settings: Res<Settings>,
    old_tiles: Query<Entity, With<TileView>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for tile in &old_tiles {
        commands.entity(tile).despawn();
    }

    let mesh = meshes.add(Cuboid::new(TILE_SIDE, TILE_DEPTH, TILE_SIDE));
    let mut material = |red, green, blue| {
        materials.add(StandardMaterial {
            base_color: Color::srgb(red, green, blue),
            perceptual_roughness: 1.0,
            ..default()
        })
    };
    let grass = material(0.32, 0.52, 0.22);
    let bog = material(0.30, 0.24, 0.14);
    let deep_water = material(0.07, 0.19, 0.42);
    let ford = material(0.42, 0.66, 0.74);

    for (centre, tile) in settings.map.tiles() {
        let material = match tile {
            Tile::Grass => &grass,
            Tile::Bog => &bog,
            Tile::DeepWater => &deep_water,
            Tile::Ford => &ford,
        };
        let top = tile_top(tile);
        commands.spawn((
            TileView,
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_xyz(centre.x, top - TILE_DEPTH / 2.0, centre.y),
        ));
    }
}
