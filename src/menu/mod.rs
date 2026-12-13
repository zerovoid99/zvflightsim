//! Main menu: a row of cards over a slow orbit of the parked aircraft,
//! shown at launch and on Esc in flight. New Flight picks an airport,
//! runway, start and weather; Resume continues the flight behind the menu
//! or the one saved when the sim was last closed.

pub mod icons;
mod ui;

use std::path::PathBuf;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::ui_widgets::Activate;
use serde::{Deserialize, Serialize};

use crate::airports::{Airports, StartLocation};
use crate::audio::AudioState;
use crate::camera::{CameraMode, HeadLook, Showcase};
use crate::fdm::InitialState;
use crate::geo::Geodetic;
use crate::input::PilotControls;
use crate::instruments::PanelPrefs;
use crate::sim::{Sim, StartMode, start_controls, start_state};
use crate::terrain::TerrainStatus;
use crate::weather::Weather;

#[derive(States, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Screen {
    #[default]
    Menu,
    Flying,
}

/// Orbit speed of the menu camera, rad/s.
const SHOWCASE_RATE: f64 = 0.05;
/// Scenery wait after placing the aircraft: at least this long, then until
/// the ground under the camera has been within `DETAIL_MARGIN` zoom levels
/// of full detail for `QUIET_S`, at most `LOADING_TIMEOUT_S`.
const LOADING_MIN_S: f64 = 1.5;
const DETAIL_MARGIN: u8 = 1;
const QUIET_S: f64 = 0.75;
const LOADING_TIMEOUT_S: f64 = 30.0;
/// How often the flight in progress is written to disk, seconds.
const AUTOSAVE_S: f64 = 20.0;

/// What the menu knows about the flight behind it.
#[derive(Resource, Default)]
pub struct MenuState {
    /// A flight is under way: the menu was opened from it.
    in_flight: bool,
    /// Pause state to restore when going back to that flight.
    was_paused: bool,
    /// Waiting for scenery around a newly placed aircraft.
    loading: Option<Loading>,
    panel: Option<Panel>,
    /// The flight saved when the sim was last closed.
    last: Option<LastFlight>,
}

struct Loading {
    since: f64,
    quiet_since: Option<f64>,
    label: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Panel {
    NewFlight,
    Settings,
}

/// Choices on the New Flight page.
#[derive(Resource, Clone, Default)]
struct Draft {
    airport: String,
    runway: String,
    airborne: bool,
    live_weather: bool,
}

/// What a menu button does when activated.
#[derive(Component, Clone, Debug, PartialEq)]
enum Action {
    Resume,
    OpenNewFlight,
    OpenSettings,
    Quit,
    ClosePanel,
    StartFlight,
    PickAirport(String),
    PickRunway(String),
    Airborne(bool),
    LiveWeather(bool),
    Sound(bool),
    View(CameraMode),
    Overlay(bool),
    Fov(u32),
}

/// Actions from button presses, handled once per frame.
#[derive(Resource, Default)]
struct Actions(Vec<Action>);

/// Where and how the last flight ended, so it can be resumed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LastFlight {
    pub airport: String,
    pub runway: String,
    pub airborne_start: bool,
    pub live_weather: bool,
    pub lat_deg: f64,
    pub lon_deg: f64,
    /// Metres above the ellipsoid, and the ground below.
    pub height_m: f64,
    pub ground_m: f64,
    pub heading_deg: f64,
    pub ias_kts: f64,
}

impl LastFlight {
    fn path() -> PathBuf {
        crate::paths::config_dir().join("last_flight.toml")
    }

    fn load() -> Option<Self> {
        toml::from_str(&std::fs::read_to_string(Self::path()).ok()?).ok()
    }

    fn save(&self) {
        let path = Self::path();
        let result = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, toml::to_string(self).unwrap_or_default()));
        if let Err(e) = result {
            warn!("cannot save {}: {e}", path.display());
        }
    }

    fn capture(sim: &Sim, start: &StartLocation, mode: StartMode, weather: &Weather) -> Option<Self> {
        let s = &sim.curr;
        if sim.error.is_some() || !s.lat.is_finite() || (s.lat == 0.0 && s.lon == 0.0) {
            return None;
        }
        Some(Self {
            airport: start.airport.clone(),
            runway: start.runway.clone(),
            airborne_start: mode.airborne,
            live_weather: weather.is_live(),
            lat_deg: s.lat.to_degrees(),
            lon_deg: s.lon.to_degrees(),
            height_m: s.height,
            ground_m: s.height - s.height_agl,
            heading_deg: s.psi.to_degrees(),
            ias_kts: s.ias_kts,
        })
    }

    /// The saved position and heading; level, and parked on the ground
    /// unless it was flying.
    fn initial_state(&self) -> InitialState {
        let flying = self.ias_kts > 40.0 && self.height_m - self.ground_m > 30.0;
        let height = if flying { self.height_m } else { self.ground_m };
        InitialState {
            position: Geodetic::from_degrees(self.lat_deg, self.lon_deg, height),
            terrain_height: self.ground_m,
            heading_rad: self.heading_deg.to_radians(),
            airspeed_kts: if flying { self.ias_kts } else { 0.0 },
            engine_running: true,
        }
    }
}

pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn build(&self, app: &mut App) {
        // ZV_MENU=off goes straight into the flight (handy for scripts).
        let skip = std::env::var("ZV_MENU").as_deref() == Ok("off");
        app.add_message::<OpenMenu>().insert_state(if skip { Screen::Flying } else { Screen::Menu })
            .insert_resource(MenuState { in_flight: skip, last: LastFlight::load(), ..default() })
            .init_resource::<Draft>()
            .init_resource::<Actions>()
            .init_resource::<ui::MenuAssets>()
            .add_observer(on_activate)
            .add_systems(OnEnter(Screen::Menu), ui::spawn_menu)
            .add_systems(OnExit(Screen::Menu), (ui::despawn_menu, stop_showcase))
            .add_systems(
                Update,
                (
                    hold_and_orbit,
                    menu_keys,
                    run_actions,
                    wait_for_scenery,
                    ui::sync_panel,
                    ui::search,
                    ui::runway_row,
                    ui::mark_selected,
                    ui::loading_text,
                )
                    .chain()
                    .run_if(in_state(Screen::Menu)),
            )
            .add_systems(Update, (open_menu, autosave).run_if(in_state(Screen::Flying)));
    }
}

fn on_activate(ev: On<Activate>, actions: Query<&Action>, mut queue: ResMut<Actions>) {
    if let Ok(a) = actions.get(ev.entity) {
        queue.0.push(a.clone());
    }
}

/// The flight state the menu changes.
#[derive(SystemParam)]
struct Flight<'w> {
    sim: ResMut<'w, Sim>,
    controls: ResMut<'w, PilotControls>,
    start: ResMut<'w, StartLocation>,
    mode: ResMut<'w, StartMode>,
    weather: ResMut<'w, Weather>,
    time: Res<'w, Time>,
}

impl Flight<'_> {
    /// Puts the aircraft at `init` and waits for the scenery there before
    /// handing over to the pilot.
    fn begin(&mut self, menu: &mut MenuState, start: StartLocation, mode: StartMode, live: bool, init: InitialState) {
        let now = self.time.elapsed_secs_f64();
        info!("new flight: {}", start.label);
        self.weather.relocate(start.ground, live, now);
        self.controls.0 = start_controls(&init);
        self.sim.reset(&init);
        self.sim.paused = true;
        menu.loading = Some(Loading { since: now, quiet_since: None, label: start.label.clone() });
        menu.panel = None;
        menu.in_flight = false;
        *self.start = start;
        *self.mode = mode;
    }

    fn snapshot(&self) -> Option<LastFlight> {
        LastFlight::capture(&self.sim, &self.start, *self.mode, &self.weather)
    }
}

/// Keeps the flight frozen and turns the camera around it.
fn hold_and_orbit(mut sim: ResMut<Sim>, time: Res<Time>, mut showcase: ResMut<Showcase>) {
    sim.paused = true;
    let angle = showcase.0.unwrap_or(0.0) + time.delta_secs_f64() * SHOWCASE_RATE;
    showcase.0 = Some(angle % std::f64::consts::TAU);
}

fn stop_showcase(mut showcase: ResMut<Showcase>) {
    showcase.0 = None;
}

fn menu_keys(keys: Res<ButtonInput<KeyCode>>, menu: Res<MenuState>, mut queue: ResMut<Actions>) {
    if !keys.just_pressed(KeyCode::Escape) || menu.loading.is_some() {
        return;
    }
    if menu.panel.is_some() {
        queue.0.push(Action::ClosePanel);
    } else if menu.in_flight {
        queue.0.push(Action::Resume);
    }
}

fn run_actions(
    mut queue: ResMut<Actions>,
    mut menu: ResMut<MenuState>,
    mut draft: ResMut<Draft>,
    mut flight: Flight,
    airports: Res<Airports>,
    mut next: ResMut<NextState<Screen>>,
    mut exit: MessageWriter<AppExit>,
    mut settings: Settings,
) {
    for action in std::mem::take(&mut queue.0) {
        match action {
            Action::Resume if menu.in_flight => {
                flight.sim.paused = menu.was_paused;
                next.set(Screen::Flying);
            }
            Action::Resume => {
                let Some(last) = menu.last.clone() else { continue };
                let start = StartLocation::at(&airports.0, &last.airport, Some(&last.runway))
                    .unwrap_or_else(|| flight.start.clone());
                let mode = StartMode { airborne: last.airborne_start };
                flight.begin(&mut menu, start, mode, last.live_weather, last.initial_state());
            }
            Action::OpenNewFlight => {
                *draft = Draft {
                    airport: flight.start.airport.clone(),
                    runway: flight.start.runway.clone(),
                    airborne: flight.mode.airborne,
                    live_weather: flight.weather.is_live(),
                };
                menu.panel = Some(Panel::NewFlight);
            }
            Action::OpenSettings => menu.panel = Some(Panel::Settings),
            Action::ClosePanel => menu.panel = None,
            Action::Quit => {
                if menu.in_flight
                    && let Some(last) = flight.snapshot()
                {
                    last.save();
                }
                exit.write(AppExit::Success);
            }
            Action::StartFlight => {
                let Some(start) = StartLocation::at(&airports.0, &draft.airport, Some(&draft.runway)) else {
                    warn!("no runway {} at {}", draft.runway, draft.airport);
                    continue;
                };
                let mode = StartMode { airborne: draft.airborne };
                let init = start_state(&start, mode);
                flight.begin(&mut menu, start, mode, draft.live_weather, init);
            }
            Action::PickAirport(code) => {
                draft.runway = airports.0.runway_idents(&code).into_iter().next().unwrap_or_default();
                draft.airport = code;
            }
            Action::PickRunway(r) => draft.runway = r,
            Action::Airborne(b) => draft.airborne = b,
            Action::LiveWeather(b) => draft.live_weather = b,
            other => settings.apply(&other),
        }
    }
}

/// Preferences changed from the Settings page.
#[derive(SystemParam)]
struct Settings<'w> {
    audio: Option<ResMut<'w, AudioState>>,
    view: ResMut<'w, CameraMode>,
    prefs: ResMut<'w, PanelPrefs>,
    look: ResMut<'w, HeadLook>,
}

impl Settings<'_> {
    fn apply(&mut self, action: &Action) {
        match *action {
            Action::Sound(on) => {
                if let Some(a) = self.audio.as_mut() {
                    a.muted = !on;
                }
            }
            Action::View(m) => *self.view = m,
            Action::Overlay(on) => *self.overlay_mut() = on,
            Action::Fov(deg) => self.look.fov_deg = deg as f32,
            _ => {}
        }
    }

    fn overlay_mut(&mut self) -> &mut bool {
        match *self.view {
            CameraMode::Chase => &mut self.prefs.chase,
            CameraMode::Cockpit => &mut self.prefs.cockpit,
        }
    }
}

/// Hands the aircraft to the pilot once the scenery around it has loaded.
fn wait_for_scenery(
    mut menu: ResMut<MenuState>,
    mut sim: ResMut<Sim>,
    terrain: Res<TerrainStatus>,
    time: Res<Time>,
    mut next: ResMut<NextState<Screen>>,
) {
    let now = time.elapsed_secs_f64();
    let Some(loading) = menu.loading.as_mut() else { return };
    if terrain.zoom_here + DETAIL_MARGIN < terrain.max_zoom {
        loading.quiet_since = None;
    } else if loading.quiet_since.is_none() {
        loading.quiet_since = Some(now);
    }
    let waited = now - loading.since;
    let quiet = loading.quiet_since.is_some_and(|t| now - t >= QUIET_S);
    if (waited >= LOADING_MIN_S && quiet) || waited >= LOADING_TIMEOUT_S {
        menu.loading = None;
        menu.in_flight = true;
        menu.was_paused = false;
        sim.paused = false;
        next.set(Screen::Flying);
    }
}

/// Asks to leave the flight for the main menu, like the Esc key.
#[derive(Message)]
pub struct OpenMenu;

fn open_menu(
    keys: Res<ButtonInput<KeyCode>>,
    mut requests: MessageReader<OpenMenu>,
    mut menu: ResMut<MenuState>,
    flight: Flight,
    mut next: ResMut<NextState<Screen>>,
) {
    if keys.just_pressed(KeyCode::Escape) | (requests.read().count() > 0) {
        menu.in_flight = true;
        menu.was_paused = flight.sim.paused;
        if let Some(last) = flight.snapshot() {
            last.save();
            menu.last = Some(last);
        }
        next.set(Screen::Menu);
    }
}

fn autosave(flight: Flight, mut last_save: Local<f64>) {
    let now = flight.time.elapsed_secs_f64();
    if now - *last_save < AUTOSAVE_S {
        return;
    }
    *last_save = now;
    if let Some(last) = flight.snapshot() {
        last.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flight(ias: f64, height: f64) -> LastFlight {
        LastFlight {
            airport: "WIHH".into(),
            runway: "06".into(),
            airborne_start: false,
            live_weather: true,
            lat_deg: -6.27,
            lon_deg: 106.89,
            height_m: height,
            ground_m: 25.0,
            heading_deg: 60.0,
            ias_kts: ias,
        }
    }

    #[test]
    fn last_flight_survives_a_round_trip() {
        let f = flight(95.0, 900.0);
        let back: LastFlight = toml::from_str(&toml::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f);
    }

    #[test]
    fn resumed_flights_keep_flying_or_park_on_the_ground() {
        let air = flight(95.0, 900.0).initial_state();
        assert_eq!(air.airspeed_kts, 95.0);
        assert!((air.position.height - 900.0).abs() < 1e-9);
        let taxi = flight(12.0, 26.5).initial_state();
        assert_eq!(taxi.airspeed_kts, 0.0);
        assert!((taxi.position.height - 25.0).abs() < 1e-9);
    }
}
