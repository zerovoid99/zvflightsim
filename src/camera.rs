use bevy::math::{DQuat, DVec3};
use bevy::prelude::*;

use crate::aircraft::{AircraftDef, PlayerAircraft};
use crate::geo::Geodetic;
use crate::sim::Sim;
use crate::world::{RenderOrigin, WorldPos, WorldRot, look_rotation};

#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CameraMode {
    #[default]
    Chase,
    Cockpit,
}

impl CameraMode {
    pub fn next(self) -> Self {
        match self {
            Self::Chase => Self::Cockpit,
            Self::Cockpit => Self::Chase,
        }
    }
}

#[derive(Component)]
pub struct MainCamera;

/// Free look: yaw (right +) and pitch (up +) in radians relative to the
/// default view, and the vertical field of view. Hold the right mouse
/// button and drag to look around, scroll to zoom, middle click to reset.
#[derive(Resource, Clone, Copy, Debug)]
pub struct HeadLook {
    pub yaw: f32,
    pub pitch: f32,
    pub fov_deg: f32,
}

impl Default for HeadLook {
    fn default() -> Self {
        Self { yaw: 0.0, pitch: 0.0, fov_deg: DEFAULT_FOV_DEG }
    }
}

const DEFAULT_FOV_DEG: f32 = 60.0;

/// Slow orbit around the parked aircraft behind the main menu: the angle
/// in radians around the local vertical, or None in flight.
#[derive(Resource, Default)]
pub struct Showcase(pub Option<f64>);

pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        // ZV_CAMERA=cockpit starts in the cockpit (handy for screenshots).
        let mode = match std::env::var("ZV_CAMERA").as_deref() {
            Ok("cockpit") => CameraMode::Cockpit,
            _ => CameraMode::Chase,
        };
        // ZV_VIEW=yaw,pitch (degrees) sets the initial head direction.
        let mut look = HeadLook::default();
        if let Ok(v) = std::env::var("ZV_VIEW")
            && let Some((y, p)) = v.split_once(',')
        {
            look.yaw = y.trim().parse::<f32>().unwrap_or(0.0).to_radians();
            look.pitch = p.trim().parse::<f32>().unwrap_or(0.0).to_radians();
        }
        app.insert_resource(mode)
            .insert_resource(look)
            .init_resource::<Showcase>()
            .add_systems(Startup, spawn_camera)
            .add_systems(Update, (head_look, follow_aircraft).chain().after(crate::sim::SyncAircraft));
    }
}

fn spawn_camera(mut commands: Commands) {
    let mut cam = commands.spawn((
        MainCamera,
        // Window UI (HUD, overlay panel) renders through this camera, not
        // the off-screen instrument camera.
        IsDefaultUiCamera,
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 60f32.to_radians(),
            near: 0.05,
            far: 2.0e7,
            ..default()
        }),
        // Physical daylight: exposure for a ~100 klx sun (see main.rs).
        bevy::camera::Exposure::SUNLIGHT,
        Transform::default(),
        WorldPos::default(),
        WorldRot::default(),
    ));
    // Aerial perspective: distant terrain fades into the sky colour.
    if std::env::var_os("ZV_NO_FOG").is_none() {
        cam.insert(DistanceFog {
            color: Color::srgb(0.62, 0.74, 0.90),
            directional_light_color: Color::srgba(1.0, 0.95, 0.85, 0.4),
            directional_light_exponent: 20.0,
            // ~3% contrast left at 80 km.
            falloff: FogFalloff::Exponential { density: 4.4e-5 },
        });
    }
}

fn head_look(
    mut look: ResMut<HeadLook>,
    mode: Res<CameraMode>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<bevy::input::mouse::AccumulatedMouseMotion>,
    scroll: Res<bevy::input::mouse::AccumulatedMouseScroll>,
    mut projection: Query<&mut Projection, With<MainCamera>>,
) {
    if buttons.just_pressed(MouseButton::Middle) {
        *look = HeadLook::default();
    } else if mode.is_changed() && !mode.is_added() {
        // A new view looks ahead again but keeps the chosen zoom.
        *look = HeadLook { fov_deg: look.fov_deg, ..default() };
    }
    if buttons.pressed(MouseButton::Right) {
        let k = 0.004 * look.fov_deg / DEFAULT_FOV_DEG;
        look.yaw = (look.yaw + motion.delta.x * k).clamp(-2.6, 2.6);
        look.pitch = (look.pitch - motion.delta.y * k).clamp(-1.2, 1.3);
    }
    if scroll.delta.y != 0.0 {
        look.fov_deg = (look.fov_deg - scroll.delta.y * 3.0).clamp(20.0, 90.0);
    }
    if let Ok(mut p) = projection.single_mut()
        && let Projection::Perspective(pp) = p.as_mut()
    {
        let fov = look.fov_deg.to_radians();
        if (pp.fov - fov).abs() > 1e-4 {
            pp.fov = fov;
        }
    }
}

fn follow_aircraft(
    mode: Res<CameraMode>,
    showcase: Res<Showcase>,
    look: Res<HeadLook>,
    def: Option<Res<AircraftDef>>,
    sim: Res<Sim>,
    aircraft: Query<(&WorldPos, &WorldRot), (With<PlayerAircraft>, Without<MainCamera>)>,
    mut camera: Query<(&mut WorldPos, &mut WorldRot), With<MainCamera>>,
    mut origin: ResMut<RenderOrigin>,
) {
    let Ok((ac_pos, ac_rot)) = aircraft.single() else { return };
    let Ok((mut cam_pos, mut cam_rot)) = camera.single_mut() else { return };
    let here = Geodetic::from_ecef(ac_pos.0);
    let up = here.up();

    if let Some(angle) = showcase.0 {
        // Low three-quarter view from in front of the wing, slowly
        // circling; the aircraft sits in the upper part of the frame,
        // clear of the menu cards along the bottom.
        let ned = here.ned_to_ecef();
        let fwd = ac_rot.0 * DVec3::X;
        let flat = (fwd - up * fwd.dot(up)).try_normalize().unwrap_or(ned.x_axis);
        let orbit = DQuat::from_axis_angle(up, angle);
        let pos = ac_pos.0 + orbit * (flat * 12.0 + flat.cross(up) * 7.0) + up * 1.6;
        // Aim below the aircraft so it sits about 15° above the centre.
        let target = ac_pos.0 - up * 3.6;
        cam_pos.0 = pos;
        cam_rot.0 = look_rotation(target - pos, up);
        origin.0 = pos;
        return;
    }
    let (pos, rot) = match *mode {
        CameraMode::Chase => {
            // Behind and above along the aircraft's heading only, so the
            // horizon stays level and bank is easy to read.
            let ned = here.ned_to_ecef();
            let fwd = ac_rot.0 * DVec3::X;
            let flat = (fwd - up * fwd.dot(up)).try_normalize().unwrap_or(ned.x_axis);
            // Head look orbits the chase camera around the aircraft.
            let orbit = DQuat::from_axis_angle(up, -look.yaw as f64);
            let right = flat.cross(up);
            let tilt = DQuat::from_axis_angle(right, look.pitch as f64 * 0.8);
            let pos = ac_pos.0 + orbit * (tilt * (-flat * 20.0 + up * 6.0));
            let target = ac_pos.0 + up * 1.0;
            (pos, look_rotation(target - pos, up))
        }
        CameraMode::Cockpit => {
            let seat = def.map_or(DVec3::ZERO, |d| Vec3::from(d.eye_offset).as_dvec3());
            let pos = ac_pos.0 + ac_rot.0 * (sim.eyepoint + seat);
            // Default: along the body x axis, tilted 11° down toward the
            // nose; head look turns about body z (yaw) then the head's own
            // y axis (pitch). Body frame: +y right, +z down, so a positive
            // rotation about y pitches the view up.
            let yaw = DQuat::from_rotation_z(look.yaw as f64);
            let pitch = DQuat::from_rotation_y((look.pitch as f64) - 11f64.to_radians());
            let head = yaw * pitch;
            let fwd = ac_rot.0 * (head * DVec3::X);
            let up = ac_rot.0 * (head * -DVec3::Z);
            (pos, look_rotation(fwd, up))
        }
    };
    cam_pos.0 = pos;
    cam_rot.0 = rot;
    origin.0 = pos;
}
