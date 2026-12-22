//! Semantic color palette for Tapiti's 2D map, charts, and chrome (light & dark themes).

use gpui_kit::{Hsla, rgb};
use tapiti_core::generate::Role;

pub const SHAPE_CLASSES: [&str; 5] = ["rect", "disc", "oct", "L", "star"];

#[derive(Clone, Copy, Debug)]
pub struct MapPalette {
    pub background: Hsla,
    pub surface: Hsla,
    pub corridor: Hsla,
    pub grid: Hsla,
    pub ink: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub success: Hsla,
    pub danger: Hsla,
    pub warning: Hsla,
    pub pinned_gold: Hsla,
    pub dark: bool,
}

impl MapPalette {
    #[must_use]
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                background: rgb(0x0013_151a).into(),
                surface: rgb(0x001b_1e26).into(),
                corridor: rgb(0x004a_5260).into(),
                grid: rgb(0x0027_2c38).into(),
                ink: rgb(0x00e4_e8f0).into(),
                muted: rgb(0x008c_95a8).into(),
                accent: rgb(0x0052_8bff).into(),
                success: rgb(0x003f_b97f).into(),
                danger: rgb(0x00e0_635a).into(),
                warning: rgb(0x00e0_8a3c).into(),
                pinned_gold: rgb(0x00f2_b83b).into(),
                dark: true,
            }
        } else {
            Self {
                background: rgb(0x00f4_f6fa).into(),
                surface: rgb(0x00ff_ffff).into(),
                corridor: rgb(0x00a9_b1bd).into(),
                grid: rgb(0x00db_e0e8).into(),
                ink: rgb(0x001b_212c).into(),
                muted: rgb(0x005c_6678).into(),
                accent: rgb(0x0028_64e6).into(),
                success: rgb(0x001e_8a56).into(),
                danger: rgb(0x00c9_3b35).into(),
                warning: rgb(0x00c2_6e1e).into(),
                pinned_gold: rgb(0x00d9_9b1e).into(),
                dark: false,
            }
        }
    }

    #[must_use]
    pub fn shape(&self, class: &str) -> Hsla {
        let hex = match (class, self.dark) {
            ("rect", true) => 0x0049_6c9a,
            ("disc", true) => 0x0029_a89a,
            ("oct", true) => 0x009b_78d1,
            ("L", true) => 0x00ce_843c,
            ("star", true) => 0x00d0_ae38,
            ("rect", false) => 0x0031_5f96,
            ("disc", false) => 0x0008_7f76,
            ("oct", false) => 0x0072_53af,
            ("L", false) => 0x00a9_5812,
            ("star", false) => 0x0093_6c00,
            _ => 0x0059_677a,
        };
        rgb(hex).into()
    }

    #[must_use]
    pub const fn role(&self, role: Role) -> Hsla {
        match role {
            Role::Entrance => self.success,
            Role::Exit => self.accent,
            Role::Plain => self.grid,
        }
    }

    #[must_use]
    pub fn on_room() -> Hsla {
        rgb(0x00ff_ffff).into()
    }
}
