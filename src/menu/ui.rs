//! Menu layout and styling. Sizes are in viewport-height units so the menu
//! keeps its proportions at any window size.

use bevy::input_focus::AutoFocus;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::text::{EditableText, LetterSpacing, TextCursorStyle};
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::{Button, TextInput};

use super::{Action, Draft, MenuState, Panel, icons};
use crate::airports::{Airports, StartLocation};
use crate::audio::AudioState;
use crate::camera::{CameraMode, HeadLook};
use crate::instruments::PanelPrefs;
use crate::terrain::TerrainStatus;

const ACCENT: Color = Color::srgb(1.0, 0.62, 0.20);
const ACCENT_DEEP: Color = Color::srgb(0.86, 0.36, 0.08);
const SELECTED: Color = Color::srgb(0.90, 0.48, 0.12);
const INK: Color = Color::WHITE;
const INK_SOFT: Color = Color::srgba(1.0, 1.0, 1.0, 0.68);
const INK_FAINT: Color = Color::srgba(1.0, 1.0, 1.0, 0.38);
const GLASS: Color = Color::srgba(0.04, 0.06, 0.09, 0.94);
const LINE: Color = Color::srgba(1.0, 1.0, 1.0, 0.16);

/// Most airports listed for a search.
const RESULTS: usize = 6;

#[derive(Resource)]
pub struct MenuAssets {
    regular: Handle<Font>,
    medium: Handle<Font>,
    semibold: Handle<Font>,
    display: Handle<Font>,
    resume: Handle<Image>,
    new_flight: Handle<Image>,
    saved: Handle<Image>,
    school: Handle<Image>,
    settings: Handle<Image>,
    quit: Handle<Image>,
}

impl FromWorld for MenuAssets {
    fn from_world(world: &mut World) -> Self {
        let server = world.resource::<AssetServer>();
        let font = |name: &str| server.load(format!("fonts/BarlowCondensed-{name}.ttf"));
        let (regular, medium, semibold, display) =
            (font("Regular"), font("Medium"), font("SemiBold"), font("ExtraBoldItalic"));
        let mut images = world.resource_mut::<Assets<Image>>();
        Self {
            regular,
            medium,
            semibold,
            display,
            resume: images.add(icons::resume()),
            new_flight: images.add(icons::new_flight()),
            saved: images.add(icons::saved_flight()),
            school: images.add(icons::school()),
            settings: images.add(icons::settings()),
            quit: images.add(icons::quit()),
        }
    }
}

#[derive(Clone, Copy)]
enum Weight {
    Regular,
    Medium,
    SemiBold,
    Display,
}

impl MenuAssets {
    fn text(&self, s: impl Into<String>, weight: Weight, size_vh: f32, color: Color) -> impl Bundle {
        let font = match weight {
            Weight::Regular => &self.regular,
            Weight::Medium => &self.medium,
            Weight::SemiBold => &self.semibold,
            Weight::Display => &self.display,
        };
        (
            Text::new(s),
            TextFont {
                font: font.clone().into(),
                font_size: FontSize::Vh(size_vh),
                ..default()
            },
            TextColor(color),
        )
    }

    /// Small spaced capitals used for section labels.
    fn caption(&self, s: &str) -> impl Bundle {
        (self.text(s, Weight::SemiBold, 1.6, ACCENT), LetterSpacing::Px(2.5))
    }
}

#[derive(Component)]
pub struct MenuRoot;

/// The card row and the quit button: hidden while a page is open.
#[derive(Component)]
pub struct Home;

#[derive(Component)]
pub struct PanelLayer;

#[derive(Component)]
pub struct LoadingLayer;

#[derive(Component)]
pub struct LoadingText;

#[derive(Component)]
pub struct SearchInput;

#[derive(Component)]
pub struct ResultsList;

#[derive(Component)]
pub struct RunwayRow;

/// The button shows the current choice.
#[derive(Component)]
pub struct Selected;

/// How a button reacts to hover and selection.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Card,
    Chip,
    Accent,
    Ghost,
}

fn button(action: Action, look: Look, node: Node) -> impl Bundle {
    (
        Button,
        Hovered::default(),
        action,
        look,
        node,
        BackgroundColor(Color::NONE),
        BorderColor::all(LINE),
    )
}

pub fn spawn_menu(mut commands: Commands, assets: Res<MenuAssets>, menu: Res<MenuState>, start: Res<StartLocation>) {
    let a = &*assets;
    let shade = |alpha: f32| Color::srgba(0.01, 0.03, 0.07, alpha);
    commands
        .spawn((
            MenuRoot,
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect {
                    left: vw(3.5),
                    right: vw(3.5),
                    top: vh(4.5),
                    bottom: vh(6.5),
                },
                ..default()
            },
            GlobalZIndex(10),
            BackgroundGradient::from(LinearGradient::to_bottom(vec![
                ColorStop::new(shade(0.72), percent(0)),
                ColorStop::new(shade(0.0), percent(26)),
                ColorStop::new(shade(0.0), percent(46)),
                ColorStop::new(shade(0.9), percent(100)),
            ])),
        ))
        .with_children(|root| {
            top_bar(root, a, &start);
            root.spawn((
                Home,
                Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: vh(3.0),
                    ..default()
                },
            ))
            .with_children(|home| {
                cards(home, a, &menu, &start);
                home.spawn(button(
                    Action::Quit,
                    Look::Ghost,
                    Node {
                        align_items: AlignItems::Center,
                        column_gap: vh(1.1),
                        padding: UiRect::axes(vh(2.2), vh(0.8)),
                        border: px(1).all(),
                        border_radius: BorderRadius::MAX,
                        ..default()
                    },
                ))
                .with_children(|b| {
                    b.spawn((ImageNode::new(a.quit.clone()), Node { width: vh(2.4), height: vh(2.4), ..default() }));
                    b.spawn((a.text("QUIT ZV FLIGHT SIM", Weight::SemiBold, 2.0, INK), LetterSpacing::Px(2.5)));
                });
            });
            // Pages and the loading screen cover the whole window.
            root.spawn((PanelLayer, overlay(), Visibility::Hidden));
            root.spawn((LoadingLayer, overlay(), Visibility::Hidden)).with_children(|l| {
                l.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: vh(1.2),
                    ..default()
                })
                .with_children(|c| {
                    c.spawn((a.text("PREPARING YOUR FLIGHT", Weight::Display, 4.2, INK), LetterSpacing::Px(2.0)));
                    c.spawn((LoadingText, a.text("", Weight::Medium, 2.0, INK_SOFT), TextLayout::justify(Justify::Center)));
                });
            });
        });
}

/// Full-window layer centring its content over a dimmed scene.
fn overlay() -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            right: px(0),
            top: px(0),
            bottom: px(0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        BackgroundColor(Color::srgba(0.0, 0.01, 0.03, 0.55)),
    )
}

fn top_bar(root: &mut ChildSpawnerCommands, a: &MenuAssets, start: &StartLocation) {
    root.spawn(Node {
        justify_content: JustifyContent::SpaceBetween,
        align_items: AlignItems::FlexStart,
        ..default()
    })
    .with_children(|bar| {
        // Wordmark: a badge and the name.
        bar.spawn(Node {
            align_items: AlignItems::Center,
            column_gap: vh(1.8),
            ..default()
        })
        .with_children(|logo| {
            logo.spawn((
                Node {
                    width: vh(8.5),
                    height: vh(8.5),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border_radius: BorderRadius::all(vh(1.6)),
                    ..default()
                },
                BackgroundGradient::from(LinearGradient::to_bottom_right(vec![ACCENT.into(), ACCENT_DEEP.into()])),
                BoxShadow(vec![ShadowStyle {
                    color: Color::srgba(0.0, 0.0, 0.0, 0.45),
                    x_offset: px(0),
                    y_offset: vh(0.6),
                    spread_radius: px(0),
                    blur_radius: vh(2.0),
                }]),
            ))
            .with_children(|badge| {
                badge.spawn(a.text("ZV", Weight::Display, 5.0, INK));
            });
            logo.spawn(Node {
                flex_direction: FlexDirection::Column,
                ..default()
            })
            .with_children(|name| {
                name.spawn((a.text("ZV FLIGHT SIM", Weight::Display, 5.0, INK), LetterSpacing::Px(1.5)));
                name.spawn((a.text("REAL-WORLD VFR FLYING", Weight::SemiBold, 1.6, ACCENT), LetterSpacing::Px(4.0)));
            });
        });
        // Pilot chip: aircraft and home airport.
        bar.spawn((
            Node {
                align_items: AlignItems::Center,
                column_gap: vh(1.2),
                padding: UiRect {
                    left: vh(0.6),
                    right: vh(2.4),
                    top: vh(0.6),
                    bottom: vh(0.6),
                },
                border: px(1).all(),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.05, 0.08, 0.55)),
            BorderColor::all(LINE),
        ))
        .with_children(|chip| {
            chip.spawn((
                Node {
                    width: vh(5.2),
                    height: vh(5.2),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
                BackgroundGradient::from(LinearGradient::to_bottom(vec![
                    Color::srgb(0.27, 0.55, 0.92).into(),
                    Color::srgb(0.10, 0.24, 0.52).into(),
                ])),
            ))
            .with_children(|avatar| {
                avatar.spawn((ImageNode::new(a.new_flight.clone()), Node { width: vh(3.2), height: vh(3.2), ..default() }));
            });
            chip.spawn(Node {
                flex_direction: FlexDirection::Column,
                ..default()
            })
            .with_children(|who| {
                who.spawn((a.text("CAPTAIN", Weight::SemiBold, 2.0, INK), LetterSpacing::Px(1.5)));
                let aircraft = std::env::var("ZV_AIRCRAFT").unwrap_or_else(|_| "c172p".into()).to_uppercase();
                who.spawn(a.text(format!("{aircraft}  ·  {}", start.airport), Weight::Medium, 1.6, INK_SOFT));
            });
        });
    });
}

struct Card {
    action: Action,
    title: String,
    subtitle: String,
    icon: Handle<Image>,
    tint: (Color, Color),
    enabled: bool,
    /// Not built yet (as opposed to unavailable right now).
    soon: bool,
}

fn cards(home: &mut ChildSpawnerCommands, a: &MenuAssets, menu: &MenuState, start: &StartLocation) {
    let resume = if menu.in_flight {
        Card {
            action: Action::Resume,
            title: "RESUME FLIGHT".into(),
            subtitle: format!("{}  ·  runway {}", start.airport, start.runway),
            icon: a.resume.clone(),
            tint: (Color::srgb(0.10, 0.42, 0.46), Color::srgb(0.03, 0.14, 0.20)),
            enabled: true,
            soon: false,
        }
    } else {
        Card {
            action: Action::Resume,
            title: "RESUME LAST FLIGHT".into(),
            subtitle: menu.last.as_ref().map_or_else(
                || "No saved flight yet".into(),
                |l| format!("{}  ·  where you left off", l.airport),
            ),
            icon: a.resume.clone(),
            tint: (Color::srgb(0.10, 0.42, 0.46), Color::srgb(0.03, 0.14, 0.20)),
            enabled: menu.last.is_some(),
            soon: false,
        }
    };
    let list = [
        resume,
        Card {
            action: Action::OpenNewFlight,
            title: "NEW FLIGHT".into(),
            subtitle: "Airport, runway and weather".into(),
            icon: a.new_flight.clone(),
            tint: (Color::srgb(0.20, 0.45, 0.85), Color::srgb(0.05, 0.12, 0.32)),
            enabled: true,
            soon: false,
        },
        Card {
            action: Action::Resume,
            title: "LOAD SAVED FLIGHT".into(),
            subtitle: "Flight logbook".into(),
            icon: a.saved.clone(),
            tint: (Color::srgb(0.32, 0.36, 0.44), Color::srgb(0.08, 0.10, 0.14)),
            enabled: false,
            soon: true,
        },
        Card {
            action: Action::Resume,
            title: "FLIGHT SCHOOL".into(),
            subtitle: "Guided lessons".into(),
            icon: a.school.clone(),
            tint: (Color::srgb(0.42, 0.28, 0.62), Color::srgb(0.12, 0.07, 0.20)),
            enabled: false,
            soon: true,
        },
        Card {
            action: Action::OpenSettings,
            title: "SETTINGS".into(),
            subtitle: "Sound, view and controls".into(),
            icon: a.settings.clone(),
            tint: (Color::srgb(0.30, 0.33, 0.38), Color::srgb(0.07, 0.08, 0.10)),
            enabled: true,
            soon: false,
        },
    ];
    home.spawn(Node {
        width: percent(100),
        max_width: vh(165),
        column_gap: vh(1.8),
        ..default()
    })
    .with_children(|row| {
        for card in list {
            let mut e = row.spawn((
                button(
                    card.action,
                    Look::Card,
                    Node {
                        flex_grow: 1.0,
                        flex_basis: px(0),
                        height: vh(31),
                        flex_direction: FlexDirection::Column,
                        justify_content: JustifyContent::SpaceBetween,
                        padding: vh(2.2).all(),
                        border: px(1.5).all(),
                        border_radius: BorderRadius::all(vh(1.3)),
                        ..default()
                    },
                ),
                BackgroundGradient::from(LinearGradient::to_bottom(vec![
                    card.tint.0.with_alpha(0.82).into(),
                    card.tint.1.with_alpha(0.9).into(),
                ])),
                BoxShadow(vec![ShadowStyle {
                    color: Color::srgba(0.0, 0.0, 0.0, 0.5),
                    x_offset: px(0),
                    y_offset: vh(0.8),
                    spread_radius: px(0),
                    blur_radius: vh(2.4),
                }]),
            ));
            if !card.enabled {
                e.insert(InteractionDisabled);
            }
            let fade = if card.enabled { 1.0 } else { 0.4 };
            e.with_children(|c| {
                c.spawn(Node { height: vh(2.4), ..default() }).with_children(|top| {
                    if card.soon {
                        top.spawn((
                            Node {
                                padding: UiRect::axes(vh(0.9), vh(0.2)),
                                border_radius: BorderRadius::MAX,
                                ..default()
                            },
                            BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.14)),
                        ))
                        .with_children(|b| {
                            b.spawn((a.text("COMING SOON", Weight::SemiBold, 1.3, INK_SOFT), LetterSpacing::Px(1.5)));
                        });
                    }
                });
                c.spawn((
                    ImageNode::new(card.icon).with_color(Color::srgba(1.0, 1.0, 1.0, fade)),
                    Node {
                        width: vh(11),
                        height: vh(11),
                        align_self: AlignSelf::Center,
                        ..default()
                    },
                ));
                c.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: vh(0.3),
                    ..default()
                })
                .with_children(|label| {
                    label.spawn((
                        a.text(card.title, Weight::SemiBold, 2.6, INK.with_alpha(fade)),
                        LetterSpacing::Px(1.2),
                    ));
                    label.spawn(a.text(card.subtitle, Weight::Regular, 1.7, INK_SOFT.with_alpha(0.68 * fade)));
                });
            });
        }
    });
}

pub fn despawn_menu(mut commands: Commands, roots: Query<Entity, With<MenuRoot>>) {
    for e in &roots {
        commands.entity(e).despawn();
    }
}

/// Shows the open page, or the home cards, or the loading screen.
pub fn sync_panel(
    mut commands: Commands,
    menu: Res<MenuState>,
    assets: Res<MenuAssets>,
    layer: Query<Entity, With<PanelLayer>>,
    mut vis: ParamSet<(
        Query<&mut Visibility, With<PanelLayer>>,
        Query<&mut Visibility, With<Home>>,
        Query<&mut Visibility, With<LoadingLayer>>,
    )>,
    mut shown: Local<Option<Panel>>,
    mut fresh: Local<Option<Entity>>,
) {
    let Ok(layer) = layer.single() else { return };
    // The menu is rebuilt each time it opens: start from an empty layer.
    if *fresh != Some(layer) {
        *fresh = Some(layer);
        *shown = None;
    }
    if *shown != menu.panel {
        *shown = menu.panel;
        commands.entity(layer).despawn_related::<Children>();
        if let Some(panel) = menu.panel {
            commands.entity(layer).with_children(|l| match panel {
                Panel::NewFlight => new_flight_page(l, &assets),
                Panel::Settings => settings_page(l, &assets),
            });
        }
    }
    let loading = menu.loading.is_some();
    let show = |on: bool| if on { Visibility::Inherited } else { Visibility::Hidden };
    for mut v in &mut vis.p0() {
        v.set_if_neq(show(menu.panel.is_some() && !loading));
    }
    for mut v in &mut vis.p1() {
        v.set_if_neq(show(menu.panel.is_none() && !loading));
    }
    for mut v in &mut vis.p2() {
        v.set_if_neq(show(loading));
    }
}

fn page(l: &mut ChildSpawnerCommands, a: &MenuAssets, title: &str, body: impl FnOnce(&mut ChildSpawnerCommands)) {
    l.spawn((
        Node {
            width: vh(112),
            max_width: vw(92),
            flex_direction: FlexDirection::Column,
            row_gap: vh(2.0),
            padding: vh(3.6).all(),
            border: px(1).all(),
            border_radius: BorderRadius::all(vh(1.6)),
            ..default()
        },
        BackgroundColor(GLASS),
        BorderColor::all(LINE),
        BoxShadow(vec![ShadowStyle {
            color: Color::srgba(0.0, 0.0, 0.0, 0.6),
            x_offset: px(0),
            y_offset: vh(1.0),
            spread_radius: px(0),
            blur_radius: vh(4.0),
        }]),
    ))
    .with_children(|p| {
        p.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|head| {
            head.spawn((a.text(title, Weight::Display, 4.2, INK), LetterSpacing::Px(1.5)));
            head.spawn(button(
                Action::ClosePanel,
                Look::Ghost,
                Node {
                    padding: vh(0.8).all(),
                    border: px(1).all(),
                    border_radius: BorderRadius::MAX,
                    ..default()
                },
            ))
            .with_children(|b| {
                b.spawn((ImageNode::new(a.quit.clone()), Node { width: vh(2.4), height: vh(2.4), ..default() }));
            });
        });
        body(p);
    });
}

fn chip(p: &mut ChildSpawnerCommands, a: &MenuAssets, action: Action, label: &str) {
    p.spawn(button(
        action,
        Look::Chip,
        Node {
            padding: UiRect::axes(vh(1.8), vh(0.8)),
            border: px(1).all(),
            border_radius: BorderRadius::all(vh(0.7)),
            ..default()
        },
    ))
    .with_children(|b| {
        b.spawn((a.text(label, Weight::SemiBold, 1.9, INK), LetterSpacing::Px(1.0)));
    });
}

/// A labelled group of chips.
fn choice(p: &mut ChildSpawnerCommands, a: &MenuAssets, caption: &str, options: Vec<(Action, &str)>) {
    p.spawn(Node {
        flex_direction: FlexDirection::Column,
        row_gap: vh(0.9),
        ..default()
    })
    .with_children(|g| {
        g.spawn(a.caption(caption));
        g.spawn(Node {
            column_gap: vh(0.8),
            ..default()
        })
        .with_children(|row| {
            for (action, label) in options {
                chip(row, a, action, label);
            }
        });
    });
}

fn new_flight_page(l: &mut ChildSpawnerCommands, a: &MenuAssets) {
    page(l, a, "NEW FLIGHT", |p| {
        p.spawn(Node {
            flex_direction: FlexDirection::Column,
            row_gap: vh(0.9),
            ..default()
        })
        .with_children(|g| {
            g.spawn(a.caption("DEPARTURE AIRPORT"));
            g.spawn((
                SearchInput,
                TextInput,
                EditableText {
                    allow_newlines: false,
                    max_characters: Some(40),
                    ..default()
                },
                TextLayout::no_wrap(),
                TextFont {
                    font: a.medium.clone().into(),
                    font_size: FontSize::Vh(2.6),
                    ..default()
                },
                TextColor(INK),
                TextCursorStyle::default(),
                AutoFocus,
                Node {
                    width: percent(100),
                    padding: UiRect::axes(vh(1.6), vh(1.0)),
                    border: px(1).all(),
                    border_radius: BorderRadius::all(vh(0.8)),
                    ..default()
                },
                BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.06)),
                BorderColor::all(Color::srgba(1.0, 1.0, 1.0, 0.28)),
            ));
            g.spawn(a.text(
                "Type an ICAO or IATA code, a name or a city, such as WADD or Surabaya, then pick from the list",
                Weight::Regular,
                1.6,
                INK_FAINT,
            ));
            g.spawn((
                ResultsList,
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: vh(0.4),
                    min_height: vh(RESULTS as f32 * 4.3),
                    ..default()
                },
            ));
        });
        p.spawn(Node {
            flex_direction: FlexDirection::Column,
            row_gap: vh(0.9),
            ..default()
        })
        .with_children(|g| {
            g.spawn(a.caption("RUNWAY"));
            g.spawn((
                RunwayRow,
                Node {
                    column_gap: vh(0.8),
                    row_gap: vh(0.8),
                    flex_wrap: FlexWrap::Wrap,
                    min_height: vh(4.2),
                    ..default()
                },
            ));
        });
        p.spawn(Node {
            column_gap: vh(5.0),
            ..default()
        })
        .with_children(|row| {
            choice(
                row,
                a,
                "START",
                vec![(Action::Airborne(false), "ON THE RUNWAY"), (Action::Airborne(true), "IN THE AIR  ·  3000 FT")],
            );
            choice(
                row,
                a,
                "WEATHER",
                vec![(Action::LiveWeather(true), "LIVE METAR"), (Action::LiveWeather(false), "CLEAR SKIES")],
            );
        });
        footer(p, a, "START FLIGHT", Action::StartFlight);
    });
}

fn footer(p: &mut ChildSpawnerCommands, a: &MenuAssets, label: &str, action: Action) {
    p.spawn(Node {
        justify_content: JustifyContent::FlexEnd,
        column_gap: vh(1.2),
        margin: UiRect::top(vh(1.0)),
        ..default()
    })
    .with_children(|row| {
        if action != Action::ClosePanel {
            row.spawn(button(
                Action::ClosePanel,
                Look::Ghost,
                Node {
                    padding: UiRect::axes(vh(2.6), vh(1.1)),
                    border: px(1).all(),
                    border_radius: BorderRadius::all(vh(0.8)),
                    ..default()
                },
            ))
            .with_children(|b| {
                b.spawn((a.text("CANCEL", Weight::SemiBold, 2.1, INK), LetterSpacing::Px(1.5)));
            });
        }
        row.spawn(button(
            action,
            Look::Accent,
            Node {
                padding: UiRect::axes(vh(3.6), vh(1.1)),
                border: px(1).all(),
                border_radius: BorderRadius::all(vh(0.8)),
                ..default()
            },
        ))
        .with_children(|b| {
            b.spawn((a.text(label, Weight::SemiBold, 2.1, INK), LetterSpacing::Px(1.5)));
        });
    });
}

fn settings_page(l: &mut ChildSpawnerCommands, a: &MenuAssets) {
    page(l, a, "SETTINGS", |p| {
        p.spawn(Node {
            column_gap: vh(5.0),
            row_gap: vh(2.0),
            flex_wrap: FlexWrap::Wrap,
            ..default()
        })
        .with_children(|row| {
            choice(row, a, "SOUND", vec![(Action::Sound(true), "ON"), (Action::Sound(false), "OFF")]);
            choice(
                row,
                a,
                "VIEW",
                vec![(Action::View(CameraMode::Chase), "CHASE"), (Action::View(CameraMode::Cockpit), "COCKPIT")],
            );
            choice(
                row,
                a,
                "INSTRUMENT OVERLAY",
                vec![(Action::Overlay(true), "SHOW"), (Action::Overlay(false), "HIDE")],
            );
            choice(
                row,
                a,
                "FIELD OF VIEW",
                [50, 60, 70, 80].map(|d| (Action::Fov(d), FOV_LABELS[(d as usize - 50) / 10])).to_vec(),
            );
        });
        p.spawn(Node {
            flex_direction: FlexDirection::Column,
            row_gap: vh(0.9),
            ..default()
        })
        .with_children(|g| {
            g.spawn(a.caption("CONTROLS"));
            g.spawn(a.text(
                format!("{}\nEsc menu   M mute   middle click reset view", crate::hud::HELP),
                Weight::Regular,
                1.8,
                INK_SOFT,
            ));
        });
        footer(p, a, "DONE", Action::ClosePanel);
    });
}

const FOV_LABELS: [&str; 4] = ["50°", "60°", "70°", "80°"];

/// Lists airports matching the search box; Enter picks the first.
pub fn search(
    mut commands: Commands,
    assets: Res<MenuAssets>,
    airports: Res<Airports>,
    draft: Res<Draft>,
    keys: Res<ButtonInput<KeyCode>>,
    input: Query<&EditableText, With<SearchInput>>,
    list: Query<(Entity, Ref<ResultsList>)>,
    mut queue: ResMut<super::Actions>,
    mut last: Local<String>,
    mut first: Local<Option<String>>,
) {
    let (Ok(text), Ok((list, marker))) = (input.single(), list.single()) else { return };
    let query = text.value().to_string();
    if keys.just_pressed(KeyCode::Enter)
        && let Some(code) = first.clone()
    {
        queue.0.push(Action::PickAirport(code));
    }
    if query == *last && !marker.is_added() {
        return;
    }
    *last = query.clone();
    let db = &airports.0;
    let hits = if query.trim().is_empty() {
        db.airport(&draft.airport).into_iter().collect()
    } else {
        db.search(&query, RESULTS)
    };
    *first = hits.first().map(|h| h.ident.clone());
    commands.entity(list).despawn_related::<Children>();
    let a = &*assets;
    commands.entity(list).with_children(|l| {
        if hits.is_empty() {
            l.spawn(a.text("No airport with a runway matches", Weight::Regular, 1.9, INK_FAINT));
        }
        for apt in hits {
            l.spawn(button(
                Action::PickAirport(apt.ident.clone()),
                Look::Chip,
                Node {
                    column_gap: vh(1.8),
                    align_items: AlignItems::Center,
                    padding: UiRect::axes(vh(1.4), vh(0.6)),
                    border: px(1).all(),
                    border_radius: BorderRadius::all(vh(0.6)),
                    ..default()
                },
            ))
            .with_children(|b| {
                b.spawn((
                    a.text(apt.ident.clone(), Weight::SemiBold, 2.2, INK),
                    Node { width: vh(9), ..default() },
                ));
                b.spawn(a.text(apt.name.clone(), Weight::Regular, 2.0, INK_SOFT));
                b.spawn(a.text(
                    format!("{:.0} ft", apt.elevation / crate::geo::FT_TO_M),
                    Weight::Regular,
                    1.7,
                    INK_FAINT,
                ));
            });
        }
    });
}

/// Runway ends of the chosen airport.
pub fn runway_row(
    mut commands: Commands,
    assets: Res<MenuAssets>,
    airports: Res<Airports>,
    draft: Res<Draft>,
    row: Query<(Entity, Ref<RunwayRow>)>,
    mut last: Local<String>,
) {
    let Ok((row, marker)) = row.single() else { return };
    if draft.airport == *last && !marker.is_added() {
        return;
    }
    last.clone_from(&draft.airport);
    let idents = airports.0.runway_idents(&draft.airport);
    commands.entity(row).despawn_related::<Children>();
    let a = &*assets;
    commands.entity(row).with_children(|r| {
        if idents.is_empty() {
            r.spawn(a.text("Pick an airport first", Weight::Regular, 1.9, INK_FAINT));
        }
        for id in idents {
            chip(r, a, Action::PickRunway(id.clone()), &id);
        }
    });
}

/// Marks the buttons that show the current choices.
pub fn mark_selected(
    mut commands: Commands,
    draft: Res<Draft>,
    audio: Option<Res<AudioState>>,
    view: Res<CameraMode>,
    prefs: Res<PanelPrefs>,
    look: Res<HeadLook>,
    buttons: Query<(Entity, &Action, Has<Selected>)>,
) {
    for (e, action, was) in &buttons {
        let now = match action {
            Action::PickAirport(c) => *c == draft.airport,
            Action::PickRunway(r) => *r == draft.runway,
            Action::Airborne(b) => *b == draft.airborne,
            Action::LiveWeather(b) => *b == draft.live_weather,
            Action::Sound(on) => audio.as_ref().is_some_and(|a| a.muted != *on),
            Action::View(m) => *view == *m,
            Action::Overlay(on) => {
                let cur = match *view {
                    CameraMode::Chase => prefs.chase,
                    CameraMode::Cockpit => prefs.cockpit,
                };
                cur == *on
            }
            Action::Fov(d) => (look.fov_deg - *d as f32).abs() < 0.5,
            _ => false,
        };
        if now != was {
            if now {
                commands.entity(e).insert(Selected);
            } else {
                commands.entity(e).remove::<Selected>();
            }
        }
    }
}

pub fn style_buttons(
    mut buttons: Query<(
        &Look,
        &Hovered,
        Has<Selected>,
        Has<InteractionDisabled>,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
) {
    for (look, hovered, selected, disabled, mut bg, mut border) in &mut buttons {
        let hot = hovered.get() && !disabled;
        let (b, e) = match look {
            Look::Card if disabled => (Color::NONE, Color::srgba(1.0, 1.0, 1.0, 0.07)),
            Look::Card if hot => (Color::srgba(1.0, 1.0, 1.0, 0.06), ACCENT),
            Look::Card => (Color::NONE, LINE),
            Look::Chip if selected => (SELECTED, ACCENT),
            Look::Chip if hot => (Color::srgba(1.0, 1.0, 1.0, 0.14), Color::srgba(1.0, 1.0, 1.0, 0.3)),
            Look::Chip => (Color::srgba(1.0, 1.0, 1.0, 0.05), LINE),
            Look::Accent if hot => (ACCENT, ACCENT),
            Look::Accent => (SELECTED, SELECTED),
            Look::Ghost if hot => (Color::srgba(1.0, 1.0, 1.0, 0.14), Color::srgba(1.0, 1.0, 1.0, 0.45)),
            Look::Ghost => (Color::srgba(0.0, 0.0, 0.0, 0.2), Color::srgba(1.0, 1.0, 1.0, 0.25)),
        };
        if bg.0 != b {
            bg.0 = b;
        }
        let want = BorderColor::all(e);
        if *border != want {
            *border = want;
        }
    }
}

pub fn loading_text(
    menu: Res<MenuState>,
    terrain: Res<TerrainStatus>,
    time: Res<Time>,
    mut text: Query<&mut Text, With<LoadingText>>,
) {
    let (Some(loading), Ok(mut text)) = (menu.loading.as_ref(), text.single_mut()) else { return };
    let dots = ".".repeat(1 + (time.elapsed_secs() * 2.0) as usize % 3);
    let target = terrain.max_zoom.saturating_sub(super::DETAIL_MARGIN).max(1) as u32;
    let pct = (100 * terrain.zoom_here as u32 / target).min(100);
    let s = format!("{}\nLoading scenery{dots:<3}  {pct}%", loading.label);
    if text.0 != s {
        text.0 = s;
    }
}
