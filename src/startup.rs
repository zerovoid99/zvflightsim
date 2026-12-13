//! Keeps the window hidden until the first complete frame: without this it
//! flashes white, then black, then an empty sky while shaders compile and
//! the first terrain arrives.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy::diagnostic::FrameCount;
use bevy::prelude::*;
use bevy::render::render_resource::PipelineCache;
use bevy::render::{Render, RenderApp, RenderSystems};
use bevy::window::PrimaryWindow;

use crate::terrain::TerrainStatus;

/// Show the window anyway after this long (e.g. a shader that never
/// compiles, or nothing to draw).
const TIMEOUT_S: f32 = 10.0;
/// Frames in a row that must be complete before the window is shown.
const STABLE_FRAMES: u32 = 3;

/// Render pipelines still compiling, reported by the render world.
#[derive(Resource, Clone, Default)]
struct PipelinesWaiting(Arc<AtomicU32>);

pub struct StartupPlugin;

impl Plugin for StartupPlugin {
    fn build(&self, app: &mut App) {
        let waiting = PipelinesWaiting(Arc::new(AtomicU32::new(u32::MAX)));
        app.insert_resource(waiting.clone()).add_systems(Update, reveal_window);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.insert_resource(waiting).add_systems(Render, count_waiting.in_set(RenderSystems::Cleanup));
        }
    }
}

fn count_waiting(cache: Res<PipelineCache>, waiting: Res<PipelinesWaiting>) {
    waiting.0.store(cache.waiting_pipelines().count() as u32, Ordering::Relaxed);
}

fn reveal_window(
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
    status: Res<TerrainStatus>,
    waiting: Res<PipelinesWaiting>,
    frame: Res<FrameCount>,
    time: Res<Time>,
    mut stable_since: Local<Option<u32>>,
) {
    let Ok(mut window) = windows.single_mut() else { return };
    if window.visible {
        return;
    }
    let complete = status.drawn > 0 && waiting.0.load(Ordering::Relaxed) == 0;
    if !complete {
        *stable_since = None;
    } else if stable_since.is_none() {
        *stable_since = Some(frame.0);
    }
    let settled = stable_since.is_some_and(|f| frame.0 >= f + STABLE_FRAMES);
    if settled || time.elapsed_secs() > TIMEOUT_S {
        window.visible = true;
    }
}
