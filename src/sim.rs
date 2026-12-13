//! Runs the flight model on Bevy's fixed timestep and interpolates the
//! rendered aircraft between the last two FDM states.

use std::sync::Mutex;

use bevy::math::DVec3;
use bevy::prelude::*;

use crate::aircraft::{AircraftDef, PlayerAircraft, spawn_aircraft};
use crate::airports::StartLocation;
use crate::terrain::TerrainData;
use crate::weather::Weather;
use crate::fdm::{AircraftState, FlightModel, InitialState, JsbsimModel};
use crate::geo::body_to_ecef;
use crate::input::PilotControls;
use crate::world::{WorldPos, WorldRot};

pub const FDM_HZ: f64 = 120.0;

#[derive(Resource)]
pub struct Sim {
    model: Mutex<Box<dyn FlightModel>>,
    pub prev: AircraftState,
    pub curr: AircraftState,
    pub eyepoint: DVec3,
    pub paused: bool,
    pub error: Option<String>,
}

impl Sim {
    pub fn reset(&mut self, init: &InitialState) {
        let model = self.model.get_mut().unwrap();
        match model.reset(init) {
            Ok(()) => {
                self.curr = model.state();
                self.eyepoint = model.eyepoint();
                self.prev = self.curr;
                self.error = None;
            }
            Err(e) => self.fail(format!("{e:#}")),
        }
    }

    fn fail(&mut self, msg: String) {
        error!("flight model: {msg}");
        self.error = Some(msg);
        self.paused = true;
    }
}

/// Systems that move the rendered aircraft; the camera follows after them.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SyncAircraft;

/// Request to put the aircraft back at the start position.
#[derive(Message)]
pub struct ResetFlight;

/// Whether flights start lined up on the runway or in the air above it.
/// `ZV_START=air` picks the air start for the first flight.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartMode {
    pub airborne: bool,
}

impl StartMode {
    fn from_env() -> Self {
        Self { airborne: std::env::var("ZV_START").as_deref() == Ok("air") }
    }
}

pub struct SimPlugin;

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_hz(FDM_HZ))
            .add_message::<ResetFlight>()
            .insert_resource(StartMode::from_env())
            .add_systems(Startup, setup_sim)
            .add_systems(FixedUpdate, step_fdm)
            .add_systems(Update, (handle_reset, sync_aircraft).chain().in_set(SyncAircraft));
    }
}

/// Where flights start: lined up on the start runway, or airborne 3000 ft
/// above it at 100 kt.
pub fn start_state(start: &StartLocation, mode: StartMode) -> InitialState {
    let mut pos = start.position;
    let airborne = mode.airborne;
    if airborne {
        pos.height += 3000.0 * crate::geo::FT_TO_M;
    }
    InitialState {
        position: pos,
        terrain_height: start.ground,
        heading_rad: start.heading_rad,
        airspeed_kts: if airborne { 100.0 } else { 0.0 },
        engine_running: true,
    }
}

/// Controls matching the start state (cruise power and no parking brake
/// when starting in the air).
pub fn start_controls(init: &InitialState) -> crate::fdm::Controls {
    let mut c = crate::fdm::Controls::default();
    if init.airspeed_kts > 0.0 {
        c.parking_brake = false;
        c.throttle = 0.7;
    }
    c
}

/// Aircraft to fly: `ZV_AIRCRAFT`, else the C182 when its model is
/// installed, else the C172P.
pub fn aircraft_id() -> String {
    std::env::var("ZV_AIRCRAFT").unwrap_or_else(|_| {
        let c182 = crate::paths::assets_dir().join("aircraft/c182/aircraft.toml");
        if c182.is_file() { "c182".into() } else { "c172p".into() }
    })
}

pub fn setup_sim(
    mut commands: Commands,
    start: Res<StartLocation>,
    mode: Res<StartMode>,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let assets = crate::paths::assets_dir();
    let id = aircraft_id();
    let def = AircraftDef::load(&assets, &id).unwrap_or_else(|e| panic!("aircraft '{id}': {e:#}"));
    let root = JsbsimModel::default_root();
    let model = JsbsimModel::load(&root, &def.fdm)
        .unwrap_or_else(|e| panic!("cannot start JSBSim from {}: {e:#}", root.display()));
    let eyepoint = model.eyepoint();
    let mut sim = Sim {
        model: Mutex::new(Box::new(model)),
        prev: AircraftState::default(),
        curr: AircraftState::default(),
        eyepoint,
        paused: false,
        error: None,
    };
    let init = start_state(&start, *mode);
    sim.reset(&init);
    commands.insert_resource(sim);
    commands.insert_resource(PilotControls(start_controls(&init)));
    spawn_aircraft(&mut commands, &def, &assets, &asset_server, &mut meshes, &mut materials);
    commands.insert_resource(def);
}

fn step_fdm(
    mut sim: ResMut<Sim>,
    controls: Res<PilotControls>,
    time: Res<Time<Fixed>>,
    terrain: Res<TerrainData>,
    weather: Res<Weather>,
) {
    if sim.paused {
        return;
    }
    let dt = time.delta_secs_f64();
    let atmosphere = weather.atmosphere(sim.curr.altitude_msl - weather.station_elevation);
    // Ground under the aircraft from the elevation data in memory; JSBSim
    // keeps the previous value if the tile is not loaded yet.
    let ground = terrain.height_now(sim.curr.lat.to_degrees(), sim.curr.lon.to_degrees());
    let result = {
        let model = sim.model.get_mut().unwrap();
        model.set_atmosphere(&atmosphere);
        model.step(dt, &controls.0, ground).map(|()| model.state())
    };
    match result {
        Ok(state) => {
            sim.prev = sim.curr;
            sim.curr = state;
        }
        Err(e) => sim.fail(format!("{e:#}")),
    }
}

fn handle_reset(
    mut events: MessageReader<ResetFlight>,
    mut sim: ResMut<Sim>,
    mut controls: ResMut<PilotControls>,
    start: Res<StartLocation>,
    mode: Res<StartMode>,
) {
    if events.read().last().is_some() {
        let init = start_state(&start, *mode);
        controls.0 = start_controls(&init);
        sim.reset(&init);
        sim.paused = false;
    }
}

fn sync_aircraft(
    sim: Res<Sim>,
    time: Res<Time<Fixed>>,
    mut aircraft: Query<(&mut WorldPos, &mut WorldRot), With<PlayerAircraft>>,
) {
    let alpha = if sim.paused { 1.0 } else { time.overstep_fraction_f64() };
    let (a, b) = (sim.prev, sim.curr);
    let pos = a.geodetic().to_ecef().lerp(b.geodetic().to_ecef(), alpha);
    let rot_a = body_to_ecef(a.geodetic(), a.phi, a.theta, a.psi);
    let rot_b = body_to_ecef(b.geodetic(), b.phi, b.theta, b.psi);
    for (mut p, mut r) in &mut aircraft {
        p.0 = pos;
        r.0 = rot_a.slerp(rot_b, alpha);
    }

}
