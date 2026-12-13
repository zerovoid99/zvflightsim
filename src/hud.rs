//! Flight HUD laid out around the edges of the view: a data card and the
//! start runway top left, a throttle lever on the left, aircraft switches
//! down the right, a flight data bar along the bottom and a row of view
//! buttons in the corners. Every button also has a key.

use bevy::picking::events::{PointerDrag, PointerPress};
use bevy::prelude::*;
use bevy::text::LetterSpacing;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::ui_widgets::Activate;

use crate::aircraft::AircraftDef;
use crate::airports::StartLocation;
use crate::camera::CameraMode;
use crate::input::PilotControls;
use crate::instruments::PanelPrefs;
use crate::menu::{OpenMenu, Screen, icons};
use crate::sim::{ResetFlight, Sim};
use crate::terrain::TerrainStatus;
use crate::ui_kit::{
    ACCENT, ALERT, GOOD, HUD_GLASS, INK, INK_FAINT, INK_SOFT, LINE, Look, Selected, UiFonts, WARN, Weight, button,
    set_selected,
};
use crate::weather::Weather;

pub const HELP: &str = "W/S or Up/Down pitch   A/D or Left/Right roll   Q/E rudder\n\
= / - throttle   [ / ] trim   F/V flaps   B brakes   P parking brake\n\
C camera   I instruments   Space pause   R reset   F1 help   F7 devices   F8 calibrate   F9 weather";

/// How long "loading" stays on screen after the last tile request (s).
const LOADING_HOLD_S: f64 = 1.0;
/// Never-exceed speed of the C172P flight model, knots.
const VNE_KT: f64 = 163.0;
/// Angle of attack near the stall, degrees.
const STALL_AOA_DEG: f64 = 14.0;
const LOW_FUEL_LBS: f64 = 30.0;
const AVGAS_LBS_PER_GAL: f64 = 6.0;

const DATA_GREEN: Color = Color::srgb(0.42, 0.95, 0.52);
const AMBER: Color = Color::srgb(1.0, 0.78, 0.22);

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HudState>()
            .init_resource::<HudIcons>()
            .add_systems(
                Update,
                (
                    build_hud,
                    show_in_flight,
                    help_key,
                    update_readouts,
                    update_switches,
                    update_throttle,
                    update_attribution,
                ),
            )
            .add_observer(on_activate);
    }
}

#[derive(Resource, Default)]
struct HudState {
    help: bool,
    /// Cautions the pilot has acknowledged; the light comes back when a new
    /// one appears.
    acknowledged: Vec<&'static str>,
}

/// Flight HUD root, shown only in flight.
#[derive(Component)]
struct HudRoot;

#[derive(Component)]
struct HelpPanel;

#[derive(Component)]
struct AttributionText;

#[derive(Component, Clone, Copy, PartialEq, Eq)]
enum HudAction {
    Caution,
    Flaps,
    ParkingBrake,
    Instruments,
    Weather,
    Menu,
    Camera,
    Help,
    Pause,
    Reset,
}

/// Text kept in step with the flight.
#[derive(Component, Clone, Copy)]
enum Readout {
    Aircraft,
    Agl,
    Heading,
    Runway,
    WxStation,
    WxLine,
    Throttle,
    Trim,
    FlapsValue,
    CautionText,
    Wind,
    Ias,
    GroundSpeed,
    AltMsl,
    VerticalSpeed,
    Fuel,
    FlightTime,
    Banner,
}

#[derive(Component)]
struct ThrottleTrack;

#[derive(Component)]
struct ThrottleFill;

#[derive(Component)]
struct ThrottleHandle;

#[derive(Component)]
struct RudderPointer;

/// Size of one HUD unit, logical pixels: a hundredth of the window height,
/// kept between these bounds so the HUD stays readable on small windows and
/// does not grow huge on large ones.
const UNIT_MIN_PX: f32 = 6.4;
const UNIT_MAX_PX: f32 = 12.6;
/// Smallest text drawn, logical pixels.
const TEXT_MIN_PX: f32 = 10.0;
/// Window width, in units, below which the data bar no longer fits between
/// the corner buttons and moves up into its own row.
const STACK_BELOW_UNITS: f32 = 172.0;
/// Window height, in units, below which the throttle lever gets shorter.
const SHORT_BELOW_UNITS: f32 = 84.0;

/// Sizes and layout mode for one window size.
#[derive(Clone, Copy, PartialEq)]
struct Layout {
    unit: f32,
    /// Data bar in its own row above the corner buttons.
    stacked: bool,
    short: bool,
}

impl Layout {
    fn for_window(width: f32, height: f32) -> Self {
        let unit = (height / 100.0).clamp(UNIT_MIN_PX, UNIT_MAX_PX);
        // Whole pixels per tenth of a unit keep borders crisp.
        let unit = (unit * 10.0).round() / 10.0;
        Self {
            unit,
            stacked: width / unit < STACK_BELOW_UNITS,
            short: height / unit < SHORT_BELOW_UNITS,
        }
    }
}

/// Fonts and the layout, handed to every part of the HUD as it is built.
struct Kit {
    fonts: UiFonts,
    layout: Layout,
}

impl Kit {
    fn u(&self, units: f32) -> Val {
        Val::Px((units * self.layout.unit).round())
    }

    fn text(&self, s: impl Into<String>, weight: Weight, size: f32, color: Color) -> impl Bundle {
        let mut font = self.fonts.font(weight, 1.0);
        font.font_size = FontSize::Px((size * self.layout.unit).max(TEXT_MIN_PX).round());
        (Text::new(s), font, TextColor(color))
    }
}

#[derive(Resource)]
struct HudIcons {
    left: [(HudAction, Handle<Image>); 4],
    right: [(HudAction, Handle<Image>); 2],
}

impl FromWorld for HudIcons {
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        Self {
            left: [
                (HudAction::Menu, images.add(icons::menu_bars())),
                (HudAction::Camera, images.add(icons::camera())),
                (HudAction::Instruments, images.add(icons::gauge())),
                (HudAction::Help, images.add(icons::help())),
            ],
            right: [
                (HudAction::Pause, images.add(icons::pause())),
                (HudAction::Reset, images.add(icons::reset())),
            ],
        }
    }
}

/// Every top-level HUD entity, despawned when the HUD is rebuilt.
#[derive(Component)]
struct HudPart;

/// Builds the HUD for the window size, and again whenever the size moves
/// it to another layout. Live values fill in on the next update.
fn build_hud(
    mut commands: Commands,
    fonts: Res<UiFonts>,
    icons: Res<HudIcons>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    parts: Query<Entity, With<HudPart>>,
    def: Option<Res<AircraftDef>>,
    mut built: Local<Option<(Layout, bool)>>,
) {
    let Ok(window) = windows.single() else { return };
    if window.height() < 1.0 || window.width() < 1.0 {
        return;
    }
    let layout = Layout::for_window(window.width(), window.height());
    let gear = def.is_some_and(|d| d.retractable_gear);
    if *built == Some((layout, gear)) {
        return;
    }
    *built = Some((layout, gear));
    for e in &parts {
        commands.entity(e).despawn();
    }
    let k = &Kit {
        fonts: fonts.clone(),
        layout,
    };

    commands
        .spawn((
            HudRoot,
            HudPart,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100.0),
                height: percent(100.0),
                ..default()
            },
            Pickable::IGNORE,
            Visibility::Hidden,
        ))
        .with_children(|root| {
            data_card(root, k);
            throttle(root, k);
            switches(root, k, gear);
            weather_box(root, k);
            rudder(root, k);
            data_bar(root, k);
            icon_row(root, k, &icons.left, true);
            icon_row(root, k, &icons.right, false);
            banner(root, k);
            help_panel(root, k);
        });

    commands.spawn((
        AttributionText,
        HudPart,
        k.text("", Weight::Regular, 1.2, Color::srgba(1.0, 1.0, 1.0, 0.55)),
        TextLayout::justify(Justify::Center),
        Node {
            position_type: PositionType::Absolute,
            bottom: k.u(0.4),
            left: k.u(1.0),
            right: k.u(1.0),
            ..default()
        },
        Pickable::IGNORE,
    ));
}

fn glass(node: Node) -> impl Bundle {
    (node, BackgroundColor(HUD_GLASS), BorderColor::all(LINE))
}

fn readout(k: &Kit, which: Readout, weight: Weight, size: f32, color: Color) -> impl Bundle {
    (which, k.text("", weight, size, color), Pickable::IGNORE)
}

fn label(k: &Kit, s: &str, size: f32, color: Color) -> impl Bundle {
    (
        k.text(s, Weight::SemiBold, size, color),
        LetterSpacing::Px(1.5),
        TextLayout::justify(Justify::Center),
        Pickable::IGNORE,
    )
}

fn tile(k: &Kit, width: f32, height: f32) -> Node {
    Node {
        width: k.u(width),
        // Grows when the smallest text size makes the content taller.
        min_height: k.u(height),
        padding: UiRect::vertical(k.u(0.5)),
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        row_gap: k.u(0.4),
        border: UiRect::all(px(1)),
        border_radius: BorderRadius::all(k.u(0.6)),
        ..default()
    }
}

/// Aircraft, height above ground and heading in an amber card, with the
/// start runway under it.
fn data_card(root: &mut ChildSpawnerCommands, k: &Kit) {
    root.spawn(Node {
        position_type: PositionType::Absolute,
        top: k.u(1.6),
        left: k.u(1.6),
        flex_direction: FlexDirection::Column,
        row_gap: k.u(1.2),
        align_items: AlignItems::FlexStart,
        ..default()
    })
    .with_children(|col| {
        col.spawn((
            Node {
                width: k.u(17.0),
                padding: UiRect::all(k.u(1.2)),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                border: UiRect::all(px(1)),
                border_radius: BorderRadius::all(k.u(0.8)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.03, 0.06, 0.82)),
            BorderColor::all(AMBER.with_alpha(0.3)),
        ))
        .with_children(|card| {
            card.spawn(readout(k, Readout::Aircraft, Weight::SemiBold, 2.2, AMBER));
            card.spawn(readout(k, Readout::Agl, Weight::Display, 5.2, AMBER));
            card.spawn(label(k, "FT ABOVE GROUND", 1.3, AMBER.with_alpha(0.7)));
            card.spawn((
                Node {
                    width: percent(100.0),
                    height: px(1),
                    margin: UiRect::vertical(k.u(0.8)),
                    ..default()
                },
                BackgroundColor(AMBER.with_alpha(0.25)),
            ));
            card.spawn(readout(k, Readout::Heading, Weight::SemiBold, 2.4, AMBER));
        });
        col.spawn((
            Node {
                padding: UiRect::axes(k.u(1.0), k.u(0.3)),
                border_radius: BorderRadius::all(k.u(0.4)),
                ..default()
            },
            BackgroundColor(Color::srgb(1.0, 0.84, 0.16)),
        ))
        .with_children(|b| {
            b.spawn(readout(k, Readout::Runway, Weight::Display, 2.6, Color::srgb(0.06, 0.06, 0.06)));
        });
    });
}

/// Draggable throttle lever with the trim read out under it.
fn throttle(root: &mut ChildSpawnerCommands, k: &Kit) {
    root.spawn(Node {
        position_type: PositionType::Absolute,
        left: k.u(1.6),
        bottom: k.u(10.5),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: k.u(0.6),
        ..default()
    })
    .with_children(|col| {
        col.spawn(glass(Node {
            width: k.u(7.5),
            padding: UiRect::all(k.u(0.8)),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: k.u(1.2),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(k.u(0.8)),
            ..default()
        }))
        .with_children(|panel| {
            panel.spawn(label(k, "THR", 1.5, INK_SOFT));
            panel
                .spawn((
                    ThrottleTrack,
                    Node {
                        width: k.u(3.2),
                        height: k.u(if k.layout.short { 15.0 } else { 22.0 }),
                        border_radius: BorderRadius::all(k.u(0.5)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.45)),
                ))
                .observe(throttle_press)
                .observe(throttle_drag)
                .with_children(|track| {
                    track.spawn((
                        ThrottleFill,
                        Node {
                            position_type: PositionType::Absolute,
                            bottom: px(0),
                            left: px(0),
                            right: px(0),
                            height: percent(0.0),
                            border_radius: BorderRadius::all(k.u(0.5)),
                            ..default()
                        },
                        BackgroundColor(ACCENT.with_alpha(0.55)),
                        Pickable::IGNORE,
                    ));
                    track.spawn((
                        ThrottleHandle,
                        Node {
                            position_type: PositionType::Absolute,
                            bottom: percent(0.0),
                            left: k.u(-0.9),
                            width: k.u(5.0),
                            height: k.u(2.0),
                            margin: UiRect::bottom(k.u(-1.0)),
                            border: UiRect::all(px(1)),
                            border_radius: BorderRadius::all(k.u(0.4)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.12, 0.13, 0.15)),
                        BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.7)),
                        Pickable::IGNORE,
                    ));
                });
            panel.spawn(readout(k, Readout::Throttle, Weight::SemiBold, 2.2, INK));
        });
        col.spawn(readout(k, Readout::Trim, Weight::Medium, 1.5, INK_SOFT));
    });
}

fn switch(col: &mut ChildSpawnerCommands, k: &Kit, action: HudAction, title: &str, value: Option<Readout>) {
    let look = if action == HudAction::Caution { Look::Caution } else { Look::Switch };
    col.spawn(button(look, tile(k, 12.5, 6.0))).insert(action).with_children(|b| {
        b.spawn(label(k, title, 1.6, INK));
        if let Some(r) = value {
            b.spawn(readout(k, r, Weight::SemiBold, 1.6, INK_SOFT));
        }
    });
}

/// Aircraft switches down the right edge.
fn switches(root: &mut ChildSpawnerCommands, k: &Kit, gear: bool) {
    root.spawn(Node {
        position_type: PositionType::Absolute,
        right: k.u(1.6),
        top: k.u(13.5),
        flex_direction: FlexDirection::Column,
        row_gap: k.u(1.0),
        ..default()
    })
    .with_children(|col| {
        switch(col, k, HudAction::Caution, "MASTER CAUTION", Some(Readout::CautionText));
        switch(col, k, HudAction::Flaps, "FLAPS", Some(Readout::FlapsValue));
        // Retractable gear only; position lights are not wired to the
        // flight model yet, so they show down and locked.
        if gear {
            col.spawn(glass(tile(k, 12.5, 6.0))).with_children(|b| {
                b.spawn(label(k, "GEAR", 1.6, INK));
                b.spawn(Node {
                    column_gap: k.u(0.6),
                    ..default()
                })
                .with_children(|dots| {
                    for _ in 0..3 {
                        dots.spawn((
                            Node {
                                width: k.u(0.9),
                                height: k.u(0.9),
                                border_radius: BorderRadius::MAX,
                                ..default()
                            },
                            BackgroundColor(GOOD),
                        ));
                    }
                });
            });
        }
        switch(col, k, HudAction::ParkingBrake, "PARKING BRAKE", None);
        switch(col, k, HudAction::Instruments, "INSTRUMENTS", None);
    });
}

/// Weather station and pressure; a click fetches the report again.
fn weather_box(root: &mut ChildSpawnerCommands, k: &Kit) {
    let mut node = tile(k, 12.5, 9.5);
    node.position_type = PositionType::Absolute;
    node.right = k.u(1.6);
    node.top = k.u(1.6);
    root.spawn(button(Look::Switch, node)).insert(HudAction::Weather).with_children(|b| {
        b.spawn(label(k, "WEATHER", 1.5, INK_SOFT));
        b.spawn(readout(k, Readout::WxStation, Weight::SemiBold, 2.4, DATA_GREEN));
        b.spawn(readout(k, Readout::WxLine, Weight::Medium, 1.5, DATA_GREEN));
    });
}

/// Rudder pedal position.
fn rudder(root: &mut ChildSpawnerCommands, k: &Kit) {
    root.spawn(glass(Node {
        position_type: PositionType::Absolute,
        right: k.u(1.6),
        bottom: k.u(10.5),
        width: k.u(12.5),
        padding: UiRect::all(k.u(0.8)),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: k.u(0.6),
        border: UiRect::all(px(1)),
        border_radius: BorderRadius::all(k.u(0.6)),
        ..default()
    }))
    .with_children(|b| {
        b.spawn(label(k, "RUDDER", 1.4, INK_SOFT));
        b.spawn((
            Node {
                width: percent(100.0),
                height: k.u(1.0),
                border_radius: BorderRadius::MAX,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.45)),
        ))
        .with_children(|bar| {
            bar.spawn((
                Node {
                    width: px(1),
                    height: percent(100.0),
                    ..default()
                },
                BackgroundColor(LINE),
            ));
            bar.spawn((
                RudderPointer,
                Node {
                    position_type: PositionType::Absolute,
                    left: percent(50.0),
                    width: k.u(1.0),
                    height: k.u(1.0),
                    margin: UiRect::left(k.u(-0.5)),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundColor(ACCENT),
            ));
        });
    });
}

/// Flight data along the bottom edge.
fn data_bar(root: &mut ChildSpawnerCommands, k: &Kit) {
    let cells = [
        (Readout::Wind, "WIND"),
        (Readout::Ias, "IAS"),
        (Readout::GroundSpeed, "GROUND SPEED"),
        (Readout::AltMsl, "ALTITUDE MSL"),
        (Readout::VerticalSpeed, "VERTICAL SPEED"),
        (Readout::Fuel, "FUEL"),
        (Readout::FlightTime, "FLIGHT TIME"),
    ];
    // Narrow windows: the bar goes up above the corner buttons, between the
    // throttle and the rudder indicator, and wraps if it must.
    let (bottom, left, right) = if k.layout.stacked {
        (k.u(9.0), k.u(10.5), k.u(15.5))
    } else {
        (k.u(2.4), px(0), px(0))
    };
    root.spawn((
        Node {
            position_type: PositionType::Absolute,
            bottom,
            left,
            right,
            justify_content: JustifyContent::Center,
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|row| {
        row.spawn(glass(Node {
            flex_wrap: FlexWrap::Wrap,
            justify_content: JustifyContent::Center,
            row_gap: k.u(0.6),
            padding: UiRect::axes(k.u(1.0), k.u(0.6)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(k.u(0.6)),
            ..default()
        }))
        .with_children(|bar| {
            for (i, (r, name)) in cells.into_iter().enumerate() {
                bar.spawn((
                    Node {
                        min_width: k.u(12.0),
                        padding: UiRect::horizontal(k.u(1.0)),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        border: UiRect::left(if i == 0 { px(0) } else { px(1) }),
                        ..default()
                    },
                    BorderColor::all(LINE),
                ))
                .with_children(|cell| {
                    cell.spawn(readout(k, r, Weight::SemiBold, 2.5, DATA_GREEN));
                    cell.spawn(label(k, name, 1.3, INK_FAINT));
                });
            }
        });
    });
}

fn icon_row(root: &mut ChildSpawnerCommands, k: &Kit, icons: &[(HudAction, Handle<Image>)], left: bool) {
    let mut node = Node {
        position_type: PositionType::Absolute,
        bottom: k.u(2.4),
        column_gap: k.u(0.8),
        ..default()
    };
    if left {
        node.left = k.u(11.0);
    } else {
        node.right = k.u(16.0);
    }
    root.spawn(node).with_children(|row| {
        for (action, image) in icons {
            row.spawn(button(Look::Switch, tile(k, 5.4, 5.4))).insert(*action).with_children(|b| {
                b.spawn((
                    ImageNode::new(image.clone()),
                    Node {
                        width: k.u(3.0),
                        height: k.u(3.0),
                        ..default()
                    },
                    Pickable::IGNORE,
                ));
            });
        }
    });
}

/// Pause, flight model errors and scenery loading, top centre.
fn banner(root: &mut ChildSpawnerCommands, k: &Kit) {
    root.spawn((
        Node {
            position_type: PositionType::Absolute,
            top: k.u(2.0),
            left: vw(25.0),
            right: vw(25.0),
            justify_content: JustifyContent::Center,
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|row| {
        row.spawn((
            readout(k, Readout::Banner, Weight::SemiBold, 1.7, INK),
            LetterSpacing::Px(2.0),
            TextLayout::justify(Justify::Center),
            TextShadow {
                offset: Vec2::splat(1.0),
                color: Color::srgba(0.0, 0.0, 0.0, 0.7),
            },
        ));
    });
}

fn help_panel(root: &mut ChildSpawnerCommands, k: &Kit) {
    root.spawn((
        HelpPanel,
        Node {
            position_type: PositionType::Absolute,
            bottom: k.u(if k.layout.stacked { 17.5 } else { 11.5 }),
            left: px(0),
            right: px(0),
            justify_content: JustifyContent::Center,
            ..default()
        },
        Pickable::IGNORE,
        Visibility::Hidden,
    ))
    .with_children(|row| {
        row.spawn(glass(Node {
            padding: UiRect::axes(k.u(1.6), k.u(1.0)),
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(k.u(0.6)),
            ..default()
        }))
        .with_children(|p| {
            p.spawn((
                k.text(format!("{HELP}\nEsc menu   M mute   middle click reset view"), Weight::Medium, 1.8, INK_SOFT),
                TextLayout::justify(Justify::Center),
                Pickable::IGNORE,
            ));
        });
    });
}

fn show_in_flight(
    screen: Res<State<Screen>>,
    hud: Res<HudState>,
    mut roots: Query<&mut Visibility, (With<HudRoot>, Without<HelpPanel>)>,
    mut help: Query<&mut Visibility, With<HelpPanel>>,
) {
    let flying = *screen.get() == Screen::Flying;
    let vis = |on: bool| if on { Visibility::Inherited } else { Visibility::Hidden };
    for mut v in &mut roots {
        v.set_if_neq(vis(flying));
    }
    for mut v in &mut help {
        v.set_if_neq(vis(hud.help));
    }
}

fn help_key(keys: Res<ButtonInput<KeyCode>>, screen: Res<State<Screen>>, mut hud: ResMut<HudState>) {
    if *screen.get() == Screen::Flying && keys.just_pressed(KeyCode::F1) {
        hud.help = !hud.help;
    }
}

fn on_activate(
    ev: On<Activate>,
    actions: Query<&HudAction>,
    mut hud: ResMut<HudState>,
    mut pc: ResMut<PilotControls>,
    mut sim: ResMut<Sim>,
    mut mode: ResMut<CameraMode>,
    mut prefs: ResMut<PanelPrefs>,
    mut weather: ResMut<Weather>,
    mut menu: MessageWriter<OpenMenu>,
    mut reset: MessageWriter<ResetFlight>,
) {
    let Ok(action) = actions.get(ev.entity) else { return };
    let c = &mut pc.0;
    match action {
        HudAction::Caution => hud.acknowledged = cautions(&sim),
        // Down one notch per press, back up from full flaps.
        HudAction::Flaps => {
            c.flaps = if c.flaps >= 0.999 { 0.0 } else { crate::input::next_detent(c.flaps, 1) };
        }
        HudAction::ParkingBrake => c.parking_brake = !c.parking_brake,
        HudAction::Instruments => {
            let p = match *mode {
                CameraMode::Chase => &mut prefs.chase,
                CameraMode::Cockpit => &mut prefs.cockpit,
            };
            *p = !*p;
        }
        HudAction::Weather => weather.refresh(),
        HudAction::Menu => {
            menu.write(OpenMenu);
        }
        HudAction::Camera => *mode = mode.next(),
        HudAction::Help => hud.help = !hud.help,
        HudAction::Pause => {
            if sim.error.is_none() {
                sim.paused = !sim.paused;
            }
        }
        HudAction::Reset => {
            reset.write(ResetFlight);
        }
    }
}

/// Conditions that light the master caution.
fn cautions(sim: &Sim) -> Vec<&'static str> {
    let s = &sim.curr;
    let mut out = Vec::new();
    if sim.error.is_some() {
        out.push("FDM FAULT");
    }
    if !s.on_ground && s.ias_kts > 25.0 && s.alpha_deg > STALL_AOA_DEG {
        out.push("STALL");
    }
    if s.ias_kts > VNE_KT {
        out.push("OVERSPEED");
    }
    if s.fuel_lbs > 0.0 && s.fuel_lbs < LOW_FUEL_LBS {
        out.push("LOW FUEL");
    }
    out
}

fn flaps_text(flaps: f64) -> String {
    let deg = (flaps * 30.0).round();
    if deg < 0.5 { "UP".into() } else { format!("{deg:.0}°") }
}

fn hms(t: f64) -> String {
    let t = t.max(0.0) as u64;
    format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
}

fn thousands(v: f64) -> String {
    let n = v.round() as i64;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

fn update_readouts(
    sim: Res<Sim>,
    pc: Res<PilotControls>,
    terrain: Res<TerrainStatus>,
    weather: Res<Weather>,
    start: Res<StartLocation>,
    time: Res<Time>,
    mut loading_until: Local<f64>,
    mut q: Query<(&Readout, &mut Text, &mut TextColor)>,
) {
    let s = &sim.curr;
    let c = &pc.0;
    let m = &weather.metar;
    let now = time.elapsed_secs_f64();
    // In motion tiles stream in short bursts; hold the indicator for a
    // second so it does not blink on and off.
    if terrain.pending > 0 {
        *loading_until = now + LOADING_HOLD_S;
    }
    let active = cautions(&sim);
    for (r, mut text, mut color) in &mut q {
        let mut tint = None;
        let value = match r {
            Readout::Aircraft => crate::sim::aircraft_id().to_uppercase(),
            Readout::Agl => thousands(s.height_agl / 0.3048),
            Readout::Heading => format!("HDG {:03.0}°", s.psi.to_degrees().rem_euclid(360.0).round() % 360.0),
            Readout::Runway => {
                if start.runway.is_empty() {
                    start.airport.clone()
                } else {
                    format!("{} RW{}", start.airport, start.runway)
                }
            }
            Readout::WxStation => {
                if m.station.is_empty() {
                    "----".into()
                } else {
                    m.station.clone()
                }
            }
            Readout::WxLine => {
                let qnh = m.qnh_hpa.map(|q| format!("QNH {q:.0}")).unwrap_or_else(|| "QNH ----".into());
                if weather.is_live() { qnh } else { format!("{qnh} · SET") }
            }
            Readout::Throttle => format!("{:.0}%", c.throttle * 100.0),
            Readout::Trim => format!("TRIM {:+.2}", c.pitch_trim),
            Readout::FlapsValue => flaps_text(c.flaps),
            Readout::CautionText => {
                tint = Some(if active.is_empty() { INK_FAINT } else { INK });
                active.first().copied().unwrap_or("NORMAL").to_string()
            }
            Readout::Wind => match (m.wind_from_deg, m.wind_kt) {
                (_, k) if k < 1.0 => "CALM".into(),
                (Some(d), k) => format!("{d:03.0}°/{k:.0} kt"),
                (None, k) => format!("VRB/{k:.0} kt"),
            },
            Readout::Ias => {
                tint = Some(if s.ias_kts > VNE_KT { ALERT } else { DATA_GREEN });
                format!("{:.0} kt", s.ias_kts)
            }
            Readout::GroundSpeed => format!("{:.0} kt", s.ground_speed_kts),
            Readout::AltMsl => format!("{} ft", thousands(s.height / 0.3048)),
            Readout::VerticalSpeed => format!("{:+.0} fpm", (s.vertical_speed_fpm / 10.0).round() * 10.0),
            Readout::Fuel => {
                if s.fuel_lbs > 0.0 {
                    tint = Some(if s.fuel_lbs < LOW_FUEL_LBS { WARN } else { DATA_GREEN });
                    format!("{:.1} gal", s.fuel_lbs / AVGAS_LBS_PER_GAL)
                } else {
                    "--".into()
                }
            }
            Readout::FlightTime => hms(s.sim_time),
            Readout::Banner => {
                let mut lines = Vec::new();
                tint = Some(INK);
                if let Some(err) = &sim.error {
                    lines.push(format!("FLIGHT MODEL ERROR: {err}  (R to reset)"));
                    tint = Some(ALERT);
                } else if sim.paused {
                    lines.push("PAUSED".to_string());
                }
                if let Some(err) = &terrain.error {
                    lines.push(format!("terrain: {}", err.chars().take(90).collect::<String>()));
                }
                if now < *loading_until {
                    lines.push("LOADING SCENERY".to_string());
                }
                if weather.status.contains("unavailable") {
                    lines.push(weather.status.clone());
                }
                lines.join("\n")
            }
        };
        if text.0 != value {
            text.0 = value;
        }
        if let Some(t) = tint
            && color.0 != t
        {
            color.0 = t;
        }
    }
}

/// Lit switches follow the state they control.
fn update_switches(
    mut commands: Commands,
    sim: Res<Sim>,
    pc: Res<PilotControls>,
    mode: Res<CameraMode>,
    prefs: Res<PanelPrefs>,
    mut hud: ResMut<HudState>,
    buttons: Query<(Entity, &HudAction, Has<Selected>)>,
    mut rudder: Query<&mut Node, With<RudderPointer>>,
) {
    let c = &pc.0;
    let active = cautions(&sim);
    // Forget acknowledgements of cautions that have cleared.
    hud.acknowledged.retain(|a| active.contains(a));
    let caution = active.iter().any(|a| !hud.acknowledged.contains(a));
    let panel = match *mode {
        CameraMode::Chase => prefs.chase,
        CameraMode::Cockpit => prefs.cockpit,
    };
    for (e, action, was) in &buttons {
        let now = match action {
            HudAction::Caution => caution,
            HudAction::Flaps => c.flaps > 0.001,
            HudAction::ParkingBrake => c.parking_brake,
            HudAction::Instruments => panel,
            HudAction::Pause => sim.paused,
            HudAction::Help => hud.help,
            _ => false,
        };
        set_selected(&mut commands, e, was, now);
    }
    for mut n in &mut rudder {
        let want = percent(50.0 + c.rudder.clamp(-1.0, 1.0) as f32 * 46.0);
        if n.left != want {
            n.left = want;
        }
    }
}

fn update_throttle(
    pc: Res<PilotControls>,
    mut fill: Query<&mut Node, (With<ThrottleFill>, Without<ThrottleHandle>)>,
    mut handle: Query<&mut Node, (With<ThrottleHandle>, Without<ThrottleFill>)>,
) {
    let p = (pc.0.throttle.clamp(0.0, 1.0) * 100.0) as f32;
    for mut n in &mut fill {
        if n.height != percent(p) {
            n.height = percent(p);
        }
    }
    for mut n in &mut handle {
        if n.bottom != percent(p) {
            n.bottom = percent(p);
        }
    }
}

/// Throttle position under the pointer, from the track's screen rectangle.
fn lever_value(pointer: Vec2, node: &ComputedNode, transform: &UiGlobalTransform) -> f64 {
    let scale = node.inverse_scale_factor();
    let center = transform.translation * scale;
    let height = node.size().y * scale;
    if height <= 0.0 {
        return 0.0;
    }
    (((center.y + height / 2.0) - pointer.y) / height).clamp(0.0, 1.0) as f64
}

fn throttle_press(
    ev: On<PointerPress>,
    tracks: Query<(&ComputedNode, &UiGlobalTransform), With<ThrottleTrack>>,
    mut pc: ResMut<PilotControls>,
) {
    if let Ok((node, t)) = tracks.get(ev.entity) {
        pc.0.throttle = lever_value(ev.pointer.position, node, t);
    }
}

fn throttle_drag(
    ev: On<PointerDrag>,
    tracks: Query<(&ComputedNode, &UiGlobalTransform), With<ThrottleTrack>>,
    mut pc: ResMut<PilotControls>,
) {
    if let Ok((node, t)) = tracks.get(ev.entity) {
        pc.0.throttle = lever_value(ev.pointer.position, node, t);
    }
}

fn update_attribution(terrain: Res<TerrainStatus>, mut q: Query<&mut Text, With<AttributionText>>) {
    for mut t in &mut q {
        if t.0 != terrain.attribution {
            t.0 = terrain.attribution.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_numbers_for_the_data_bar() {
        assert_eq!(thousands(1234.4), "1,234");
        assert_eq!(thousands(-56.0), "-56");
        assert_eq!(thousands(1_000_000.0), "1,000,000");
        assert_eq!(hms(3725.0), "1:02:05");
        assert_eq!(flaps_text(0.0), "UP");
        assert_eq!(flaps_text(2.0 / 3.0), "20°");
    }
}
