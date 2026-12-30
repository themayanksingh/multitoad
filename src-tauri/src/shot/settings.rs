//! What the person chose for screenshots.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use super::desk::Tool;
use super::doc::{Fill, Head, Hide, Rgba, Stroke, TextLook};
use super::file::{Format, DEFAULT_NAME};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowBackground {
    #[default]
    Wallpaper,
    Transparent,
    Solid,
    /// The window alone, without room for a shadow.
    Trimmed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opens {
    #[default]
    Thumbnail,
    Editor,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hides {
    #[default]
    Soon,
    ClickOutside,
    Never,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorFormat {
    #[default]
    Hex,
    /// Hex without the #.
    Plain,
    Rgb,
    Hsl,
    Oklch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Contrast {
    #[default]
    Wcag,
    Apca,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShotSettings {
    /// After a capture.
    pub show: bool,
    pub copy: bool,
    pub save: bool,
    /// What `show` opens. The name is older than its use for every kind of capture.
    pub area_opens: Opens,
    pub thumbnail_hides: Hides,
    /// Empty means the Desktop.
    pub folder: String,
    pub format: Format,
    /// Save and copy at 1x.
    pub plain_size: bool,
    pub name: String,
    pub lens: bool,
    pub window_background: WindowBackground,
    /// `RRGGBB`, for [`WindowBackground::Solid`].
    pub window_color: String,
    pub scroll_max: u32,
    /// 1 (slow) to 3 (fast).
    pub scroll_speed: u8,
    /// Reading text puts broken lines back together.
    pub join_lines: bool,
    pub color_format: ColorFormat,
    pub contrast: Contrast,
    /// Sizes in pixels, not points.
    pub pixels: bool,
    pub history: bool,
    pub style: Style,
}

impl Default for ShotSettings {
    fn default() -> Self {
        Self {
            show: true,
            copy: true,
            save: false,
            area_opens: Opens::Thumbnail,
            thumbnail_hides: Hides::Soon,
            folder: String::new(),
            format: Format::Png,
            plain_size: false,
            name: DEFAULT_NAME.to_string(),
            lens: false,
            window_background: WindowBackground::Wallpaper,
            window_color: "FFFFFF".to_string(),
            scroll_max: 20_000,
            scroll_speed: 2,
            join_lines: false,
            color_format: ColorFormat::Hex,
            contrast: Contrast::Wcag,
            pixels: false,
            history: false,
            style: Style::default(),
        }
    }
}

impl ShotSettings {
    /// Whether a capture ends up anywhere the person can find it.
    pub fn goes_somewhere(&self) -> bool {
        self.show || self.copy || self.save
    }

    pub fn folder(&self) -> std::path::PathBuf {
        let typed = self.folder.trim();
        if !typed.is_empty() {
            return typed.into();
        }
        dirs::desktop_dir().unwrap_or_else(std::env::temp_dir)
    }
}

/// How the next drawing looks. Each tool keeps its own size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub color: Rgba,
    /// The highlighter keeps its own colour.
    pub marker: Rgba,
    /// Colours the person added.
    pub own: Vec<Rgba>,
    pub sizes: BTreeMap<Tool, f64>,
    pub head: Head,
    pub fill: Fill,
    pub stroke: Stroke,
    pub look: TextLook,
    pub hide: Hide,
    pub strength: u8,
    pub dark: u8,
    pub zoom: f64,
    pub snap: bool,
}

pub const COLORS: [Rgba; 8] = [
    [235, 64, 52, 255],
    [250, 140, 30, 255],
    [250, 200, 40, 255],
    [40, 175, 95, 255],
    [30, 120, 240, 255],
    [150, 80, 220, 255],
    [20, 20, 22, 255],
    [255, 255, 255, 255],
];

impl Default for Style {
    fn default() -> Self {
        Self {
            color: COLORS[0],
            marker: COLORS[2],
            own: Vec::new(),
            sizes: BTreeMap::new(),
            head: Head::default(),
            fill: Fill::default(),
            stroke: Stroke::default(),
            look: TextLook::default(),
            hide: Hide::default(),
            strength: 5,
            dark: 5,
            zoom: 2.0,
            snap: true,
        }
    }
}

impl Style {
    pub fn color(&self, tool: Tool) -> Rgba {
        if tool == Tool::Highlight { self.marker } else { self.color }
    }

    pub fn set_color(&mut self, tool: Tool, color: Rgba) {
        *if tool == Tool::Highlight { &mut self.marker } else { &mut self.color } = color;
    }

    pub fn size(&self, tool: Tool) -> f64 {
        let usual = match tool {
            Tool::Text => 20.0,
            Tool::Highlight => 5.0,
            Tool::Ruler => 2.0,
            _ => 4.0,
        };
        self.sizes.get(&tool).copied().unwrap_or(usual)
    }
}
