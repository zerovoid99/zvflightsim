// Bevy systems routinely exceed clippy's type-complexity and argument-count
// thresholds.
#![allow(clippy::type_complexity, clippy::too_many_arguments)]
// Release builds on Windows are GUI apps (no console window); logs still go
// to stderr when started from a terminal on other platforms.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod aircraft;
mod airports;
mod audio;
mod camera;
mod earth;
mod fdm;
mod geo;
mod hud;
mod input;
mod instruments;
mod menu;
mod noise;
mod paths;
mod sim;
mod startup;
mod terrain;
mod ui_kit;
mod weather;
mod world;

use bevy::light::CascadeShadowConfigBuilder;
use bevy::math::DVec3;
use bevy::prelude::*;

use std::sync::Arc;

use airports::{Airports, StartLocation};
use terrain::{TerrainConfig, TerrainData};

fn main() {
    // Data needed before the first frame: the runway database (downloaded
    // once, then cached) decides the start position and terrain flattening.
    let airport_db = airports::load_db();
    let start = StartLocation::from_env(&airport_db);
    info!("start: {}", start.label);
    let terrain = TerrainData {
        source: Arc::new(terrain::TileSource::new(TerrainConfig::load(), paths::cache_dir().join("tiles"))),
        airports: airport_db.clone(),
    };
    // Make sure the ground under the start position is known before the
    // flight model needs it (offline: falls back to the runway elevation).
    if let Err(e) = terrain.height_blocking(start.position.lat.to_degrees(), start.position.lon.to_degrees()) {
        warn!("elevation data unavailable at start: {e:#}");
    }

    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "ZV Flight Sim".into(),
                        // Shown by `startup::StartupPlugin` once the first
                        // complete frame is ready.
                        visible: false,
                        resolution: window_size(),
                        // Below this the HUD no longer fits around the view.
                        resize_constraints: bevy::window::WindowResizeConstraints {
                            min_width: 800.0,
                            min_height: 500.0,
                            ..default()
                        },
                        ..default()
                    }),
                    ..default()
                })
                .set(AssetPlugin {
                    file_path: paths::assets_dir().to_string_lossy().into_owned(),
                    ..default()
                }),
        )
        .insert_resource(Airports(airport_db))
        .insert_resource(weather::Weather::from_env(&start))
        .insert_resource(start)
        .insert_resource(terrain)
        .insert_resource(ClearColor(Color::srgb(0.53, 0.70, 0.92)))
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.75, 0.82, 1.0),
            // Sky fill light; matched to Exposure::SUNLIGHT on the camera.
            brightness: 12_000.0,
            ..default()
        })
        .add_plugins((
            world::WorldPlugin,
            earth::EarthPlugin,
            airports::AirportsPlugin,
            terrain::TerrainPlugin,
            weather::WeatherPlugin,
            audio::SimAudioPlugin,
            sim::SimPlugin,
            aircraft::AircraftPlugin,
            input::InputPlugin,
            camera::CameraPlugin,
            hud::HudPlugin,
            instruments::InstrumentsPlugin,
            ui_kit::UiKitPlugin,
            menu::MenuPlugin,
            startup::StartupPlugin,
        ))
        .add_systems(Startup, spawn_sun)
        .add_systems(Update, aim_sun)
        .run();
}

/// Mid-morning sun over the start airport, re-aimed whenever the flight
/// moves to another airport. Render space keeps ECEF axes, so the light's
/// rotation is expressed in ECEF too.
fn spawn_sun(mut commands: Commands) {
    commands.spawn((
        DirectionalLight {
            illuminance: light_consts::lux::RAW_SUNLIGHT,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::default(),
        CascadeShadowConfigBuilder {
            first_cascade_far_bound: 25.0,
            maximum_distance: 600.0,
            ..default()
        }
        .build(),
    ));
}

fn aim_sun(start: Res<StartLocation>, mut sun: Query<&mut Transform, With<DirectionalLight>>) {
    if !start.is_changed() {
        return;
    }
    let (elevation, azimuth) = (50f64.to_radians(), 80f64.to_radians());
    let ned = start.position.ned_to_ecef();
    let to_sun = ned * DVec3::new(elevation.cos() * azimuth.cos(), elevation.cos() * azimuth.sin(), -elevation.sin());
    let up = start.position.up();
    for mut t in &mut sun {
        *t = Transform::default().looking_to(-to_sun.as_vec3(), up.as_vec3());
    }
}

/// `ZV_WINDOW=<width>x<height>` sets the window size in logical pixels
/// (handy to check the interface at other sizes); default 1280x720.
fn window_size() -> bevy::window::WindowResolution {
    std::env::var("ZV_WINDOW")
        .ok()
        .and_then(|v| {
            let (w, h) = v.split_once(['x', 'X'])?;
            Some((w.trim().parse::<u32>().ok()?, h.trim().parse::<u32>().ok()?))
        })
        .filter(|&(w, h)| (800..=7680).contains(&w) && (500..=4320).contains(&h))
        .map(|(w, h)| bevy::window::WindowResolution::new(w, h))
        .unwrap_or_default()
}
