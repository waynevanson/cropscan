use super::*;

#[derive(Clone, Copy)]
pub(super) struct Theme {
    pub(super) sidebar_bg: Hsla,
    pub(super) panel_bg: Hsla,
    pub(super) page_bg: Hsla,
    /// Backdrop behind the PDF page and the selection viewer. Kept dark in both
    /// appearances so document edges and selection content stand out.
    pub(super) viewer_bg: Hsla,
    pub(super) text: Hsla,
    pub(super) muted: Hsla,
    pub(super) border: Hsla,
    pub(super) accent: Hsla,
    pub(super) hover: Hsla,
    pub(super) disabled_bg: Hsla,
    pub(super) subtle_bg: Hsla,
    pub(super) viewer_text: Hsla,
    pub(super) viewer_muted: Hsla,
    pub(super) error: Hsla,
}

impl Theme {
    pub(super) fn from_appearance(appearance: WindowAppearance) -> Self {
        let dark = matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );

        if dark {
            Self {
                sidebar_bg: color(0x0f172a),
                panel_bg: color(0x1e293b),
                page_bg: color(0x020617),
                viewer_bg: color(0x020617),
                text: color(0xe2e8f0),
                muted: color(0x94a3b8),
                border: color(0x334155),
                accent: color(0x3b82f6),
                hover: color(0x334155),
                disabled_bg: color(0x1e293b),
                subtle_bg: color(0x334155),
                viewer_text: color(0xf8fafc),
                viewer_muted: color(0x94a3b8),
                error: color(0xfca5a5),
            }
        } else {
            Self {
                sidebar_bg: color(0xf8fafc),
                panel_bg: color(0xffffff),
                page_bg: color(0xe2e8f0),
                viewer_bg: color(0x020617),
                text: color(0x0f172a),
                muted: color(0x64748b),
                border: color(0xdfe5ec),
                accent: color(0x2563eb),
                hover: color(0xf1f5f9),
                disabled_bg: color(0xe2e8f0),
                subtle_bg: color(0xf1f5f9),
                viewer_text: color(0x0f172a),
                viewer_muted: color(0x475569),
                error: color(0xb91c1c),
            }
        }
    }
}
pub(super) fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}
