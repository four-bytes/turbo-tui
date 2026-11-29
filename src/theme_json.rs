//! JSON theme serialization/deserialization.
//!
//! This module is only available when the `json-themes` feature is enabled.
//! It provides a serializable data model for themes and conversion to/from
//! the internal `Theme` struct.
//!
//! # JSON Format
//!
//! Colors can be specified as:
//! - Named CGA colors: `"Black"`, `"Blue"`, `"Green"`, `"Cyan"`, `"Red"`,
//!   `"Magenta"`, `"Yellow"`, `"Gray"`, `"DarkGray"`, `"LightBlue"`,
//!   `"LightGreen"`, `"LightCyan"`, `"LightRed"`, `"LightMagenta"`,
//!   `"White"`
//! - RGB hex: `"#1E1E1E"` or `"#ff0000"`
//!
//! Border character sets can be:
//! - Named presets: `"double"`, `"single"`, `"bold"`, `"round"`
//! - Custom: `{ "tl": "╔", "tr": "╗", "bl": "╚", "br": "╝", "h": "═", "v": "║" }`
//!
//! Scrollbar behaviour (all fields optional, defaults keep older themes intact):
//! - `scrollbar.thumb_min_h` / `scrollbar.thumb_min_v`: minimum thumb length in
//!   cells (default `1`). Drawing, drag and hit-testing read the same value.
//! - `scrollbar.track_disabled` / `thumb_disabled` / `arrows_disabled`: pens used
//!   when the content fits (range 0). They default to the matching `*_inactive`
//!   pen; a disabled bar draws no thumb and ignores clicks.
//! - `scrollbar_inactive`: `"dim"` (default) renders unfocused scrollbars with
//!   the muted inactive pens, `"hidden"` omits them entirely so the frame border
//!   shows instead (Windows style).
//!
//! # Example
//!
//! ```json
//! {
//!   "name": "My Theme",
//!   "desktop": {
//!     "bg": { "fg": "DarkGray", "bg": "#181818" },
//!     "char": " "
//!   },
//!   "borders": {
//!     "window": "double",
//!     "menu": {
//!       "chars": "single",
//!       "sep_l": "├",
//!       "sep_r": "┤"
//!     }
//!   },
//!   "window": { ... },
//!   "dialog": { ... },
//!   "single_frame": { ... },
//!   "menu_bar": { ... },
//!   "menu_box": { ... },
//!   "status_bar": { ... },
//!   "button": { ... },
//!   "static_text": { "fg": "Yellow", "bg": "Blue" },
//!   "link": { "fg": "LightCyan", "bg": "Blue", "underline": true },
//!   "scrollbar_inactive": "dim",
//!   "scrollbar": { "thumb_min_h": 3, "thumb_min_v": 3, ... },
//!   "cursor": { "shape": "bar", "blink": true, "width_px": 2 }
//! }
//! ```

use crate::core::{Color, Modifier, Style};
use crate::cursor::CursorShape;
use crate::theme::{ButtonSide, ScrollbarInactive, Theme};
use serde::{Deserialize, Serialize};
use std::path::Path;

// ============================================================================
// Color representation
// ============================================================================

/// A color value that can be serialized to/from JSON.
///
/// Supports named CGA colors and RGB hex values.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum ColorValue {
    /// Named color: `"Blue"`, `"White"`, `"#1E1E1E"`, etc.
    Named(String),
}

impl ColorValue {
    /// Convert to a core `Color`.
    ///
    /// Returns `None` if the color name is invalid.
    fn to_color(&self) -> Option<Color> {
        let ColorValue::Named(name) = self;
        let name_lower = name.to_lowercase();

        // RGB hex: #RRGGBB
        if let Some(hex) = name.strip_prefix('#') {
            if hex.len() == 6 {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                return Some(Color::Rgb(r, g, b));
            }
            return None;
        }

        // Named CGA colors
        match name_lower.as_str() {
            "black" => Some(Color::Black),
            "blue" => Some(Color::Blue),
            "green" => Some(Color::Green),
            "cyan" => Some(Color::Cyan),
            "red" => Some(Color::Red),
            "magenta" => Some(Color::Magenta),
            "yellow" => Some(Color::Yellow),
            "gray" | "grey" | "lightgray" | "lightgrey" => Some(Color::Gray),
            "darkgray" | "darkgrey" => Some(Color::DarkGray),
            "lightblue" => Some(Color::LightBlue),
            "lightgreen" => Some(Color::LightGreen),
            "lightcyan" => Some(Color::LightCyan),
            "lightred" => Some(Color::LightRed),
            "lightmagenta" => Some(Color::LightMagenta),
            "lightyellow" => Some(Color::LightYellow),
            "white" => Some(Color::White),
            _ => None,
        }
    }

    /// Create from a core `Color`.
    fn from_color(color: Color) -> Self {
        let name = match color {
            Color::Black => "Black".to_owned(),
            Color::Blue => "Blue".to_owned(),
            Color::Green => "Green".to_owned(),
            Color::Cyan => "Cyan".to_owned(),
            Color::Red => "Red".to_owned(),
            Color::Magenta => "Magenta".to_owned(),
            Color::Yellow => "Yellow".to_owned(),
            Color::Gray => "Gray".to_owned(),
            Color::DarkGray => "DarkGray".to_owned(),
            Color::LightBlue => "LightBlue".to_owned(),
            Color::LightGreen => "LightGreen".to_owned(),
            Color::LightCyan => "LightCyan".to_owned(),
            Color::LightRed => "LightRed".to_owned(),
            Color::LightMagenta => "LightMagenta".to_owned(),
            Color::LightYellow => "LightYellow".to_owned(),
            Color::White | Color::Reset | Color::Indexed(_) => "White".to_owned(),
            Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        };
        ColorValue::Named(name)
    }
}

// ============================================================================
// Style representation
// ============================================================================

/// A style value with foreground, background, and modifiers.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StyleValue {
    /// Foreground color.
    pub fg: ColorValue,
    /// Background color.
    pub bg: ColorValue,
    /// Bold modifier.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    /// Underline modifier.
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_false(v: &bool) -> bool {
    !v
}

impl StyleValue {
    /// Convert to a core `Style`.
    fn to_style(&self) -> Style {
        let mut style = Style::default();
        if let Some(fg) = self.fg.to_color() {
            style = style.fg(fg);
        }
        if let Some(bg) = self.bg.to_color() {
            style = style.bg(bg);
        }
        if self.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if self.underline {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        style
    }

    /// Create from a core `Style`.
    fn from_style(style: Style) -> Self {
        Self {
            fg: style.fg.map_or_else(
                || ColorValue::Named("White".to_owned()),
                ColorValue::from_color,
            ),
            bg: style.bg.map_or_else(
                || ColorValue::Named("Black".to_owned()),
                ColorValue::from_color,
            ),
            bold: style.add_modifier.contains(Modifier::BOLD),
            underline: style.add_modifier.contains(Modifier::UNDERLINED),
        }
    }

    /// Derive a visibly distinct hover pen from an idle scrollbar pen.
    ///
    /// Foreground and background are swapped, which preserves the contrast
    /// ratio. A pen whose foreground and background resolve to the same colour
    /// cannot be inverted, so it falls back to white on black.
    fn hover_pen(&self) -> Self {
        let mut hover = Self {
            fg: self.bg.clone(),
            bg: self.fg.clone(),
            bold: self.bold,
            underline: self.underline,
        };
        let indistinguishable = hover.fg == hover.bg || hover.fg.to_color() == hover.bg.to_color();
        if indistinguishable {
            hover.fg = ColorValue::Named("White".to_owned());
            hover.bg = ColorValue::Named("Black".to_owned());
        }
        hover
    }
}

impl Default for StyleValue {
    fn default() -> Self {
        Self {
            fg: ColorValue::Named("White".to_owned()),
            bg: ColorValue::Named("Black".to_owned()),
            bold: false,
            underline: false,
        }
    }
}

// ============================================================================
// Border character sets
// ============================================================================

/// Named border character set presets.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BorderPreset {
    /// Double-line: ╔═╗║╚╝
    Double,
    /// Single-line: ┌─┐│└┘
    Single,
    /// Bold/thick: ┏━┓┃┗┛
    Bold,
    /// Rounded: ╭─╮│╰╯
    Round,
    /// No visible borders (spaces).
    None,
}

impl BorderPreset {
    /// Get the (tl, tr, bl, br, h, v) characters for this preset.
    fn chars(&self) -> (char, char, char, char, char, char) {
        match self {
            Self::Double => ('╔', '╗', '╚', '╝', '═', '║'),
            Self::Single => ('┌', '┐', '└', '┘', '─', '│'),
            Self::Bold => ('┏', '┓', '┗', '┛', '━', '┃'),
            Self::Round => ('╭', '╮', '╰', '╯', '─', '│'),
            Self::None => (' ', ' ', ' ', ' ', ' ', ' '),
        }
    }
}

/// Custom border characters.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomBorderChars {
    /// Top-left corner.
    pub tl: String,
    /// Top-right corner.
    pub tr: String,
    /// Bottom-left corner.
    pub bl: String,
    /// Bottom-right corner.
    pub br: String,
    /// Horizontal line.
    pub h: String,
    /// Vertical line.
    pub v: String,
}

/// Border character configuration — preset name or custom characters.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BorderChars {
    /// A named preset.
    Preset(BorderPreset),
    /// Custom characters.
    Custom(CustomBorderChars),
}

impl BorderChars {
    /// Get the (tl, tr, bl, br, h, v) characters.
    fn chars(&self) -> (char, char, char, char, char, char) {
        match self {
            Self::Preset(p) => p.chars(),
            Self::Custom(c) => {
                let tl = c.tl.chars().next().unwrap_or('┌');
                let tr = c.tr.chars().next().unwrap_or('┐');
                let bl = c.bl.chars().next().unwrap_or('└');
                let br = c.br.chars().next().unwrap_or('┘');
                let h = c.h.chars().next().unwrap_or('─');
                let v = c.v.chars().next().unwrap_or('│');
                (tl, tr, bl, br, h, v)
            }
        }
    }
}

/// Menu border additional characters (separator junctions).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MenuBorderConfig {
    /// Border character set (preset name or custom chars).
    pub chars: BorderChars,
    /// Separator left junction (default: ├).
    #[serde(default = "default_menu_sep_l")]
    pub sep_l: String,
    /// Separator right junction (default: ┤).
    #[serde(default = "default_menu_sep_r")]
    pub sep_r: String,
}

fn default_menu_sep_l() -> String {
    "├".to_owned()
}

fn default_menu_sep_r() -> String {
    "┤".to_owned()
}

fn default_button_side_left() -> String {
    "left".to_owned()
}

fn default_button_side_right() -> String {
    "right".to_owned()
}

fn default_button_margin() -> u16 {
    2
}

fn parse_button_side(s: &str) -> ButtonSide {
    match s.to_lowercase().as_str() {
        "right" => ButtonSide::Right,
        _ => ButtonSide::Left,
    }
}

// ============================================================================
// Section models
// ============================================================================

/// Desktop configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopSection {
    /// Desktop background style.
    pub bg: StyleValue,
    /// Background character (default: space).
    #[serde(default = "default_space_char")]
    pub char: String,
}

fn default_space_char() -> String {
    " ".to_owned()
}

fn default_close_button_text() -> String {
    "[■]".to_owned()
}

fn default_resize_grip_char() -> String {
    "◢".to_owned()
}

/// Border configuration for window and menu borders.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BorderSection {
    /// Window border character set.
    pub window: BorderChars,
    /// Menu border character set with separators.
    pub menu: MenuBorderConfig,
}

/// Window styles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowSection {
    /// Frame border when active.
    pub frame_active: StyleValue,
    /// Frame border when inactive.
    pub frame_inactive: StyleValue,
    /// Title text (active).
    pub title_active: StyleValue,
    /// Title text (inactive).
    pub title_inactive: StyleValue,
    /// Interior background.
    pub interior: StyleValue,
    /// Close button style.
    pub close_button: StyleValue,
    /// Resize handle style.
    pub resize_handle: StyleValue,
    /// Frame during drag/resize.
    pub frame_dragging: StyleValue,
    /// Close button hover style.
    pub close_button_hover: StyleValue,
    /// Resize handle hover style.
    pub resize_handle_hover: StyleValue,
    /// Close button style when window is inactive/unfocused.
    pub close_button_inactive: StyleValue,
    /// Resize handle style when window is inactive/unfocused.
    pub resize_handle_inactive: StyleValue,
    /// Title bar background (overrides frame style for the title row).
    /// If null/missing, no separate title bar background is used.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub title_bar_bg: Option<StyleValue>,
    /// Close button text (e.g. "[■]" or " × ").
    #[serde(default = "default_close_button_text")]
    pub close_button_text: String,
    /// Close button side: "left" or "right". Default: "left".
    #[serde(default = "default_button_side_left")]
    pub close_button_side: String,
    /// Minimize/maximize controls side: "left" or "right". Default: "right".
    #[serde(default = "default_button_side_right")]
    pub controls_side: String,
    /// Margin from left border corner to first button. Default: 2.
    #[serde(default = "default_button_margin")]
    pub button_margin_left: u16,
    /// Margin from right border corner to first button. Default: 2.
    #[serde(default = "default_button_margin")]
    pub button_margin_right: u16,
    /// DEPRECATED: old `close_button_right` field for backward compat.
    /// If present and true, sets `close_button_side` to "right" during conversion.
    #[serde(default, skip_serializing)]
    pub close_button_right: Option<bool>,
    /// Resize grip character (default: '◢').
    #[serde(default = "default_resize_grip_char")]
    pub resize_grip_char: String,
    /// Minimize button text (e.g. "🗕", " ─ ", "[▼]"). Empty string = no minimize button.
    #[serde(default)]
    pub minimize_button_text: String,
    /// Maximize/restore button text (e.g. "🗖", " □ ", "[▲]"). Empty string = no maximize button.
    #[serde(default)]
    pub maximize_button_text: String,
    /// Maximize button text when window is zoomed (e.g. "🗗", " ◻ ", "[◻]"). Falls back to `maximize_button_text` if empty.
    #[serde(default)]
    pub maximize_restore_text: String,
    /// Minimize button style (active). Falls back to `close_button` if not set.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub minimize_button: Option<StyleValue>,
    /// Minimize button hover style. Falls back to `close_button_hover` if not set.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub minimize_button_hover: Option<StyleValue>,
    /// Minimize button style when window is inactive. Falls back to `close_button_inactive` if not set.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub minimize_button_inactive: Option<StyleValue>,
    /// Maximize button style (active). Falls back to `close_button` if not set.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub maximize_button: Option<StyleValue>,
    /// Maximize button hover style. Falls back to `close_button_hover` if not set.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub maximize_button_hover: Option<StyleValue>,
    /// Maximize button style when window is inactive. Falls back to `close_button_inactive` if not set.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub maximize_button_inactive: Option<StyleValue>,
}

/// Dialog styles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DialogSection {
    /// Dialog frame border.
    pub frame: StyleValue,
    /// Dialog title.
    pub title: StyleValue,
    /// Dialog interior.
    pub interior: StyleValue,
}

/// Single frame style.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SingleFrameSection {
    /// Single-line frame border style.
    pub frame: StyleValue,
}

/// Menu bar styles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MenuBarSection {
    /// Normal text.
    pub normal: StyleValue,
    /// Selected item.
    pub selected: StyleValue,
    /// Hotkey character (normal).
    pub hotkey: StyleValue,
    /// Hotkey character (selected).
    pub hotkey_selected: StyleValue,
}

/// Menu dropdown styles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MenuBoxSection {
    /// Normal text.
    pub normal: StyleValue,
    /// Selected item.
    pub selected: StyleValue,
    /// Disabled item.
    pub disabled: StyleValue,
    /// Separator line.
    pub separator: StyleValue,
    /// Hotkey character (normal).
    pub hotkey: StyleValue,
    /// Hotkey character (selected).
    pub hotkey_selected: StyleValue,
}

/// Status bar styles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusBarSection {
    /// Normal text.
    pub normal: StyleValue,
    /// Hotkey character.
    pub hotkey: StyleValue,
    /// Selected/hovered item.
    pub selected: StyleValue,
}

/// Button styles.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonSection {
    /// Normal state.
    pub normal: StyleValue,
    /// Default button (responds to Enter).
    #[serde(rename = "default")]
    pub default_btn: StyleValue,
    /// Focused/selected.
    pub focused: StyleValue,
    /// Disabled.
    pub disabled: StyleValue,
    /// Hover state.
    pub hover: StyleValue,
}

/// How a theme draws scrollbars of unfocused windows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ScrollbarInactiveValue {
    /// Draw the scrollbar with the muted inactive pens.
    #[default]
    Dim,
    /// Draw no scrollbar at all; the plain frame border shows instead.
    Hidden,
}

impl From<ScrollbarInactiveValue> for ScrollbarInactive {
    fn from(value: ScrollbarInactiveValue) -> Self {
        match value {
            ScrollbarInactiveValue::Dim => Self::Dim,
            ScrollbarInactiveValue::Hidden => Self::Hidden,
        }
    }
}

impl From<ScrollbarInactive> for ScrollbarInactiveValue {
    fn from(value: ScrollbarInactive) -> Self {
        match value {
            ScrollbarInactive::Dim => Self::Dim,
            ScrollbarInactive::Hidden => Self::Hidden,
        }
    }
}

/// Scrollbar styles.
#[derive(Debug, Clone, Serialize)]
pub struct ScrollbarSection {
    /// Track (empty area).
    pub track: StyleValue,
    /// Thumb (position indicator).
    pub thumb: StyleValue,
    /// Arrow buttons.
    pub arrows: StyleValue,
    /// Thumb hover style.
    ///
    /// When omitted in JSON it is derived from `thumb` (inverted colours).
    pub thumb_hover: StyleValue,
    /// Arrow buttons hover style.
    ///
    /// When omitted in JSON it is derived from `arrows` (inverted colours).
    pub arrows_hover: StyleValue,
    /// Track hover style.
    ///
    /// When omitted in JSON it is derived from `track` (inverted colours).
    pub track_hover: StyleValue,
    /// Track inactive style (when window not focused).
    pub track_inactive: StyleValue,
    /// Thumb inactive style.
    pub thumb_inactive: StyleValue,
    /// Arrow buttons inactive style.
    pub arrows_inactive: StyleValue,
    /// Track style when the content fits (nothing to scroll).
    pub track_disabled: StyleValue,
    /// Thumb style when the content fits (not drawn).
    pub thumb_disabled: StyleValue,
    /// Arrow buttons style when the content fits.
    pub arrows_disabled: StyleValue,
    /// Minimum thumb length in cells for horizontal scrollbars.
    pub thumb_min_h: u16,
    /// Minimum thumb length in cells for vertical scrollbars.
    pub thumb_min_v: u16,
}

/// Wire form of [`ScrollbarSection`] with optional hover pens.
///
/// Missing hover pens are derived from the matching idle pen after
/// deserialization, so a theme can omit them and still gets a visible hover.
#[derive(Deserialize)]
struct ScrollbarSectionWire {
    track: StyleValue,
    thumb: StyleValue,
    arrows: StyleValue,
    #[serde(default)]
    thumb_hover: Option<StyleValue>,
    #[serde(default)]
    arrows_hover: Option<StyleValue>,
    #[serde(default)]
    track_hover: Option<StyleValue>,
    #[serde(default = "default_scrollbar_track_inactive")]
    track_inactive: StyleValue,
    #[serde(default = "default_scrollbar_thumb_inactive")]
    thumb_inactive: StyleValue,
    #[serde(default = "default_scrollbar_arrows_inactive")]
    arrows_inactive: StyleValue,
    #[serde(default)]
    track_disabled: Option<StyleValue>,
    #[serde(default)]
    thumb_disabled: Option<StyleValue>,
    #[serde(default)]
    arrows_disabled: Option<StyleValue>,
    #[serde(default = "default_thumb_min")]
    thumb_min_h: u16,
    #[serde(default = "default_thumb_min")]
    thumb_min_v: u16,
}

impl<'de> Deserialize<'de> for ScrollbarSection {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = ScrollbarSectionWire::deserialize(deserializer)?;
        let track_hover = wire.track_hover.unwrap_or_else(|| wire.track.hover_pen());
        let thumb_hover = wire.thumb_hover.unwrap_or_else(|| wire.thumb.hover_pen());
        let arrows_hover = wire.arrows_hover.unwrap_or_else(|| wire.arrows.hover_pen());
        // Disabled pens fall back to the inactive pens so existing themes keep
        // their own muted look without listing three more colours.
        let track_disabled = wire
            .track_disabled
            .unwrap_or_else(|| wire.track_inactive.clone());
        let thumb_disabled = wire
            .thumb_disabled
            .unwrap_or_else(|| wire.thumb_inactive.clone());
        let arrows_disabled = wire
            .arrows_disabled
            .unwrap_or_else(|| wire.arrows_inactive.clone());
        Ok(Self {
            track: wire.track,
            thumb: wire.thumb,
            arrows: wire.arrows,
            thumb_hover,
            arrows_hover,
            track_hover,
            track_inactive: wire.track_inactive,
            thumb_inactive: wire.thumb_inactive,
            arrows_inactive: wire.arrows_inactive,
            track_disabled,
            thumb_disabled,
            arrows_disabled,
            thumb_min_h: wire.thumb_min_h,
            thumb_min_v: wire.thumb_min_v,
        })
    }
}

/// Input line styles (single-line text input).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InputLineSection {
    /// Normal (unfocused) state.
    pub normal: StyleValue,
    /// Focused state.
    pub focused: StyleValue,
}

impl Default for InputLineSection {
    fn default() -> Self {
        Self {
            normal: StyleValue::from_style(Style::default().fg(Color::Black).bg(Color::Gray)),
            focused: StyleValue::from_style(Style::default().fg(Color::Black).bg(Color::Cyan)),
        }
    }
}

/// Selection pen for `Memo`/`Editor`.
///
/// Applied as a patch over already-drawn text, so both colors are optional:
/// when absent, the underlying foreground/background survives (e.g. syntax
/// highlighting under the selection band).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelectionStyleValue {
    /// Foreground color; `None` keeps the text color.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg: Option<ColorValue>,
    /// Background color; `None` keeps the cell background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<ColorValue>,
    /// Bold modifier.
    #[serde(default, skip_serializing_if = "is_false")]
    pub bold: bool,
    /// Underline modifier.
    #[serde(default, skip_serializing_if = "is_false")]
    pub underline: bool,
}

impl SelectionStyleValue {
    fn to_style(&self) -> Style {
        let mut style = Style::default();
        if let Some(fg) = self.fg.as_ref().and_then(ColorValue::to_color) {
            style = style.fg(fg);
        }
        if let Some(bg) = self.bg.as_ref().and_then(ColorValue::to_color) {
            style = style.bg(bg);
        }
        if self.bold {
            style = style.add_modifier(Modifier::BOLD);
        }
        if self.underline {
            style = style.add_modifier(Modifier::UNDERLINED);
        }
        style
    }

    fn from_style(style: Style) -> Self {
        Self {
            fg: style.fg.map(ColorValue::from_color),
            bg: style.bg.map(ColorValue::from_color),
            bold: style.add_modifier.contains(Modifier::BOLD),
            underline: style.add_modifier.contains(Modifier::UNDERLINED),
        }
    }
}

/// `Memo` styles (multi-line text editor).
///
/// A JSON theme may omit any of these pens: `normal`/`focused` then default to
/// the window interior pen and `selection` to a background derived from the
/// theme's selected-item accent, so an omitted section never falls back to the
/// Turbo Vision blue palette.
///
/// # JSON Example
///
/// ```json
/// {
///   "normal": { "fg": "Yellow", "bg": "Blue" },
///   "focused": { "fg": "White", "bg": "Blue", "bold": true },
///   "selection": { "bg": "Cyan" }
/// }
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MemoSection {
    /// Normal (unfocused) text style. Defaults to the window interior pen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub normal: Option<StyleValue>,
    /// Focused text style. Defaults to the window interior pen plus bold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<StyleValue>,
    /// Selected text style, patched over the text pen. Defaults to the theme
    /// selection/accent background.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<SelectionStyleValue>,
}

/// `ListBox` styles (scrollable selectable list).
///
/// # JSON Example
///
/// ```json
/// {
///   "normal": { "fg": "Yellow", "bg": "Blue" },
///   "selected": { "fg": "Black", "bg": "Green" }
/// }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListBoxSection {
    /// Normal (unselected) item style.
    pub normal: StyleValue,
    /// Selected/highlighted item style.
    pub selected: StyleValue,
}

impl Default for ListBoxSection {
    fn default() -> Self {
        Self {
            normal: StyleValue::from_style(Style::default().fg(Color::Yellow).bg(Color::Blue)),
            selected: StyleValue::from_style(Style::default().fg(Color::Black).bg(Color::Green)),
        }
    }
}

fn default_scrollbar_track_inactive() -> StyleValue {
    StyleValue::from_style(Style::default().fg(Color::DarkGray).bg(Color::Blue))
}

// ============================================================================
// Charts and gauges (#44)
// ============================================================================

/// Chart and gauge styles.
///
/// The whole section is optional in a theme file, and so is every pen: omitted
/// pens derive from the theme instead of the Turbo Vision palette — the window
/// interior background/foreground, `window.frame_inactive` (dim lines),
/// `window.frame_dragging`/`window.close_button` (warning/critical) and the
/// theme link/menu accents (series palette).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ChartSection {
    /// Axis line and ticks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<StyleValue>,
    /// Grid lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<StyleValue>,
    /// Axis labels, title and legend text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<StyleValue>,
    /// Series pen palette, indexed by `Series::palette`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<Vec<StyleValue>>,
    /// Warning threshold and value pen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<StyleValue>,
    /// Critical threshold and value pen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub critical: Option<StyleValue>,
    /// Gauge track (unfilled part).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gauge_track: Option<StyleValue>,
}

fn default_scrollbar_thumb_inactive() -> StyleValue {
    StyleValue::from_style(Style::default().fg(Color::Gray).bg(Color::Blue))
}

fn default_scrollbar_arrows_inactive() -> StyleValue {
    StyleValue::from_style(Style::default().fg(Color::Gray).bg(Color::Blue))
}

fn default_thumb_min() -> u16 {
    1
}

fn default_link() -> StyleValue {
    StyleValue::from_style(
        Style::default()
            .fg(Color::LightCyan)
            .bg(Color::Blue)
            .add_modifier(Modifier::UNDERLINED),
    )
}

fn default_link_hover() -> StyleValue {
    StyleValue::from_style(
        Style::default()
            .fg(Color::White)
            .bg(Color::Blue)
            .add_modifier(Modifier::UNDERLINED | Modifier::BOLD),
    )
}

fn default_link_visited() -> StyleValue {
    StyleValue::from_style(
        Style::default()
            .fg(Color::LightMagenta)
            .bg(Color::Blue)
            .add_modifier(Modifier::UNDERLINED),
    )
}

// ============================================================================
// Top-level theme data model
// ============================================================================

/// Cursor shape in a JSON theme file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CursorShapeValue {
    /// Full cell block.
    #[default]
    Block,
    /// Underscore at the bottom of the cell.
    Underline,
    /// Thin vertical bar at the left edge of the cell.
    Bar,
}

impl From<CursorShapeValue> for CursorShape {
    fn from(value: CursorShapeValue) -> Self {
        match value {
            CursorShapeValue::Block => Self::Block,
            CursorShapeValue::Underline => Self::Underline,
            CursorShapeValue::Bar => Self::Bar,
        }
    }
}

impl From<CursorShape> for CursorShapeValue {
    fn from(value: CursorShape) -> Self {
        match value {
            CursorShape::Block => Self::Block,
            CursorShape::Underline => Self::Underline,
            CursorShape::Bar => Self::Bar,
        }
    }
}

/// Text cursor configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CursorSection {
    /// Cursor shape (default: `block`).
    #[serde(default)]
    pub shape: CursorShapeValue,
    /// Whether the cursor blinks (default: `true`).
    #[serde(default = "default_cursor_blink")]
    pub blink: bool,
    /// Width of the drawn caret in pixel mode, in pixels (default: `2`).
    #[serde(default = "default_cursor_width_px")]
    pub width_px: u16,
}

fn default_cursor_blink() -> bool {
    true
}

fn default_cursor_width_px() -> u16 {
    2
}

impl Default for CursorSection {
    fn default() -> Self {
        Self {
            shape: CursorShapeValue::default(),
            blink: default_cursor_blink(),
            width_px: default_cursor_width_px(),
        }
    }
}

/// JSON-serializable theme data model.
///
/// This is the top-level structure that maps to a JSON theme file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeData {
    /// Theme name (for display).
    pub name: String,
    /// Desktop configuration.
    pub desktop: DesktopSection,
    /// Border character sets.
    pub borders: BorderSection,
    /// Window styles.
    pub window: WindowSection,
    /// Dialog styles.
    pub dialog: DialogSection,
    /// Single frame style.
    pub single_frame: SingleFrameSection,
    /// Menu bar styles.
    pub menu_bar: MenuBarSection,
    /// Menu dropdown styles.
    pub menu_box: MenuBoxSection,
    /// Status bar styles.
    #[serde(alias = "status_line")]
    pub status_bar: StatusBarSection,
    /// Button styles.
    pub button: ButtonSection,
    /// Static text style.
    pub static_text: StyleValue,
    /// Hyperlink text (normal).
    #[serde(default = "default_link")]
    pub link: StyleValue,
    /// Hyperlink text while hovered.
    #[serde(default = "default_link_hover")]
    pub link_hover: StyleValue,
    /// Hyperlink text after activation.
    #[serde(default = "default_link_visited")]
    pub link_visited: StyleValue,
    /// Scrollbar styles.
    pub scrollbar: ScrollbarSection,
    /// How scrollbars of unfocused windows are drawn (`dim` or `hidden`).
    #[serde(default)]
    pub scrollbar_inactive: ScrollbarInactiveValue,
    /// Input line styles.
    #[serde(default)]
    pub input_line: InputLineSection,
    /// `ListBox` styles.
    #[serde(default)]
    pub list_box: ListBoxSection,
    /// Memo (text editor) styles.
    #[serde(default)]
    pub memo: MemoSection,
    /// Text cursor configuration.
    #[serde(default)]
    pub cursor: CursorSection,
    /// Chart and gauge styles.
    #[serde(default)]
    pub chart: ChartSection,
}

// ============================================================================
// Conversion: ThemeData → Theme
// ============================================================================

impl ThemeData {
    /// Convert this JSON data model into a `Theme`.
    #[allow(clippy::too_many_lines, clippy::similar_names)]
    #[must_use]
    pub fn to_theme(&self) -> Theme {
        let (win_tl, win_tr, win_bl, win_br, win_h, win_v) = self.borders.window.chars();
        let (menu_tl, menu_tr, menu_bl, menu_br, menu_h, menu_v) = self.borders.menu.chars.chars();
        let menu_sep_l = self.borders.menu.sep_l.chars().next().unwrap_or('├');
        let menu_sep_r = self.borders.menu.sep_r.chars().next().unwrap_or('┤');

        let interior = self.window.interior.to_style();
        let interior_fg = interior.fg;
        let interior_bg = interior.bg;
        let dim = self.window.frame_inactive.to_style().fg.or(interior_fg);
        let accent = self
            .menu_box
            .selected
            .to_style()
            .bg
            .or_else(|| self.menu_bar.selected.to_style().bg)
            .or_else(|| self.button.focused.to_style().bg)
            .or(interior_fg);

        let memo_normal = self
            .memo
            .normal
            .as_ref()
            .map_or(interior, StyleValue::to_style);
        let mut derived_focused = memo_normal;
        derived_focused = derived_focused.add_modifier(Modifier::BOLD);
        let memo_focused = self
            .memo
            .focused
            .as_ref()
            .map_or(derived_focused, StyleValue::to_style);
        let memo_selection = match self.memo.selection.as_ref() {
            Some(selection) => selection.to_style(),
            None => match accent {
                Some(bg) => Style::default().bg(bg),
                None => Style::default(),
            },
        };

        let chart_axis = self
            .chart
            .axis
            .as_ref()
            .map_or_else(|| derived_pen(dim, interior_bg), StyleValue::to_style);
        let chart_grid = self
            .chart
            .grid
            .as_ref()
            .map_or_else(|| derived_pen(dim, interior_bg), StyleValue::to_style);
        let chart_label = self
            .chart
            .label
            .as_ref()
            .map_or(interior, StyleValue::to_style);
        let chart_series = match self.chart.series.as_ref() {
            Some(series) if !series.is_empty() => series.iter().map(StyleValue::to_style).collect(),
            _ => {
                let mut palette: Vec<Color> = Vec::new();
                let candidates = [
                    self.window.frame_active.to_style().fg,
                    self.window.frame_dragging.to_style().fg,
                    self.link_visited.to_style().fg,
                    self.link.to_style().fg,
                    self.menu_bar.hotkey_selected.to_style().fg,
                    self.window.close_button.to_style().fg,
                    self.button.default_btn.to_style().fg,
                    interior_fg,
                ];
                for color in candidates.into_iter().flatten() {
                    if !palette.contains(&color) {
                        palette.push(color);
                    }
                }
                if palette.is_empty() {
                    palette.push(Color::Reset);
                }
                palette
                    .into_iter()
                    .take(4)
                    .map(|color| derived_pen(Some(color), interior_bg))
                    .collect()
            }
        };
        let chart_warning = self.chart.warning.as_ref().map_or_else(
            || {
                derived_pen(
                    self.window.frame_dragging.to_style().fg.or(interior_fg),
                    interior_bg,
                )
                .add_modifier(Modifier::BOLD)
            },
            StyleValue::to_style,
        );
        let chart_critical = self.chart.critical.as_ref().map_or_else(
            || {
                derived_pen(
                    self.window.close_button.to_style().fg.or(interior_fg),
                    interior_bg,
                )
                .add_modifier(Modifier::BOLD)
            },
            StyleValue::to_style,
        );
        let chart_gauge_track = self
            .chart
            .gauge_track
            .as_ref()
            .map_or_else(|| derived_pen(dim, interior_bg), StyleValue::to_style);

        Theme {
            desktop_bg: self.desktop.bg.to_style(),
            desktop_char: self.desktop.char.chars().next().unwrap_or(' '),

            window_frame_active: self.window.frame_active.to_style(),
            window_frame_inactive: self.window.frame_inactive.to_style(),
            window_title_active: self.window.title_active.to_style(),
            window_title_inactive: self.window.title_inactive.to_style(),
            window_interior: self.window.interior.to_style(),
            window_close_button: self.window.close_button.to_style(),
            window_resize_handle: self.window.resize_handle.to_style(),
            window_frame_dragging: self.window.frame_dragging.to_style(),
            window_close_button_hover: self.window.close_button_hover.to_style(),
            window_resize_handle_hover: self.window.resize_handle_hover.to_style(),
            window_close_button_inactive: self.window.close_button_inactive.to_style(),
            window_resize_handle_inactive: self.window.resize_handle_inactive.to_style(),
            title_bar_bg: self.window.title_bar_bg.as_ref().map(StyleValue::to_style),
            close_button_text: self.window.close_button_text.clone(),
            close_button_side: {
                // Backward compat: if old close_button_right field is present, use it
                if self.window.close_button_right == Some(true) {
                    ButtonSide::Right
                } else {
                    parse_button_side(&self.window.close_button_side)
                }
            },
            controls_side: parse_button_side(&self.window.controls_side),
            button_margin_left: self.window.button_margin_left,
            button_margin_right: self.window.button_margin_right,
            resize_grip_char: self.window.resize_grip_char.chars().next().unwrap_or('◢'),
            cursor_shape: self.cursor.shape.into(),
            cursor_blink: self.cursor.blink,
            cursor_width_px: self.cursor.width_px,

            minimize_button_text: self.window.minimize_button_text.clone(),
            maximize_button_text: self.window.maximize_button_text.clone(),
            maximize_restore_text: self.window.maximize_restore_text.clone(),
            window_minimize_button: self
                .window
                .minimize_button
                .as_ref()
                .unwrap_or(&self.window.close_button)
                .to_style(),
            window_minimize_button_hover: self
                .window
                .minimize_button_hover
                .as_ref()
                .unwrap_or(&self.window.close_button_hover)
                .to_style(),
            window_minimize_button_inactive: self
                .window
                .minimize_button_inactive
                .as_ref()
                .unwrap_or(&self.window.close_button_inactive)
                .to_style(),
            window_maximize_button: self
                .window
                .maximize_button
                .as_ref()
                .unwrap_or(&self.window.close_button)
                .to_style(),
            window_maximize_button_hover: self
                .window
                .maximize_button_hover
                .as_ref()
                .unwrap_or(&self.window.close_button_hover)
                .to_style(),
            window_maximize_button_inactive: self
                .window
                .maximize_button_inactive
                .as_ref()
                .unwrap_or(&self.window.close_button_inactive)
                .to_style(),

            border_tl: win_tl,
            border_tr: win_tr,
            border_bl: win_bl,
            border_br: win_br,
            border_h: win_h,
            border_v: win_v,
            menu_border_tl: menu_tl,
            menu_border_tr: menu_tr,
            menu_border_bl: menu_bl,
            menu_border_br: menu_br,
            menu_border_h: menu_h,
            menu_border_v: menu_v,
            menu_sep_l,
            menu_sep_r,

            dialog_frame: self.dialog.frame.to_style(),
            dialog_title: self.dialog.title.to_style(),
            dialog_interior: self.dialog.interior.to_style(),

            single_frame: self.single_frame.frame.to_style(),

            menu_bar_normal: self.menu_bar.normal.to_style(),
            menu_bar_selected: self.menu_bar.selected.to_style(),
            menu_bar_hotkey: self.menu_bar.hotkey.to_style(),
            menu_bar_hotkey_selected: self.menu_bar.hotkey_selected.to_style(),

            menu_box_normal: self.menu_box.normal.to_style(),
            menu_box_selected: self.menu_box.selected.to_style(),
            menu_box_disabled: self.menu_box.disabled.to_style(),
            menu_box_separator: self.menu_box.separator.to_style(),
            menu_box_hotkey: self.menu_box.hotkey.to_style(),
            menu_box_hotkey_selected: self.menu_box.hotkey_selected.to_style(),

            status_normal: self.status_bar.normal.to_style(),
            status_hotkey: self.status_bar.hotkey.to_style(),
            status_selected: self.status_bar.selected.to_style(),

            button_normal: self.button.normal.to_style(),
            button_default: self.button.default_btn.to_style(),
            button_focused: self.button.focused.to_style(),
            button_disabled: self.button.disabled.to_style(),
            button_hover: self.button.hover.to_style(),

            static_text: self.static_text.to_style(),

            link: self.link.to_style(),
            link_hover: self.link_hover.to_style(),
            link_visited: self.link_visited.to_style(),

            input_line_normal: self.input_line.normal.to_style(),
            input_line_focused: self.input_line.focused.to_style(),

            list_box_normal: self.list_box.normal.to_style(),
            list_box_selected: self.list_box.selected.to_style(),

            memo_normal,
            memo_focused,
            memo_selection,

            chart_axis,
            chart_grid,
            chart_label,
            chart_series,
            chart_warning,
            chart_critical,
            chart_gauge_track,

            scrollbar_track: self.scrollbar.track.to_style(),
            scrollbar_track_hover: self.scrollbar.track_hover.to_style(),
            scrollbar_thumb: self.scrollbar.thumb.to_style(),
            scrollbar_arrows: self.scrollbar.arrows.to_style(),
            scrollbar_thumb_hover: self.scrollbar.thumb_hover.to_style(),
            scrollbar_arrows_hover: self.scrollbar.arrows_hover.to_style(),
            scrollbar_track_inactive: self.scrollbar.track_inactive.to_style(),
            scrollbar_thumb_inactive: self.scrollbar.thumb_inactive.to_style(),
            scrollbar_arrows_inactive: self.scrollbar.arrows_inactive.to_style(),
            scrollbar_track_disabled: self.scrollbar.track_disabled.to_style(),
            scrollbar_thumb_disabled: self.scrollbar.thumb_disabled.to_style(),
            scrollbar_arrows_disabled: self.scrollbar.arrows_disabled.to_style(),
            scrollbar_inactive: self.scrollbar_inactive.into(),
            scrollbar_thumb_min_h: self.scrollbar.thumb_min_h,
            scrollbar_thumb_min_v: self.scrollbar.thumb_min_v,
        }
    }

    /// Create a `ThemeData` from an existing `Theme`.
    #[allow(clippy::too_many_lines)]
    #[must_use]
    pub fn from_theme(theme: &Theme, name: &str) -> Self {
        let window_preset = detect_border_preset(
            theme.border_tl,
            theme.border_tr,
            theme.border_bl,
            theme.border_br,
            theme.border_h,
            theme.border_v,
        );
        let menu_preset = detect_border_preset(
            theme.menu_border_tl,
            theme.menu_border_tr,
            theme.menu_border_bl,
            theme.menu_border_br,
            theme.menu_border_h,
            theme.menu_border_v,
        );

        Self {
            name: name.to_owned(),
            desktop: DesktopSection {
                bg: StyleValue::from_style(theme.desktop_bg),
                char: theme.desktop_char.to_string(),
            },
            borders: BorderSection {
                window: window_preset,
                menu: MenuBorderConfig {
                    chars: menu_preset,
                    sep_l: theme.menu_sep_l.to_string(),
                    sep_r: theme.menu_sep_r.to_string(),
                },
            },
            window: WindowSection {
                frame_active: StyleValue::from_style(theme.window_frame_active),
                frame_inactive: StyleValue::from_style(theme.window_frame_inactive),
                title_active: StyleValue::from_style(theme.window_title_active),
                title_inactive: StyleValue::from_style(theme.window_title_inactive),
                interior: StyleValue::from_style(theme.window_interior),
                close_button: StyleValue::from_style(theme.window_close_button),
                resize_handle: StyleValue::from_style(theme.window_resize_handle),
                frame_dragging: StyleValue::from_style(theme.window_frame_dragging),
                close_button_hover: StyleValue::from_style(theme.window_close_button_hover),
                resize_handle_hover: StyleValue::from_style(theme.window_resize_handle_hover),
                close_button_inactive: StyleValue::from_style(theme.window_close_button_inactive),
                resize_handle_inactive: StyleValue::from_style(theme.window_resize_handle_inactive),
                title_bar_bg: theme.title_bar_bg.map(StyleValue::from_style),
                close_button_text: theme.close_button_text.clone(),
                close_button_side: match theme.close_button_side {
                    ButtonSide::Right => "right".to_owned(),
                    ButtonSide::Left => "left".to_owned(),
                },
                controls_side: match theme.controls_side {
                    ButtonSide::Right => "right".to_owned(),
                    ButtonSide::Left => "left".to_owned(),
                },
                button_margin_left: theme.button_margin_left,
                button_margin_right: theme.button_margin_right,
                close_button_right: None,
                resize_grip_char: theme.resize_grip_char.to_string(),
                minimize_button_text: theme.minimize_button_text.clone(),
                maximize_button_text: theme.maximize_button_text.clone(),
                maximize_restore_text: theme.maximize_restore_text.clone(),
                minimize_button: Some(StyleValue::from_style(theme.window_minimize_button)),
                minimize_button_hover: Some(StyleValue::from_style(
                    theme.window_minimize_button_hover,
                )),
                minimize_button_inactive: Some(StyleValue::from_style(
                    theme.window_minimize_button_inactive,
                )),
                maximize_button: Some(StyleValue::from_style(theme.window_maximize_button)),
                maximize_button_hover: Some(StyleValue::from_style(
                    theme.window_maximize_button_hover,
                )),
                maximize_button_inactive: Some(StyleValue::from_style(
                    theme.window_maximize_button_inactive,
                )),
            },
            dialog: DialogSection {
                frame: StyleValue::from_style(theme.dialog_frame),
                title: StyleValue::from_style(theme.dialog_title),
                interior: StyleValue::from_style(theme.dialog_interior),
            },
            single_frame: SingleFrameSection {
                frame: StyleValue::from_style(theme.single_frame),
            },
            menu_bar: MenuBarSection {
                normal: StyleValue::from_style(theme.menu_bar_normal),
                selected: StyleValue::from_style(theme.menu_bar_selected),
                hotkey: StyleValue::from_style(theme.menu_bar_hotkey),
                hotkey_selected: StyleValue::from_style(theme.menu_bar_hotkey_selected),
            },
            menu_box: MenuBoxSection {
                normal: StyleValue::from_style(theme.menu_box_normal),
                selected: StyleValue::from_style(theme.menu_box_selected),
                disabled: StyleValue::from_style(theme.menu_box_disabled),
                separator: StyleValue::from_style(theme.menu_box_separator),
                hotkey: StyleValue::from_style(theme.menu_box_hotkey),
                hotkey_selected: StyleValue::from_style(theme.menu_box_hotkey_selected),
            },
            status_bar: StatusBarSection {
                normal: StyleValue::from_style(theme.status_normal),
                hotkey: StyleValue::from_style(theme.status_hotkey),
                selected: StyleValue::from_style(theme.status_selected),
            },
            button: ButtonSection {
                normal: StyleValue::from_style(theme.button_normal),
                default_btn: StyleValue::from_style(theme.button_default),
                focused: StyleValue::from_style(theme.button_focused),
                disabled: StyleValue::from_style(theme.button_disabled),
                hover: StyleValue::from_style(theme.button_hover),
            },
            static_text: StyleValue::from_style(theme.static_text),
            link: StyleValue::from_style(theme.link),
            link_hover: StyleValue::from_style(theme.link_hover),
            link_visited: StyleValue::from_style(theme.link_visited),
            input_line: InputLineSection {
                normal: StyleValue::from_style(theme.input_line_normal),
                focused: StyleValue::from_style(theme.input_line_focused),
            },
            list_box: ListBoxSection {
                normal: StyleValue::from_style(theme.list_box_normal),
                selected: StyleValue::from_style(theme.list_box_selected),
            },
            memo: MemoSection {
                normal: Some(StyleValue::from_style(theme.memo_normal)),
                focused: Some(StyleValue::from_style(theme.memo_focused)),
                selection: Some(SelectionStyleValue::from_style(theme.memo_selection)),
            },
            scrollbar: ScrollbarSection {
                track: StyleValue::from_style(theme.scrollbar_track),
                track_hover: StyleValue::from_style(theme.scrollbar_track_hover),
                thumb: StyleValue::from_style(theme.scrollbar_thumb),
                arrows: StyleValue::from_style(theme.scrollbar_arrows),
                thumb_hover: StyleValue::from_style(theme.scrollbar_thumb_hover),
                arrows_hover: StyleValue::from_style(theme.scrollbar_arrows_hover),
                track_inactive: StyleValue::from_style(theme.scrollbar_track_inactive),
                thumb_inactive: StyleValue::from_style(theme.scrollbar_thumb_inactive),
                arrows_inactive: StyleValue::from_style(theme.scrollbar_arrows_inactive),
                track_disabled: StyleValue::from_style(theme.scrollbar_track_disabled),
                thumb_disabled: StyleValue::from_style(theme.scrollbar_thumb_disabled),
                arrows_disabled: StyleValue::from_style(theme.scrollbar_arrows_disabled),
                thumb_min_h: theme.scrollbar_thumb_min_h,
                thumb_min_v: theme.scrollbar_thumb_min_v,
            },
            scrollbar_inactive: theme.scrollbar_inactive.into(),
            cursor: CursorSection {
                shape: theme.cursor_shape.into(),
                blink: theme.cursor_blink,
                width_px: theme.cursor_width_px,
            },
            chart: ChartSection {
                axis: Some(StyleValue::from_style(theme.chart_axis)),
                grid: Some(StyleValue::from_style(theme.chart_grid)),
                label: Some(StyleValue::from_style(theme.chart_label)),
                series: Some(
                    theme
                        .chart_series
                        .iter()
                        .map(|style| StyleValue::from_style(*style))
                        .collect(),
                ),
                warning: Some(StyleValue::from_style(theme.chart_warning)),
                critical: Some(StyleValue::from_style(theme.chart_critical)),
                gauge_track: Some(StyleValue::from_style(theme.chart_gauge_track)),
            },
        }
    }

    /// Parse from a JSON string.
    ///
    /// # Errors
    /// Returns a serde error if the JSON is invalid or doesn't match the schema.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// Serialize to a pretty-printed JSON string.
    ///
    /// # Errors
    /// Returns a serde error if serialization fails.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Load from a JSON file.
    ///
    /// # Errors
    /// Returns `ThemeLoadError::Io` if the file cannot be read,
    /// or `ThemeLoadError::Json` if the content is invalid JSON.
    pub fn load_from_file(path: &Path) -> Result<Self, ThemeLoadError> {
        let content = std::fs::read_to_string(path).map_err(ThemeLoadError::Io)?;
        Self::from_json(&content).map_err(ThemeLoadError::Json)
    }

    /// Save to a JSON file.
    ///
    /// # Errors
    /// Returns `ThemeLoadError::Json` if serialization fails,
    /// or `ThemeLoadError::Io` if the file cannot be written.
    pub fn save_to_file(&self, path: &Path) -> Result<(), ThemeLoadError> {
        let json = self.to_json().map_err(ThemeLoadError::Json)?;
        std::fs::write(path, json).map_err(ThemeLoadError::Io)
    }
}

/// Builds a pen from optional colours; `None` leaves that channel untouched.
fn derived_pen(fg: Option<Color>, bg: Option<Color>) -> Style {
    let mut style = Style::default();
    if let Some(fg) = fg {
        style = style.fg(fg);
    }
    if let Some(bg) = bg {
        style = style.bg(bg);
    }
    style
}

/// Error type for theme loading operations.
#[derive(Debug)]
pub enum ThemeLoadError {
    /// I/O error reading/writing the file.
    Io(std::io::Error),
    /// JSON parsing error.
    Json(serde_json::Error),
}

impl std::fmt::Display for ThemeLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Json(e) => write!(f, "JSON error: {e}"),
        }
    }
}

impl std::error::Error for ThemeLoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Json(e) => Some(e),
        }
    }
}

// ============================================================================
// Helper: detect border preset from characters
// ============================================================================

#[allow(clippy::similar_names)]
fn detect_border_preset(tl: char, tr: char, bl: char, br: char, h: char, v: char) -> BorderChars {
    for preset in [
        BorderPreset::Double,
        BorderPreset::Single,
        BorderPreset::Bold,
        BorderPreset::Round,
        BorderPreset::None,
    ] {
        let (preset_tl, preset_tr, preset_bl, preset_br, preset_h, preset_v) = preset.chars();
        if tl == preset_tl
            && tr == preset_tr
            && bl == preset_bl
            && br == preset_br
            && h == preset_h
            && v == preset_v
        {
            return BorderChars::Preset(preset);
        }
    }
    BorderChars::Custom(CustomBorderChars {
        tl: tl.to_string(),
        tr: tr.to_string(),
        bl: bl.to_string(),
        br: br.to_string(),
        h: h.to_string(),
        v: v.to_string(),
    })
}

// ============================================================================
// Convenience functions on Theme
// ============================================================================

impl Theme {
    /// Load a theme from a JSON file.
    ///
    /// Only available with the `json-themes` feature.
    ///
    /// # Errors
    /// Returns `ThemeLoadError` if the file cannot be read or parsed.
    pub fn load_json(path: &Path) -> Result<Self, ThemeLoadError> {
        let data = ThemeData::load_from_file(path)?;
        Ok(data.to_theme())
    }

    /// Save the current theme to a JSON file.
    ///
    /// Only available with the `json-themes` feature.
    ///
    /// # Errors
    /// Returns `ThemeLoadError` if serialization or file writing fails.
    pub fn save_json(&self, path: &Path, name: &str) -> Result<(), ThemeLoadError> {
        let data = ThemeData::from_theme(self, name);
        data.save_to_file(path)
    }

    /// Create a theme from a JSON string.
    ///
    /// Only available with the `json-themes` feature.
    ///
    /// # Errors
    /// Returns a serde error if the JSON is invalid or doesn't match the schema.
    pub fn from_json_str(json: &str) -> Result<Self, serde_json::Error> {
        let data = ThemeData::from_json(json)?;
        Ok(data.to_theme())
    }

    /// Serialize this theme to a pretty-printed JSON string.
    ///
    /// Only available with the `json-themes` feature.
    ///
    /// # Errors
    /// Returns a serde error if serialization fails.
    pub fn to_json_str(&self, name: &str) -> Result<String, serde_json::Error> {
        let data = ThemeData::from_theme(self, name);
        data.to_json()
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_color_named_roundtrip() {
        let colors = [
            Color::Black,
            Color::Blue,
            Color::Green,
            Color::Cyan,
            Color::Red,
            Color::Magenta,
            Color::Yellow,
            Color::Gray,
            Color::DarkGray,
            Color::LightBlue,
            Color::LightGreen,
            Color::LightCyan,
            Color::LightRed,
            Color::LightMagenta,
            Color::LightYellow,
            Color::White,
        ];
        for color in colors {
            let cv = ColorValue::from_color(color);
            let back = cv.to_color().expect("Should parse back");
            assert_eq!(back, color, "Roundtrip failed for {color:?}");
        }
    }

    #[test]
    fn test_color_rgb_roundtrip() {
        let cv = ColorValue::Named("#1e1e1e".to_owned());
        assert_eq!(cv.to_color(), Some(Color::Rgb(30, 30, 30)));

        let cv2 = ColorValue::from_color(Color::Rgb(30, 30, 30));
        assert_eq!(cv2, ColorValue::Named("#1e1e1e".to_owned()));
    }

    #[test]
    fn test_border_preset_chars() {
        assert_eq!(BorderPreset::Double.chars(), ('╔', '╗', '╚', '╝', '═', '║'));
        assert_eq!(BorderPreset::Single.chars(), ('┌', '┐', '└', '┘', '─', '│'));
        assert_eq!(BorderPreset::Bold.chars(), ('┏', '┓', '┗', '┛', '━', '┃'));
        assert_eq!(BorderPreset::Round.chars(), ('╭', '╮', '╰', '╯', '─', '│'));
    }

    #[test]
    fn test_border_preset_none() {
        assert_eq!(BorderPreset::None.chars(), (' ', ' ', ' ', ' ', ' ', ' '));

        // Roundtrip serialization
        let json = serde_json::to_string(&BorderPreset::None).expect("Should serialize");
        assert_eq!(json, "\"none\"");
        let parsed: BorderPreset = serde_json::from_str("\"none\"").expect("Should parse");
        assert_eq!(parsed, BorderPreset::None);
    }

    #[test]
    fn test_detect_border_preset() {
        let bc = detect_border_preset('╔', '╗', '╚', '╝', '═', '║');
        assert!(matches!(bc, BorderChars::Preset(BorderPreset::Double)));

        let bc2 = detect_border_preset('╭', '╮', '╰', '╯', '─', '│');
        assert!(matches!(bc2, BorderChars::Preset(BorderPreset::Round)));

        // Unknown chars → Custom
        let bc3 = detect_border_preset('X', 'X', 'X', 'X', 'X', 'X');
        assert!(matches!(bc3, BorderChars::Custom(_)));
    }

    #[test]
    fn test_theme_roundtrip_turbo_vision() {
        let original = Theme::turbo_vision();
        let data = ThemeData::from_theme(&original, "Turbo Vision");
        let json = data.to_json().expect("Should serialize");
        let parsed = ThemeData::from_json(&json).expect("Should parse");
        let restored = parsed.to_theme();

        // Spot-check key fields
        assert_eq!(
            restored.window_frame_active.fg,
            original.window_frame_active.fg
        );
        assert_eq!(
            restored.window_frame_active.bg,
            original.window_frame_active.bg
        );
        assert_eq!(restored.border_tl, original.border_tl);
        assert_eq!(restored.border_v, original.border_v);
        assert_eq!(restored.desktop_char, original.desktop_char);
        assert_eq!(restored.menu_sep_l, original.menu_sep_l);
    }

    #[test]
    fn test_theme_roundtrip_dark() {
        let original = Theme::turbo_vision();
        let data = ThemeData::from_theme(&original, "Turbo Vision");
        let json = data.to_json().expect("Should serialize");
        let parsed = ThemeData::from_json(&json).expect("Should parse");
        let restored = parsed.to_theme();

        assert_eq!(restored.border_tl, '╔'); // Double preset
        assert_eq!(restored.window_interior.fg, original.window_interior.fg);
        assert_eq!(restored.window_interior.bg, original.window_interior.bg);
    }

    #[test]
    fn test_theme_roundtrip_modern() {
        let original = Theme::turbo_vision();
        let data = ThemeData::from_theme(&original, "Turbo Vision");
        let json = data.to_json().expect("Should serialize");
        let parsed = ThemeData::from_json(&json).expect("Should parse");
        let restored = parsed.to_theme();

        assert_eq!(restored.border_tl, '╔'); // Double preset
    }

    #[test]
    fn test_border_preset_serialization() {
        let json = serde_json::to_string(&BorderPreset::Double).expect("Should serialize");
        assert_eq!(json, "\"double\"");

        let parsed: BorderPreset = serde_json::from_str("\"round\"").expect("Should parse");
        assert_eq!(parsed, BorderPreset::Round);
    }

    #[test]
    fn test_style_value_no_bold_omitted() {
        let sv = StyleValue {
            fg: ColorValue::Named("White".to_owned()),
            bg: ColorValue::Named("Blue".to_owned()),
            bold: false,
            underline: false,
        };
        let json = serde_json::to_string(&sv).expect("serialize");
        // false modifiers should be omitted via skip_serializing_if
        assert!(!json.contains("bold"), "bold:false should be skipped");
        assert!(
            !json.contains("underline"),
            "underline:false should be skipped"
        );
    }

    #[test]
    fn test_style_value_bold_included() {
        let sv = StyleValue {
            fg: ColorValue::Named("White".to_owned()),
            bg: ColorValue::Named("Blue".to_owned()),
            bold: true,
            underline: false,
        };
        let json = serde_json::to_string(&sv).expect("serialize");
        assert!(json.contains("bold"), "bold:true should be included");
    }

    #[test]
    fn test_style_value_underline_roundtrip() {
        let underlined = StyleValue {
            fg: ColorValue::Named("White".to_owned()),
            bg: ColorValue::Named("Blue".to_owned()),
            bold: false,
            underline: true,
        };

        let style = underlined.to_style();
        assert!(style.add_modifier.contains(Modifier::UNDERLINED));
        assert!(
            !style.add_modifier.contains(Modifier::BOLD),
            "underline must not imply bold"
        );

        let back = StyleValue::from_style(style);
        assert!(back.underline);
        assert!(!back.bold);
        assert_eq!(back.fg, underlined.fg);
        assert_eq!(back.bg, underlined.bg);

        let json = serde_json::to_string(&underlined).expect("serialize");
        assert!(json.contains("underline"), "underline:true must be written");
        assert!(!json.contains("bold"), "bold:false must stay omitted");
    }

    #[test]
    fn test_load_dark_json_from_disk() {
        let path = std::path::Path::new("themes/dark.json");
        if !path.exists() {
            // Skip in CI environments where themes/ may not exist
            return;
        }
        let data = ThemeData::load_from_file(path)
            .unwrap_or_else(|e| panic!("Failed to load dark.json: {e}"));
        assert_eq!(data.name, "Dark");
        let theme = data.to_theme();
        // Verify the resize grip char from JSON is '◢'
        assert_eq!(theme.resize_grip_char, '◢');
    }

    #[test]
    fn test_load_all_theme_files_from_disk() {
        let themes_dir = std::path::Path::new("themes");
        if !themes_dir.exists() {
            return;
        }
        let mut loaded = 0;
        let mut errors = Vec::new();
        for entry in std::fs::read_dir(themes_dir)
            .expect("Should read themes dir")
            .flatten()
        {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                match ThemeData::load_from_file(&path) {
                    Ok(data) => {
                        // Verify to_theme() doesn't panic
                        let _theme = data.to_theme();
                        loaded += 1;
                    }
                    Err(e) => {
                        errors.push(format!("{}: {e}", path.display()));
                    }
                }
            }
        }
        assert!(
            errors.is_empty(),
            "Theme loading errors:
{}",
            errors.join(
                "
"
            )
        );
        assert!(
            loaded >= 1,
            "Expected at least 1 theme file, found {loaded}"
        );
    }

    #[test]
    fn test_all_shipped_themes_have_distinct_scrollbar_hover_pens() {
        let themes_dir = std::path::Path::new("themes");
        if !themes_dir.exists() {
            // Skip in CI environments where themes/ may not exist
            return;
        }

        let mut checked_files = 0;
        let mut failures = Vec::new();
        for entry in std::fs::read_dir(themes_dir)
            .expect("Should read themes dir")
            .flatten()
        {
            let path = entry.path();
            if path.extension().and_then(std::ffi::OsStr::to_str) != Some("json") {
                continue;
            }
            checked_files += 1;
            let file = path
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or("?")
                .to_owned();
            let theme = ThemeData::load_from_file(&path)
                .unwrap_or_else(|e| panic!("Failed to load {file}: {e}"))
                .to_theme();

            let pens = [
                ("track", theme.scrollbar_track, theme.scrollbar_track_hover),
                ("thumb", theme.scrollbar_thumb, theme.scrollbar_thumb_hover),
                (
                    "arrows",
                    theme.scrollbar_arrows,
                    theme.scrollbar_arrows_hover,
                ),
            ];
            for (name, normal, hover) in pens {
                if normal == hover {
                    failures.push(format!(
                        "{file}: scrollbar {name} hover pen equals its normal pen"
                    ));
                }
            }
        }

        assert!(
            checked_files >= 7,
            "Expected at least 7 shipped themes, inspected {checked_files}"
        );
        assert!(
            failures.is_empty(),
            "Shipped themes without a distinct scrollbar hover pen: {}",
            failures.join(", ")
        );
    }

    #[test]
    fn test_omitted_scrollbar_hover_pens_are_derived() {
        let path = std::path::Path::new("themes/turbo-vision.json");
        if !path.exists() {
            // Skip in CI environments where themes/ may not exist
            return;
        }
        let data = ThemeData::load_from_file(path)
            .unwrap_or_else(|e| panic!("Failed to load turbo-vision.json: {e}"));

        // Simulate a theme file that predates the scrollbar hover pens.
        let mut value = serde_json::to_value(&data).expect("Should serialize");
        let scrollbar = value
            .get_mut("scrollbar")
            .and_then(serde_json::Value::as_object_mut)
            .expect("theme has a scrollbar object");
        scrollbar.remove("track_hover");
        scrollbar.remove("thumb_hover");
        scrollbar.remove("arrows_hover");

        let legacy: ThemeData = serde_json::from_value(value).expect("Should deserialize");
        let theme = legacy.to_theme();

        assert_ne!(
            theme.scrollbar_track, theme.scrollbar_track_hover,
            "derived track hover must differ from the normal track"
        );
        assert_ne!(
            theme.scrollbar_thumb, theme.scrollbar_thumb_hover,
            "derived thumb hover must differ from the normal thumb"
        );
        assert_ne!(
            theme.scrollbar_arrows, theme.scrollbar_arrows_hover,
            "derived arrows hover must differ from the normal arrows"
        );

        // The derived pen is the idle pen with foreground and background swapped.
        assert_eq!(theme.scrollbar_track_hover.fg, theme.scrollbar_track.bg);
        assert_eq!(theme.scrollbar_track_hover.bg, theme.scrollbar_track.fg);
        assert_eq!(theme.scrollbar_thumb_hover.fg, theme.scrollbar_thumb.bg);
        assert_eq!(theme.scrollbar_arrows_hover.fg, theme.scrollbar_arrows.bg);
    }

    #[test]
    fn test_scrollbar_thumb_min_and_inactive_default_for_legacy_themes() {
        let path = std::path::Path::new("themes/turbo-vision.json");
        if !path.exists() {
            return;
        }
        let data = ThemeData::load_from_file(path)
            .unwrap_or_else(|e| panic!("Failed to load turbo-vision.json: {e}"));

        // Simulate a theme that predates the scrollbar behaviour fields.
        let mut value = serde_json::to_value(&data).expect("Should serialize");
        value
            .as_object_mut()
            .expect("ThemeData serializes to object")
            .remove("scrollbar_inactive");
        let scrollbar = value
            .get_mut("scrollbar")
            .and_then(serde_json::Value::as_object_mut)
            .expect("theme has a scrollbar object");
        scrollbar.remove("thumb_min_h");
        scrollbar.remove("thumb_min_v");
        scrollbar.remove("track_disabled");
        scrollbar.remove("thumb_disabled");
        scrollbar.remove("arrows_disabled");

        let legacy: ThemeData = serde_json::from_value(value).expect("Should deserialize");
        let theme = legacy.to_theme();

        assert_eq!(theme.scrollbar_thumb_min_h, 1);
        assert_eq!(theme.scrollbar_thumb_min_v, 1);
        assert_eq!(
            theme.scrollbar_inactive,
            crate::theme::ScrollbarInactive::Dim
        );
        // Missing disabled pens fall back to the theme's own inactive pens.
        assert_eq!(
            theme.scrollbar_track_disabled,
            theme.scrollbar_track_inactive
        );
        assert_eq!(
            theme.scrollbar_thumb_disabled,
            theme.scrollbar_thumb_inactive
        );
        assert_eq!(
            theme.scrollbar_arrows_disabled,
            theme.scrollbar_arrows_inactive
        );
    }

    #[test]
    fn test_scrollbar_behaviour_roundtrip() {
        let mut theme = Theme::turbo_vision();
        theme.scrollbar_thumb_min_h = 3;
        theme.scrollbar_thumb_min_v = 4;
        theme.scrollbar_inactive = crate::theme::ScrollbarInactive::Hidden;

        let data = ThemeData::from_theme(&theme, "Roundtrip");
        let restored = data.to_theme();

        assert_eq!(restored.scrollbar_thumb_min_h, 3);
        assert_eq!(restored.scrollbar_thumb_min_v, 4);
        assert_eq!(
            restored.scrollbar_inactive,
            crate::theme::ScrollbarInactive::Hidden
        );
    }

    #[test]
    fn test_windows_themes_hide_inactive_scrollbars() {
        let mut checked = 0;
        for file in ["themes/windows.json", "themes/windows-classic.json"] {
            let path = std::path::Path::new(file);
            if !path.exists() {
                continue;
            }
            let data = ThemeData::load_from_file(path)
                .unwrap_or_else(|e| panic!("Failed to load {file}: {e}"));
            assert_eq!(
                data.scrollbar_inactive,
                ScrollbarInactiveValue::Hidden,
                "{file} must hide inactive scrollbars"
            );
            assert!(
                data.scrollbar.thumb_min_h >= 3,
                "{file} horizontal thumb should be easier to grab"
            );
            checked += 1;
        }
        assert!(checked > 0, "no shipped windows theme found");
    }

    /// Map a core `Color` to its sRGB channel triple for WCAG luminance math.
    fn color_rgb(color: Color) -> (u8, u8, u8) {
        match color {
            Color::Black | Color::Reset => (0, 0, 0),
            Color::Blue => (0, 0, 170),
            Color::Green => (0, 170, 0),
            Color::Cyan => (0, 170, 170),
            Color::Red => (170, 0, 0),
            Color::Magenta => (170, 0, 170),
            Color::Yellow => (170, 170, 0),
            Color::Gray => (170, 170, 170),
            Color::DarkGray => (85, 85, 85),
            Color::LightBlue => (85, 85, 255),
            Color::LightGreen => (85, 255, 85),
            Color::LightCyan => (85, 255, 255),
            Color::LightRed => (255, 85, 85),
            Color::LightMagenta => (255, 85, 255),
            Color::LightYellow => (255, 255, 85),
            Color::White => (255, 255, 255),
            Color::Rgb(r, g, b) => (r, g, b),
            Color::Indexed(_) => panic!("Indexed colors are not supported in the contrast test"),
        }
    }

    /// WCAG relative luminance of a color.
    fn relative_luminance(color: Color) -> f64 {
        fn channel(v: u8) -> f64 {
            let c = f64::from(v) / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        let (r, g, b) = color_rgb(color);
        0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)
    }

    /// WCAG contrast ratio between a foreground and background `ColorValue`.
    fn contrast_ratio(fg: &ColorValue, bg: &ColorValue) -> f64 {
        let fg = fg.to_color().expect("foreground color should resolve");
        let bg = bg.to_color().expect("background color should resolve");
        let l1 = relative_luminance(fg);
        let l2 = relative_luminance(bg);
        let (lighter, darker) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (lighter + 0.05) / (darker + 0.05)
    }

    #[test]
    fn test_wcag_contrast_formula_sanity() {
        let black = ColorValue::Named("#000000".to_owned());
        let white = ColorValue::Named("#FFFFFF".to_owned());

        let bw = contrast_ratio(&black, &white);
        assert!(
            (bw - 21.0).abs() < 1e-6,
            "black vs white should be 21.0, got {bw}"
        );

        let same = contrast_ratio(&black, &black);
        assert!(
            (same - 1.0).abs() < 1e-6,
            "a colour against itself should be 1.0, got {same}"
        );
    }

    #[test]
    fn test_workbench_theme_contrast() {
        let path = std::path::Path::new("themes/workbench.json");
        if !path.exists() {
            // Skip in CI environments where themes/ may not exist
            return;
        }
        let data = ThemeData::load_from_file(path)
            .unwrap_or_else(|e| panic!("Failed to load workbench.json: {e}"));

        // Text pairs that must meet WCAG AA (4.5:1). Disabled/separator styles are
        // exempt and therefore not listed here.
        let pairs: &[(&str, &StyleValue)] = &[
            ("window.title_active", &data.window.title_active),
            ("window.title_inactive", &data.window.title_inactive),
            ("window.interior", &data.window.interior),
            ("dialog.title", &data.dialog.title),
            ("dialog.interior", &data.dialog.interior),
            ("menu_bar.normal", &data.menu_bar.normal),
            ("menu_bar.selected", &data.menu_bar.selected),
            ("menu_bar.hotkey", &data.menu_bar.hotkey),
            ("menu_bar.hotkey_selected", &data.menu_bar.hotkey_selected),
            ("menu_box.normal", &data.menu_box.normal),
            ("menu_box.selected", &data.menu_box.selected),
            ("menu_box.hotkey", &data.menu_box.hotkey),
            ("menu_box.hotkey_selected", &data.menu_box.hotkey_selected),
            ("status_bar.normal", &data.status_bar.normal),
            ("status_bar.hotkey", &data.status_bar.hotkey),
            ("status_bar.selected", &data.status_bar.selected),
            ("button.normal", &data.button.normal),
            ("button.default_btn", &data.button.default_btn),
            ("button.focused", &data.button.focused),
            ("button.hover", &data.button.hover),
            ("static_text", &data.static_text),
            ("input_line.normal", &data.input_line.normal),
            ("input_line.focused", &data.input_line.focused),
            ("list_box.normal", &data.list_box.normal),
            ("list_box.selected", &data.list_box.selected),
            (
                "memo.normal",
                data.memo
                    .normal
                    .as_ref()
                    .expect("workbench declares memo.normal"),
            ),
            (
                "memo.focused",
                data.memo
                    .focused
                    .as_ref()
                    .expect("workbench declares memo.focused"),
            ),
        ];

        let mut failures = Vec::new();
        for (label, style) in pairs {
            let ratio = contrast_ratio(&style.fg, &style.bg);
            if ratio < 4.5 {
                failures.push(format!("{label} = {ratio:.2}:1"));
            }
        }

        assert!(
            failures.is_empty(),
            "Workbench theme contrast below 4.5:1: {}",
            failures.join(", ")
        );
    }

    #[test]
    fn test_all_shipped_themes_link_pen_contrast() {
        let themes_dir = std::path::Path::new("themes");
        if !themes_dir.exists() {
            // Skip in CI environments where themes/ may not exist
            return;
        }

        let mut checked_files = 0;
        let mut failures = Vec::new();
        for entry in std::fs::read_dir(themes_dir)
            .expect("Should read themes dir")
            .flatten()
        {
            let path = entry.path();
            if path.extension().and_then(std::ffi::OsStr::to_str) != Some("json") {
                continue;
            }
            checked_files += 1;
            let file = path
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or("?")
                .to_owned();
            let data = ThemeData::load_from_file(&path)
                .unwrap_or_else(|e| panic!("Failed to load {file}: {e}"));
            let theme = data.to_theme();

            let pens: &[(&str, &StyleValue, &Style)] = &[
                ("link", &data.link, &theme.link),
                ("link_hover", &data.link_hover, &theme.link_hover),
                ("link_visited", &data.link_visited, &theme.link_visited),
            ];
            for (name, value, style) in pens {
                if !value.underline || !style.add_modifier.contains(Modifier::UNDERLINED) {
                    failures.push(format!("{file}:{name} is not underlined"));
                }
                let ratio = contrast_ratio(&value.fg, &value.bg);
                if ratio < 4.5 {
                    failures.push(format!("{file}:{name} = {ratio:.2}:1"));
                }
            }
        }

        assert!(
            checked_files >= 7,
            "Expected at least 7 shipped themes, inspected {checked_files}"
        );
        assert!(
            failures.is_empty(),
            "Shipped theme link pens are invalid: {}",
            failures.join(", ")
        );
    }

    #[test]
    fn test_legacy_theme_without_link_fields_uses_defaults() {
        let path = std::path::Path::new("themes/turbo-vision.json");
        if !path.exists() {
            // Skip in CI environments where themes/ may not exist
            return;
        }
        let data = ThemeData::load_from_file(path)
            .unwrap_or_else(|e| panic!("Failed to load turbo-vision.json: {e}"));

        // Simulate a legacy theme file that predates the link pens.
        let mut value = serde_json::to_value(&data).expect("Should serialize");
        let obj = value
            .as_object_mut()
            .expect("ThemeData serializes to object");
        obj.remove("link");
        obj.remove("link_hover");
        obj.remove("link_visited");

        let legacy: ThemeData = serde_json::from_value(value).expect("Should deserialize");
        let theme = legacy.to_theme();
        let tv = crate::theme::Theme::turbo_vision();

        let pens: &[(&str, &Style, &Style)] = &[
            ("link", &theme.link, &tv.link),
            ("link_hover", &theme.link_hover, &tv.link_hover),
            ("link_visited", &theme.link_visited, &tv.link_visited),
        ];
        for (name, got, want) in pens {
            assert_eq!(got, want, "legacy theme default for '{name}' mismatches");
            assert!(
                got.add_modifier.contains(Modifier::UNDERLINED),
                "legacy theme default for '{name}' must be underlined"
            );
        }
    }

    #[test]
    fn test_legacy_theme_without_memo_selection_derives_from_theme() {
        let path = std::path::Path::new("themes/turbo-vision.json");
        if !path.exists() {
            // Skip in CI environments where themes/ may not exist
            return;
        }
        let data = ThemeData::load_from_file(path)
            .unwrap_or_else(|e| panic!("Failed to load turbo-vision.json: {e}"));

        // Simulate a legacy theme file that predates the memo selection pen.
        let mut value = serde_json::to_value(&data).expect("Should serialize");
        value
            .get_mut("memo")
            .and_then(serde_json::Value::as_object_mut)
            .expect("memo section serializes to object")
            .remove("selection");

        let legacy: ThemeData = serde_json::from_value(value).expect("Should deserialize");
        let theme = legacy.to_theme();
        let expected_bg = legacy
            .menu_box
            .selected
            .to_style()
            .bg
            .or_else(|| legacy.menu_bar.selected.to_style().bg)
            .or_else(|| legacy.button.focused.to_style().bg);
        assert_eq!(theme.memo_selection.bg, expected_bg);
        assert!(theme.memo_selection.bg.is_some());
        assert_ne!(theme.memo_selection.bg, Some(Color::Cyan));
    }

    #[test]
    fn test_memo_selection_roundtrip_keeps_inherited_foreground() {
        let theme = Theme::turbo_vision();
        let data = ThemeData::from_theme(&theme, "t");
        assert!(data
            .memo
            .selection
            .as_ref()
            .expect("from_theme always serializes the selection")
            .fg
            .is_none());
        let restored = data.to_theme();
        assert_eq!(restored.memo_selection.fg, None);
        assert_eq!(restored.memo_selection.bg, Some(Color::Cyan));
    }

    #[test]
    fn test_all_shipped_themes_derive_chart_and_editor_backgrounds_from_interior() {
        let themes_dir = std::path::Path::new("themes");
        if !themes_dir.exists() {
            return;
        }
        let mut checked = 0;
        for entry in std::fs::read_dir(themes_dir)
            .expect("Should read themes dir")
            .flatten()
        {
            let path = entry.path();
            if path.extension().and_then(std::ffi::OsStr::to_str) != Some("json") {
                continue;
            }
            checked += 1;
            let file = path
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or("?")
                .to_owned();
            let data = ThemeData::load_from_file(&path)
                .unwrap_or_else(|e| panic!("Failed to load {file}: {e}"));

            // Simulate a theme file that predates the chart and editor pens.
            let mut value = serde_json::to_value(&data).expect("Should serialize");
            value
                .as_object_mut()
                .expect("ThemeData serializes to object")
                .remove("chart");
            if let Some(memo) = value
                .get_mut("memo")
                .and_then(serde_json::Value::as_object_mut)
            {
                memo.remove("normal");
                memo.remove("focused");
                memo.remove("selection");
            }

            let legacy: ThemeData = serde_json::from_value(value).expect("Should deserialize");
            let theme = legacy.to_theme();
            let interior = theme.window_interior.bg;
            assert!(
                interior.is_some(),
                "{file}: window interior background must resolve"
            );

            let chart_pens = [
                ("axis", theme.chart_axis),
                ("grid", theme.chart_grid),
                ("label", theme.chart_label),
                ("warning", theme.chart_warning),
                ("critical", theme.chart_critical),
                ("gauge_track", theme.chart_gauge_track),
            ];
            for (name, style) in chart_pens {
                assert_eq!(
                    style.bg, interior,
                    "{file}: chart {name} background must derive from the window interior"
                );
            }
            assert!(
                !theme.chart_series.is_empty(),
                "{file}: series palette must not be empty"
            );
            for (index, style) in theme.chart_series.iter().enumerate() {
                assert_eq!(
                    style.bg, interior,
                    "{file}: chart series[{index}] background must derive from the window interior"
                );
            }

            assert_eq!(
                theme.memo_normal.bg, interior,
                "{file}: memo normal background"
            );
            assert_eq!(
                theme.memo_focused.bg, interior,
                "{file}: memo focused background"
            );
            let expected_selection = legacy
                .menu_box
                .selected
                .to_style()
                .bg
                .or_else(|| legacy.menu_bar.selected.to_style().bg)
                .or_else(|| legacy.button.focused.to_style().bg);
            assert_eq!(
                theme.memo_selection.bg, expected_selection,
                "{file}: selection background must derive from the theme accent"
            );
            assert!(
                theme.memo_selection.bg.is_some(),
                "{file}: selection background must be set"
            );
        }
        assert!(
            checked >= 7,
            "Expected at least 7 shipped themes, inspected {checked}"
        );
    }

    #[test]
    fn test_modern_theme_uses_its_own_chart_and_editor_backgrounds() {
        let path = std::path::Path::new("themes/modern.json");
        if !path.exists() {
            return;
        }
        let theme = ThemeData::load_from_file(path)
            .unwrap_or_else(|e| panic!("Failed to load modern.json: {e}"))
            .to_theme();
        assert_eq!(theme.window_interior.bg, Some(Color::Rgb(0x1e, 0x1e, 0x26)));
        assert_eq!(theme.chart_label.bg, theme.window_interior.bg);
        assert_eq!(theme.memo_normal.bg, theme.window_interior.bg);
        assert_eq!(theme.memo_focused.bg, theme.window_interior.bg);
        assert_ne!(
            theme.chart_label.bg,
            Some(Color::Blue),
            "must not fall back to Turbo Vision blue"
        );
    }

    #[test]
    fn test_workbench_theme_roundtrip() {
        let path = std::path::Path::new("themes/workbench.json");
        if !path.exists() {
            // Skip in CI environments where themes/ may not exist
            return;
        }
        let data = ThemeData::load_from_file(path)
            .unwrap_or_else(|e| panic!("Failed to load workbench.json: {e}"));
        let theme = data.to_theme();

        let roundtrip_data = ThemeData::from_theme(&theme, "Workbench");
        let json = roundtrip_data.to_json().expect("Should serialize");
        let parsed = ThemeData::from_json(&json).expect("Should parse");
        let restored = parsed.to_theme();

        // Spot-check the fields that define the Workbench look.
        assert_eq!(
            restored.window_title_active.bg,
            Some(Color::Rgb(0x66, 0x88, 0xBB))
        );
        assert_eq!(
            restored.window_interior.bg,
            Some(Color::Rgb(0xAA, 0xAA, 0xAA))
        );
        assert_eq!(restored.border_tl, '┌');
        assert_eq!(restored.close_button_text, "[■]");
        assert_eq!(restored.resize_grip_char, '◢');

        // The unmodified theme must survive the full roundtrip unchanged.
        assert_eq!(
            restored.window_title_active.bg,
            theme.window_title_active.bg
        );
        assert_eq!(restored.window_interior.bg, theme.window_interior.bg);
        assert_eq!(restored.border_tl, theme.border_tl);
        assert_eq!(restored.close_button_text, theme.close_button_text);
        assert_eq!(restored.resize_grip_char, theme.resize_grip_char);

        // Link pens survive the roundtrip, including the underline modifier.
        assert_eq!(restored.link.fg, theme.link.fg);
        assert_eq!(restored.link.bg, theme.link.bg);
        assert_eq!(restored.link_hover.fg, theme.link_hover.fg);
        assert_eq!(restored.link_hover.bg, theme.link_hover.bg);
        assert_eq!(restored.link_visited.fg, theme.link_visited.fg);
        assert_eq!(restored.link_visited.bg, theme.link_visited.bg);
        assert!(restored.link.add_modifier.contains(Modifier::UNDERLINED));
        assert!(restored
            .link_hover
            .add_modifier
            .contains(Modifier::UNDERLINED));
        assert!(restored
            .link_visited
            .add_modifier
            .contains(Modifier::UNDERLINED));
    }

    #[test]
    fn test_cursor_defaults_for_legacy_theme() {
        let mut value = serde_json::to_value(ThemeData::from_theme(&Theme::turbo_vision(), "t"))
            .expect("serialize");
        value
            .as_object_mut()
            .expect("theme data is an object")
            .remove("cursor");

        let data: ThemeData = serde_json::from_value(value).expect("deserialize");
        assert_eq!(data.cursor.shape, CursorShapeValue::Block);
        assert!(data.cursor.blink);
        assert_eq!(data.cursor.width_px, 2);

        let theme = data.to_theme();
        assert_eq!(theme.cursor_shape, CursorShape::Block);
        assert!(theme.cursor_blink);
        assert_eq!(theme.cursor_width_px, 2);
    }

    #[test]
    fn test_cursor_section_values_and_roundtrip() {
        let mut value = serde_json::to_value(ThemeData::from_theme(&Theme::turbo_vision(), "t"))
            .expect("serialize");
        value["cursor"] = serde_json::json!({ "shape": "bar", "blink": false, "width_px": 3 });

        let data: ThemeData = serde_json::from_value(value).expect("deserialize");
        let theme = data.to_theme();
        assert_eq!(theme.cursor_shape, CursorShape::Bar);
        assert!(!theme.cursor_blink);
        assert_eq!(theme.cursor_width_px, 3);

        let json = data.to_json().expect("serialize");
        let parsed = ThemeData::from_json(&json).expect("parse");
        assert_eq!(parsed.cursor.shape, CursorShapeValue::Bar);
        assert!(!parsed.cursor.blink);
        assert_eq!(parsed.cursor.width_px, 3);
    }
}
