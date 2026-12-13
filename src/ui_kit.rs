//! Shared look for the menu and the flight HUD: fonts, colours and buttons
//! that react to hover and state. Sizes are in viewport-height units so the
//! interface keeps its proportions at any window size.

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::text::LetterSpacing;
use bevy::ui::InteractionDisabled;
use bevy::ui_widgets::Button;

pub const ACCENT: Color = Color::srgb(1.0, 0.62, 0.20);
pub const ACCENT_DEEP: Color = Color::srgb(0.86, 0.36, 0.08);
pub const SELECTED: Color = Color::srgb(0.90, 0.48, 0.12);
pub const INK: Color = Color::WHITE;
pub const INK_SOFT: Color = Color::srgba(1.0, 1.0, 1.0, 0.68);
pub const INK_FAINT: Color = Color::srgba(1.0, 1.0, 1.0, 0.38);
pub const GLASS: Color = Color::srgba(0.04, 0.06, 0.09, 0.94);
/// Lighter glass for the flight HUD, so the scene shows through.
pub const HUD_GLASS: Color = Color::srgba(0.03, 0.05, 0.08, 0.62);
pub const LINE: Color = Color::srgba(1.0, 1.0, 1.0, 0.16);
pub const GOOD: Color = Color::srgb(0.36, 0.86, 0.46);
pub const WARN: Color = Color::srgb(1.0, 0.72, 0.18);
pub const ALERT: Color = Color::srgb(0.95, 0.26, 0.22);

#[derive(Resource, Clone)]
pub struct UiFonts {
    regular: Handle<Font>,
    medium: Handle<Font>,
    semibold: Handle<Font>,
    display: Handle<Font>,
}

impl FromWorld for UiFonts {
    fn from_world(world: &mut World) -> Self {
        let server = world.resource::<AssetServer>();
        let font = |name: &str| server.load(format!("fonts/BarlowCondensed-{name}.ttf"));
        Self {
            regular: font("Regular"),
            medium: font("Medium"),
            semibold: font("SemiBold"),
            display: font("ExtraBoldItalic"),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
    Display,
}

impl UiFonts {
    pub fn font(&self, weight: Weight, size_vh: f32) -> TextFont {
        let font = match weight {
            Weight::Regular => &self.regular,
            Weight::Medium => &self.medium,
            Weight::SemiBold => &self.semibold,
            Weight::Display => &self.display,
        };
        TextFont {
            font: font.clone().into(),
            font_size: FontSize::Vh(size_vh),
            ..default()
        }
    }

    pub fn text(&self, s: impl Into<String>, weight: Weight, size_vh: f32, color: Color) -> impl Bundle {
        (Text::new(s), self.font(weight, size_vh), TextColor(color))
    }

    /// Small spaced capitals used for labels.
    pub fn caption(&self, s: &str) -> impl Bundle {
        (self.text(s, Weight::SemiBold, 1.6, ACCENT), LetterSpacing::Px(2.5))
    }
}

/// The button is on / shows the current choice.
#[derive(Component)]
pub struct Selected;

/// How a button reacts to hover and selection.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Card,
    Chip,
    Accent,
    Ghost,
    /// Flight HUD switch: lit in the accent colour while selected.
    Switch,
    /// Master caution: flashes while selected.
    Caution,
}

pub fn button(look: Look, node: Node) -> impl Bundle {
    (
        Button,
        Hovered::default(),
        look,
        node,
        BackgroundColor(Color::NONE),
        BorderColor::all(LINE),
    )
}

pub fn set_selected(commands: &mut Commands, e: Entity, was: bool, now: bool) {
    if now != was {
        if now {
            commands.entity(e).insert(Selected);
        } else {
            commands.entity(e).remove::<Selected>();
        }
    }
}

pub fn style_buttons(
    time: Res<Time>,
    mut buttons: Query<(
        &Look,
        &Hovered,
        Has<Selected>,
        Has<InteractionDisabled>,
        &mut BackgroundColor,
        &mut BorderColor,
    )>,
) {
    let flash = (time.elapsed_secs() * 2.5).fract() < 0.6;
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
            Look::Switch if selected => (SELECTED.with_alpha(0.85), ACCENT),
            Look::Switch if hot => (Color::srgba(0.12, 0.15, 0.2, 0.8), Color::srgba(1.0, 1.0, 1.0, 0.45)),
            Look::Switch => (HUD_GLASS, LINE),
            Look::Caution if selected && flash => (ALERT.with_alpha(0.9), ALERT),
            Look::Caution if selected => (ALERT.with_alpha(0.35), ALERT),
            Look::Caution if hot => (Color::srgba(0.12, 0.15, 0.2, 0.8), Color::srgba(1.0, 1.0, 1.0, 0.45)),
            Look::Caution => (HUD_GLASS, LINE),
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

pub struct UiKitPlugin;

impl Plugin for UiKitPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UiFonts>().add_systems(PostUpdate, style_buttons);
    }
}
