//! Local wall-clock labels for actual conversation messages.

use opentui::{prelude::*, widget::WeakWidget};
use std::{cell::RefCell, rc::Rc};
use time::OffsetDateTime;

const MIN_COLUMNS: u16 = 64;
const LABEL_WIDTH: u16 = 8;

#[derive(Clone, Default)]
pub(super) struct MessageClock(Rc<RefCell<Vec<WeakWidget>>>);

impl MessageClock {
    pub(super) fn capture(&self, app: &App) -> Option<Text> {
        Some(self.label(app, OffsetDateTime::now_local().ok()?))
    }

    fn label(&self, app: &App, time: OffsetDateTime) -> Text {
        let label = Text::new(app, time_text(time.hour(), time.minute()))
            .align(Alignment::Right)
            .align_self(Align::Start)
            .width(LABEL_WIDTH)
            .height(1)
            .shrink(0.0)
            .fg(crate::RejenttDark::SECONDARY)
            .visible(app.size().0 >= MIN_COLUMNS);
        let mut labels = self.0.borrow_mut();
        labels.retain(|label| label.upgrade().is_some());
        labels.push(label.downgrade());
        label
    }

    pub(super) fn resize(&self, cols: u16) {
        self.0.borrow_mut().retain(|label| {
            if let Some(label) = label.upgrade() {
                label.visible(cols >= MIN_COLUMNS);
                true
            } else {
                false
            }
        });
    }
}

fn time_text(hour: u8, minute: u8) -> String {
    let period = if hour < 12 { "AM" } else { "PM" };
    let hour = (hour + 11) % 12 + 1;
    format!("{hour}:{minute:02} {period}")
}

/// Separate rail; the timestamp never draws over the content.
pub(super) fn row(app: &App, body: &impl Widget, label: Option<&Text>) -> View {
    let row = View::new(app).row().gap(1).shrink(0.0).min_width(0);
    row.child(&body.clone().grow(1.0).shrink(1.0).min_width(0));
    if let Some(label) = label {
        row.child(label);
    }
    crate::transcript_layout::align_message(app, &row);
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use opentui::testing::TestApp;

    #[test]
    fn local_time_label_is_stable_at_resize_and_midnight_noon_format() {
        assert_eq!(time_text(0, 5), "12:05 AM");
        assert_eq!(time_text(12, 7), "12:07 PM");
        assert_eq!(time_text(23, 59), "11:59 PM");
        let t = TestApp::new(140, 44);
        let app = t.app();
        let clock = MessageClock::default();
        let time = OffsetDateTime::from_unix_timestamp(3600 * 23 + 59 * 60).unwrap();
        let label = clock.label(app, time);
        let body = Text::new(app, "Body").wrap(WrapMode::Word);
        app.root().child(&row(app, &body, Some(&label)));
        assert!(t.render().text().contains("11:59 PM"));
        t.resize(47, 16);
        clock.resize(47);
        assert!(!t.render().text().contains("11:59 PM"));
        t.resize(140, 44);
        clock.resize(140);
        assert!(t.render().text().contains("11:59 PM"));
    }

    #[test]
    fn long_prompt_and_native_assistant_preview_never_overlap_the_time_rail() {
        let t = TestApp::new(140, 44);
        let app = t.app();
        let shell = crate::Shell::mount(app, std::path::Path::new("/workspace"), None);
        let time = OffsetDateTime::from_unix_timestamp(3600 * 23 + 59 * 60).unwrap();
        let clock = &shell.message_clock;
        let label = clock.label(app, time);
        let goal =
            "This submitted sentence wraps without ever overwriting the right hand time rail. "
                .repeat(2);
        let band = crate::RejenttDark::submitted_prompt(app, &goal, Some(&label));
        shell.transcript.add(&band);
        let answer_label = clock.label(app, time);
        let mut assistant = crate::streaming_presentation::AssistantMessage::mount_timed(
            app,
            &shell.transcript,
            4096,
            Some(&answer_label),
        );
        assistant
            .append("This answer uses the same measured transcript geometry.")
            .unwrap();
        assistant.paint_tick().unwrap();
        let preview = t.render();
        assert_eq!(label.rect().screen_x, 127.0);
        assert_eq!(answer_label.rect().screen_x, 127.0);
        assert!(band.rect().height >= 4.0);
        assert_eq!(preview.text().matches("11:59 PM").count(), 2);
        let before = answer_label.rect();
        assistant
            .complete("This answer uses the same measured transcript geometry.")
            .unwrap();
        t.render();
        assert_eq!(answer_label.rect(), before);
        t.resize(47, 16);
        shell.resize(47, 16);
        let compact = t.render();
        assert!(!compact.text().contains("11:59 PM"));
        assert!(compact.text().contains("This answer"));
    }
}
