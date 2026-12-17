//! Application-owned colors for the isolated native shell.

use opentui::prelude::*;

pub(super) struct RejenttDark;

impl RejenttDark {
    #[cfg(feature = "runtime-host")]
    pub(super) const USER_MESSAGE: Color = Color::hex(0x242424);
    #[cfg(feature = "runtime-host")]
    pub(super) const MENU_OVERLAY: Color = Color::rgba(0, 0, 0, 115);

    pub(super) const fn theme() -> Theme {
        Theme {
            background: Color::hex(0x141414),
            surface: Color::hex(0x232323),
            foreground: Color::hex(0xe6e6e6),
            muted: Color::hex(0xa6a6a6),
            accent: Color::hex(0x80cbbb),
            border: Color::hex(0x767676),
            focus: Color::hex(0x8cccca),
            selection_bg: Color::hex(0x35625d),
            selection_fg: Color::hex(0xf5f5f5),
            highlight_bg: Color::hex(0x354645),
            highlight_fg: Color::hex(0xf3f3f3),
            input_bg: Color::hex(0x232323),
            input_focused_bg: Color::hex(0x232323),
            cursor: Color::hex(0xe6e6e6),
            track: Color::hex(0x292929),
            thumb: Color::hex(0x808080),
            success: Color::hex(0x80cbbb),
            warning: Color::hex(0xf0c674),
            error: Color::hex(0xff7b7b),
        }
    }

    #[cfg(feature = "runtime-host")]
    pub(super) fn submitted_prompt(app: &App, goal: &str) -> View {
        let prompt = Text::new(app, format!("❯ {goal}"))
            .fg(app.theme().foreground)
            .wrap(WrapMode::Word)
            .shrink(0.0);
        // Paint the trailing space of each wrapped visual row without changing
        // the editable draft, any assistant cell, or transcript scroll policy.
        View::new(app)
            .column()
            .shrink(0.0)
            .bg(Self::USER_MESSAGE)
            .child(&prompt)
    }

    #[cfg(feature = "runtime-host")]
    pub(super) fn menu_insets(panel: &View, horizontal: u16, vertical: u16) {
        // Fit the border in the already reserved padding instead of adding
        // rows or columns. Very small layouts omit edges rather than content.
        let horizontal_edge = u16::from(horizontal > 0);
        let vertical_edge = u16::from(vertical > 0);
        let mut sides = Sides::NONE;
        if horizontal_edge != 0 {
            sides = sides | Sides::LEFT | Sides::RIGHT;
        }
        if vertical_edge != 0 {
            sides = sides | Sides::TOP | Sides::BOTTOM;
        }
        panel
            .border_sides(sides)
            .padding_x(horizontal - horizontal_edge)
            .padding_y(vertical - vertical_edge);
    }
}

#[cfg(all(test, feature = "runtime-host"))]
mod tests {
    use super::*;
    use opentui::testing::TestApp;

    #[test]
    fn only_submitted_rows_receive_the_band_and_keep_wrapping_on_resize() {
        let t = TestApp::with_options(140, 44, AppOptions::default().with_theme(RejenttDark::theme()));
        let app = t.app();
        let root = app.root().column();
        root.add(&Text::new(app, "assistant stays on canvas").height(1));
        let before = t.render();
        assert_eq!(before.cell(130, 1).unwrap().bg, app.theme().background);
        let goal = "Submitted prompt has enough ordinary words to wrap over a compact terminal without clipping";
        root.add(&RejenttDark::submitted_prompt(app, goal));
        root.add(&Text::new(app, "another assistant line").height(1));
        let wide = t.render();
        assert_eq!(wide.cell(130, 1).unwrap().bg, RejenttDark::USER_MESSAGE);
        assert_eq!(wide.cell(130, 2).unwrap().bg, app.theme().background);
        assert!(wide.text().contains(goal));
        t.resize(47, 16);
        let narrow = t.render();
        assert_eq!(narrow.cell(45, 0).unwrap().bg, app.theme().background);
        assert_eq!(narrow.cell(45, 1).unwrap().bg, RejenttDark::USER_MESSAGE);
        assert_eq!(narrow.cell(45, 2).unwrap().bg, RejenttDark::USER_MESSAGE);
        assert!(narrow.text().contains("without clipping"));
        assert!(narrow.text().contains("another assistant line"));
    }
}
