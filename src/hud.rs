//! Text HUD with the basic flight numbers. Real instruments (render-to-
//! texture gauges, PFD) come in step 3.

use bevy::prelude::*;

use crate::input::PilotControls;
use crate::airports::StartLocation;
use crate::sim::Sim;
use crate::terrain::TerrainStatus;
use crate::weather::Weather;

#[derive(Component)]
struct HudText;

#[derive(Component)]
struct AttributionText;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_hud).add_systems(Update, (update_hud, show_in_flight));
    }
}

/// How long "loading" stays on screen after the last tile request (s).
const LOADING_HOLD_S: f64 = 1.0;

pub const HELP: &str = "W/S or Up/Down pitch   A/D or Left/Right roll   Q/E rudder\n\
= / - throttle   [ / ] trim   F/V flaps   B brakes   P parking brake\n\
C camera   I instruments   Space pause   R reset   F7 devices   F8 calibrate   F9 weather";

fn spawn_hud(mut commands: Commands) {
    let font = TextFont {
        font_size: FontSize::Px(15.0),
        ..default()
    };
    commands.spawn((
        HudText,
        Text::new(""),
        font.clone(),
        TextColor(Color::srgb(0.85, 1.0, 0.85)),
        Node {
            position_type: PositionType::Absolute,
            top: px(12.0),
            left: px(12.0),
            ..default()
        },
    ));
    // Key help above the data attribution in one bottom column, so the
    // attribution wraps inside the window instead of overlapping the help.
    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            bottom: px(6.0),
            left: px(12.0),
            right: px(12.0),
            flex_direction: FlexDirection::Column,
            row_gap: px(6.0),
            ..default()
        })
        .with_children(|col| {
            col.spawn((HelpText, Text::new(HELP), font, TextColor(Color::srgba(1.0, 1.0, 1.0, 0.75))));
            col.spawn((
                AttributionText,
                Text::new(""),
                TextFont {
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                TextColor(Color::srgba(1.0, 1.0, 1.0, 0.6)),
            ));
        });
}

#[derive(Component)]
struct HelpText;

/// Flight data and key help only in flight; the data attribution stays
/// visible on every screen.
fn show_in_flight(
    screen: Res<State<crate::menu::Screen>>,
    mut q: Query<&mut Visibility, Or<(With<HudText>, With<HelpText>)>>,
) {
    let v = if *screen.get() == crate::menu::Screen::Flying { Visibility::Inherited } else { Visibility::Hidden };
    for mut vis in &mut q {
        vis.set_if_neq(v);
    }
}

/// Angles are in degrees; the default font has no ° glyph.
fn update_hud(
    sim: Res<Sim>,
    pc: Res<PilotControls>,
    terrain: Res<TerrainStatus>,
    weather: Res<Weather>,
    start: Res<StartLocation>,
    time: Res<Time>,
    mut loading_until: Local<f64>,
    mut q: Query<&mut Text, (With<HudText>, Without<AttributionText>)>,
    mut attribution: Query<&mut Text, With<AttributionText>>,
) {
    if let Ok(mut a) = attribution.single_mut()
        && a.0 != terrain.attribution
    {
        a.0 = terrain.attribution.clone();
    }
    let Ok(mut text) = q.single_mut() else { return };
    let s = &sim.curr;
    let c = &pc.0;
    let mut out = format!(
        "IAS {:>5.0} kt   GS {:>4.0} kt\n\
         ALT {:>6.0} ft   AGL {:>6.0} ft   VS {:>+6.0} fpm\n\
         HDG {:>5.0}   PITCH {:>+5.1}   BANK {:>+5.1}   AoA {}\n\
         T+{:>6.1}s   RPM {:>5.0}   THR {:>3.0}%   FLAPS {:>2.0}   TRIM {:>+4.2}\n\
         {}{}",
        s.ias_kts,
        s.ground_speed_kts,
        s.height / 0.3048,
        s.height_agl / 0.3048,
        s.vertical_speed_fpm,
        s.psi.to_degrees().rem_euclid(360.0),
        s.theta.to_degrees(),
        s.phi.to_degrees(),
        // AoA is meaningless with no airflow.
        if s.ias_kts > 20.0 { format!("{:>+5.1}", s.alpha_deg) } else { "  ---".into() },
        s.sim_time,
        s.engine_rpm,
        c.throttle * 100.0,
        c.flaps * 30.0,
        c.pitch_trim,
        if s.on_ground { "ON GROUND  " } else { "" },
        if c.parking_brake { "PARKING BRAKE" } else if c.brake_left > 0.0 { "BRAKES" } else { "" },
    );
    out.push_str(&format!("\n{}   terrain {} tiles", start.label, terrain.loaded));
    out.push_str(&format!("\n{}: {}", weather.status, weather.metar.summary()));
    // In motion tiles stream in short bursts; hold the indicator for a
    // second so it does not blink on and off.
    let now = time.elapsed_secs_f64();
    if terrain.pending > 0 {
        *loading_until = now + LOADING_HOLD_S;
    }
    if now < *loading_until {
        out.push_str(&format!(", loading {}", terrain.pending));
    }
    if let Some(err) = &terrain.error {
        out.push_str(&format!("\nterrain: {}", err.chars().take(90).collect::<String>()));
    }
    if let Some(err) = &sim.error {
        out.push_str(&format!("\n\nFDM ERROR: {err}  (R to reset)"));
    } else if sim.paused {
        out.push_str("\n\nPAUSED");
    }
    text.0 = out;
}
