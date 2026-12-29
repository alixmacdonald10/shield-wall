mod camera;
mod control;
mod error;
mod map;
mod map_view;
mod movement;
mod route;
mod settings;
mod soldier;
mod soldier_view;
mod spots;
mod wall;
mod wall_view;

use std::path::Path;

use bevy::prelude::*;

use crate::{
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
        .add_plugins(movement::MovementPlugin)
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
            ),
        )
        .add_systems(
            Update,
            (
                settings::reload_settings,
                map_view::spawn_map.run_if(resource_changed::<Settings>),
                soldier::spawn_warband.run_if(resource_changed::<Settings>),
                camera::control_camera,
                control::track_drag,
                control::track_right_drag,
                control::select,
                control::cancel,
                control::order,
                soldier_view::dress_soldiers,
                soldier_view::place_soldiers,
                soldier_view::ring_selected,
                wall_view::show_walls,
                soldier_view::show_drag_box,
            )
                .chain(),
        )
        .run()
}
