mod attack;
mod battle;
mod battle_view;
mod camera;
mod control;
mod error;
mod giant;
mod knockback;
mod map;
mod map_view;
mod movement;
mod rotation;
mod route;
mod settings;
mod shields;
mod soldier;
mod soldier_view;
mod spots;
mod stamina;
mod wall;
mod wall_view;

use std::path::Path;

use bevy::{gizmos::config::GizmoLineConfig, prelude::*};

use crate::{
    battle_view::BattleLines,
    control::{Drag, RightDrag},
    settings::{Settings, SettingsPath},
};

fn main() -> AppExit {
    // shortcut: the path is set at build time, so the binary runs only from this checkout. Look next to the binary if the demo is ever shared.
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("settings.toml");
    let settings = match Settings::load(&path) {
        Ok(settings) => settings,
        Err(error) => {
            // The Bevy logger does not run yet.
            eprintln!("error {}: {error}", error.code() as u32);
            return AppExit::error();
        }
    };

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Shield Wall".into(),
                ..default()
            }),
            ..default()
        }))
        .add_plugins((movement::MovementPlugin, battle::BattlePlugin))
        // Over the boxes, which would hide a health bar or a ring.
        .insert_gizmo_config(
            BattleLines,
            GizmoConfig {
                line: GizmoLineConfig {
                    width: 4.0,
                    ..default()
                },
                depth_bias: -1.0,
                ..default()
            },
        )
        .insert_resource(SettingsPath(path))
        .insert_resource(settings)
        .init_resource::<Drag>()
        .init_resource::<RightDrag>()
        .add_systems(
            Startup,
            (
                camera::spawn_camera,
                map_view::spawn_light,
                soldier_view::spawn_drag_box,
                battle_view::spawn_end_text,
            ),
        )
        .add_systems(
            Update,
            (
                (
                    settings::reload_settings,
                    map_view::spawn_map.run_if(resource_changed::<Settings>),
                    soldier::spawn_warband.run_if(resource_changed::<Settings>),
                    giant::spawn_giants.run_if(resource_changed::<Settings>),
                )
                    .chain(),
                (camera::control_camera, control::input_systems()).chain(),
                (
                    soldier_view::dress_soldiers,
                    soldier_view::place_soldiers,
                    soldier_view::ring_selected,
                    battle_view::dress_giants,
                    battle_view::place_giants,
                    battle_view::show_swings,
                    battle_view::show_stabs,
                    battle_view::show_splashes,
                    battle_view::show_health,
                    battle_view::show_stamina,
                    battle_view::ring_targets,
                    battle_view::show_outcome,
                    wall_view::show_walls,
                    wall_view::show_shields,
                    soldier_view::show_drag_box,
                )
                    .chain(),
            )
                .chain(),
        )
        .run()
}
