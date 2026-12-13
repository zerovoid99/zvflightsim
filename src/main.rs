// Bevy system queries routinely exceed clippy's type-complexity threshold.
#![allow(clippy::type_complexity)]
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
mod noise;
mod paths;
mod sim;
mod startup;
mod terrain;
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
            startup::StartupPlugin,
        ))
        .add_systems(Startup, spawn_sun)
        .run();
}

/// Fixed mid-morning sun over the start airport. Render space keeps ECEF
/// axes, so the light's rotation is expressed in ECEF too.
fn spawn_sun(mut commands: Commands, start: Res<StartLocation>) {
    let (elevation, azimuth) = (50f64.to_radians(), 80f64.to_radians());
    let ned = start.position.ned_to_ecef();
    let to_sun = ned * DVec3::new(elevation.cos() * azimuth.cos(), elevation.cos() * azimuth.sin(), -elevation.sin());
    let up = start.position.up();
    commands.spawn((
        DirectionalLight {
            illuminance: light_consts::lux::RAW_SUNLIGHT,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::default().looking_to(-to_sun.as_vec3(), up.as_vec3()),
        CascadeShadowConfigBuilder {
            first_cascade_far_bound: 25.0,
            maximum_distance: 600.0,
            ..default()
        }
        .build(),
    ));
}

