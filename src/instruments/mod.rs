//! Cessna-style "six-pack" panel overlay: airspeed, attitude, altimeter,
//! turn coordinator, heading and vertical speed. Toggle with `I`.
//!
//! Gauges show what the real instruments would: the VSI lags, the airspeed
//! needle is damped, the turn coordinator ball follows lateral load.

pub mod canvas;
mod faces;

use bevy::prelude::*;

use bevy::camera::RenderTarget;
use bevy::render::render_resource::TextureFormat;

use crate::aircraft::{AircraftDef, PlayerAircraft};
use crate::camera::CameraMode;
use crate::sim::Sim;
use faces::*;

pub struct InstrumentsPlugin;

impl Plugin for InstrumentsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<GaugeState>()
            .init_resource::<PanelPrefs>()
            .add_systems(Startup, spawn_panel.after(crate::sim::setup_sim))
            .add_systems(Update, (toggle_panel, (filter_gauges, drive_gauges).chain()));
    }
}

#[derive(Component)]
struct Panel;

/// What a moving layer shows.
#[derive(Component, Clone, Copy)]
enum Gauge {
    AsiNeedle,
    AiRoll,
    AiPitch,
    AltHundreds,
    AltThousands,
    TcAircraft,
    TcBall,
    HiCard,
    VsiNeedle,
}

/// Instrument dynamics (lag) applied on top of the true state.
#[derive(Resource, Default)]
struct GaugeState {
    ias: f32,
    vsi: f32,
    turn_deg: f32,
    ball_deg: f32,
}

/// First-order lag toward `target` with time constant `tau` seconds.
fn lag(current: f32, target: f32, tau: f32, dt: f32) -> f32 {
    current + (target - current) * (1.0 - (-dt / tau).exp())
}

fn filter_gauges(sim: Res<Sim>, time: Res<Time>, mut g: ResMut<GaugeState>) {
    let s = &sim.curr;
    let dt = time.delta_secs();
    g.ias = lag(g.ias, s.ias_kts as f32, 0.25, dt);
    // Mechanical VSIs lag several seconds; a modest 1.5 s keeps it usable.
    g.vsi = lag(g.vsi, s.vertical_speed_fpm as f32, 1.5, dt);
    let rate_dps = s.turn_rate.to_degrees() as f32;
    let turn = (rate_dps / 3.0 * TC_STD_RATE_DEG).clamp(-40.0, 40.0);
    g.turn_deg = lag(g.turn_deg, turn, 0.3, dt);
    // Ball: pushed right (Ny > 0) means it rolls left in the tube.
    let ball = (s.lateral_load as f32 * 150.0).clamp(-22.0, 22.0);
    g.ball_deg = lag(g.ball_deg, ball, 0.35, dt);
}

/// What a pressure altimeter shows with its Kollsman window set to `qnh`
/// (hPa), given the pressure altitude (ft).
pub fn indicated_altitude_ft(pressure_altitude_ft: f64, qnh: f64) -> f64 {
    pressure_altitude_ft - 145_366.45 * (1.0 - (qnh / 1013.25).powf(0.190_284))
}

fn drive_gauges(
    sim: Res<Sim>,
    g: Res<GaugeState>,
    weather: Res<crate::weather::Weather>,
    mut q: Query<(&Gauge, &mut UiTransform, &mut Node)>,
) {
    let s = &sim.curr;
    // The pilot has set the reported QNH.
    let alt_ft = indicated_altitude_ft(s.pressure_altitude / 0.3048, weather.qnh()) as f32;
    for (gauge, mut t, mut node) in &mut q {
        let deg = match gauge {
            Gauge::AsiNeedle => asi_angle(g.ias),
            Gauge::AiRoll => -(s.phi.to_degrees() as f32),
            Gauge::AiPitch => {
                // Layout offset inside the (already rotated) roll layer.
                let pitch = (s.theta.to_degrees() as f32).clamp(-60.0, 60.0);
                node.top = percent(-50.0 + pitch * AI_PX_PER_DEG / SIZE as f32 * 100.0);
                continue;
            }
            Gauge::AltHundreds => alt_ft.rem_euclid(1000.0) / 1000.0 * 360.0,
            Gauge::AltThousands => alt_ft.rem_euclid(10_000.0) / 10_000.0 * 360.0,
            Gauge::TcAircraft => g.turn_deg,
            Gauge::TcBall => -g.ball_deg,
            Gauge::HiCard => -(s.psi.to_degrees() as f32),
            Gauge::VsiNeedle => vsi_angle(g.vsi),
        };
        t.rotation = Rot2::degrees(deg);
    }
}

/// Overlay panel visibility per camera mode; `I` flips the current mode's
/// setting. Off by default: the cockpit has the 3D panel, and in the chase
/// view the overlay would cover the aircraft.
#[derive(Resource, Default)]
pub struct PanelPrefs {
    pub chase: bool,
    pub cockpit: bool,
}


fn toggle_panel(
    keys: Res<ButtonInput<KeyCode>>,
    mode: Res<CameraMode>,
    mut prefs: ResMut<PanelPrefs>,
    screen: Res<State<crate::menu::Screen>>,
    mut q: Query<&mut Visibility, With<Panel>>,
) {
    let flying = *screen.get() == crate::menu::Screen::Flying;
    let current = match *mode {
        CameraMode::Chase => &mut prefs.chase,
        CameraMode::Cockpit => &mut prefs.cockpit,
    };
    if flying && keys.just_pressed(KeyCode::KeyI) {
        *current = !*current;
    }
    let show = *current && flying;
    for mut v in &mut q {
        v.set_if_neq(if show { Visibility::Inherited } else { Visibility::Hidden });
    }
}

/// A layer filling its parent.
fn layer(image: Handle<Image>) -> impl Bundle {
    (
        ImageNode::new(image),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100.0),
            height: percent(100.0),
            ..default()
        },
    )
}

/// Gauge artwork, shared by the window overlay and the 3D panel.
#[derive(Clone)]
struct GaugeImages {
    asi: (Handle<Image>, Handle<Image>),
    ai: (Handle<Image>, Handle<Image>, Handle<Image>),
    alt: (Handle<Image>, Handle<Image>, Handle<Image>),
    tc: (Handle<Image>, Handle<Image>, Handle<Image>),
    hi: (Handle<Image>, Handle<Image>),
    vsi: (Handle<Image>, Handle<Image>),
}

impl GaugeImages {
    fn new(images: &mut Assets<Image>) -> Self {
        let mut img = |c: canvas::Canvas| images.add(c.into_image());
        Self {
            asi: (img(asi_face()), img(needle(222.0, 12.0, 40.0))),
            ai: (img(ai_horizon()), img(ai_roll_pointer()), img(ai_overlay())),
            alt: (img(alt_face()), img(alt_thousands()), img(needle(222.0, 9.0, 40.0))),
            tc: (img(tc_face()), img(tc_ball()), img(tc_aircraft())),
            hi: (img(hi_card()), img(hi_overlay())),
            vsi: (img(vsi_face()), img(needle(222.0, 12.0, 40.0))),
        }
    }
}

/// The 3×2 six-pack grid as UI nodes under `parent`.
fn spawn_six_pack(parent: &mut ChildSpawnerCommands, g: &GaugeImages, gauge_size: Val, gap: Val, radius: Val) {
    let gauge = move || Node {
        width: gauge_size,
        height: gauge_size,
        overflow: Overflow::clip(),
        ..default()
    };
    parent
        .spawn((
            Node {
                display: Display::Grid,
                grid_template_columns: RepeatedGridTrack::auto(3),
                column_gap: gap,
                row_gap: gap,
                padding: gap.all(),
                border_radius: BorderRadius::all(radius),
                ..default()
            },
            BackgroundColor(Color::srgb(PANEL.0, PANEL.1, PANEL.2)),
        ))
        .with_children(|grid| {
            // Row 1: ASI, AI, ALT.
            grid.spawn(gauge()).with_children(|c| {
                c.spawn(layer(g.asi.0.clone()));
                c.spawn((layer(g.asi.1.clone()), Gauge::AsiNeedle));
            });
            grid.spawn(gauge()).with_children(|c| {
                c.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        width: percent(100.0),
                        height: percent(100.0),
                        ..default()
                    },
                    Gauge::AiRoll,
                ))
                .with_children(|roll| {
                    roll.spawn((
                        ImageNode::new(g.ai.0.clone()),
                        Node {
                            position_type: PositionType::Absolute,
                            width: percent(100.0),
                            height: percent(200.0),
                            top: percent(-50.0),
                            ..default()
                        },
                        Gauge::AiPitch,
                    ));
                    roll.spawn(layer(g.ai.1.clone()));
                });
                c.spawn(layer(g.ai.2.clone()));
            });
            grid.spawn(gauge()).with_children(|c| {
                c.spawn(layer(g.alt.0.clone()));
                c.spawn((layer(g.alt.1.clone()), Gauge::AltThousands));
                c.spawn((layer(g.alt.2.clone()), Gauge::AltHundreds));
            });
            // Row 2: TC, HI, VSI.
            grid.spawn(gauge()).with_children(|c| {
                c.spawn(layer(g.tc.0.clone()));
                c.spawn((layer(g.tc.1.clone()), Gauge::TcBall));
                c.spawn((layer(g.tc.2.clone()), Gauge::TcAircraft));
            });
            grid.spawn(gauge()).with_children(|c| {
                c.spawn((layer(g.hi.0.clone()), Gauge::HiCard));
                c.spawn(layer(g.hi.1.clone()));
            });
            grid.spawn(gauge()).with_children(|c| {
                c.spawn(layer(g.vsi.0.clone()));
                c.spawn((layer(g.vsi.1.clone()), Gauge::VsiNeedle));
            });
        });
}

/// Pixel size of the off-screen panel texture (3:2, like the cluster).
const TEX_W: u32 = 1200;
const TEX_H: u32 = 800;

fn spawn_panel(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    def: Option<Res<AircraftDef>>,
    aircraft: Query<Entity, With<PlayerAircraft>>,
) {
    let g = GaugeImages::new(&mut images);

    // Window overlay.
    commands
        .spawn((
            Panel,
            Node {
                position_type: PositionType::Absolute,
                bottom: vh(1.0),
                width: percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|root| spawn_six_pack(root, &g, vh(17.0), vh(0.8), vh(1.2)));

    // 3D panel: the same gauges rendered by an off-screen UI camera onto a
    // texture that sits on the aircraft's instrument panel.
    let Some(panel) = def.as_ref().and_then(|d| d.panel.clone()) else { return };
    let Ok(aircraft) = aircraft.single() else { return };
    let target = images.add(Image::new_target_texture(
        TEX_W,
        TEX_H,
        TextureFormat::Rgba8Unorm,
        Some(TextureFormat::Rgba8UnormSrgb),
    ));
    let cam = commands
        .spawn((
            Camera2d,
            Camera {
                order: -1,
                clear_color: Color::srgb(PANEL.0, PANEL.1, PANEL.2).into(),
                ..default()
            },
            RenderTarget::Image(target.clone().into()),
        ))
        .id();
    // Gauge size so the grid fills the texture: 3 gauges + 4 gaps wide.
    let gap = TEX_H as f32 * 0.02;
    let size = (TEX_H as f32 - 3.0 * gap) / 2.0;
    commands
        .spawn((
            UiTargetCamera(cam),
            Node {
                width: percent(100.0),
                height: percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .with_children(|root| spawn_six_pack(root, &g, px(size), px(gap), px(0.0)));

    // Quad facing aft: texture +X → body right, +Y → body up.
    let base = Quat::from_mat3(&Mat3::from_cols(Vec3::Y, Vec3::NEG_Z, Vec3::NEG_X));
    let tilt = Quat::from_rotation_y(panel.tilt_deg.to_radians());
    let quad = commands
        .spawn((
            Mesh3d(meshes.add(Rectangle::new(panel.size[0], panel.size[1]))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color_texture: Some(target),
                // Readable in the shade of the cabin, like a lit panel.
                unlit: true,
                ..default()
            })),
            Transform { translation: Vec3::from(panel.center), rotation: tilt * base, ..default() },
            bevy::light::NotShadowCaster,
        ))
        .id();
    commands.entity(aircraft).add_child(quad);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altimeter_reads_field_elevation_with_qnh() {
        // At QNH the altimeter reads elevation; pressure altitude on a
        // 1003 hPa day is ~280 ft above it.
        let ind = indicated_altitude_ft(280.0 + 0.0, 1003.0);
        assert!(ind.abs() < 15.0, "{ind}");
        assert!((indicated_altitude_ft(5000.0, 1013.25) - 5000.0).abs() < 1e-9);
    }

    #[test]
    fn lag_converges_and_is_stable_for_large_dt() {
        let mut v = 0.0;
        // 15 s = 10 time constants.
        for _ in 0..900 {
            v = lag(v, 100.0, 1.5, 1.0 / 60.0);
        }
        assert!((v - 100.0).abs() < 0.1);
        assert!(lag(0.0, 100.0, 0.1, 10.0) <= 100.0);
    }
}
