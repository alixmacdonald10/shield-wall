mod camera;
mod error;
mod map;
mod map_view;
mod settings;

use std::path::Path;

use bevy::prelude::*;

use crate::settings::{Settings, SettingsPath};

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
        .insert_resource(SettingsPath(path))
        .insert_resource(settings)
        .add_systems(Startup, (camera::spawn_camera, map_view::spawn_light))
        .add_systems(
            Update,
            (
                settings::reload_settings,
                map_view::spawn_map.run_if(resource_changed::<Settings>),
                camera::control_camera,
            )
                .chain(),
        )
        .run()
}
