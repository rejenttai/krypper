//! Presentation for the native chat; no task, input routing, or menu policy lives here.
use super::composer_state::{paint_draft, task_status};
use super::{status_text, ComposerStatus, PreviewHistory, ReplyViewport};
use crate::palette;
use ratatui::buffer::CellWidth;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::Frame;
use std::path::Path;

const SECONDARY: Style = Style::new().add_modifier(Modifier::DIM);

#[derive(Clone, Copy)]
pub(crate) enum NativeTheme {
    Dark,
    Light,
    Terminal,
}

impl NativeTheme {
    pub(crate) fn read() -> Self {
        let color = std::env::var("COLORTERM").unwrap_or_default();
        let terminal = std::env::var("TERM").unwrap_or_default();
        let background = std::env::var("COLORFGBG").ok().and_then(|v| {
            v.rsplit(';')
                .next()
                .and_then(|value| value.parse::<u8>().ok())
        });
        if std::env::var_os("NO_COLOR").is_some()
            || terminal == "dumb"
            || !matches!(color.as_str(), "truecolor" | "24bit")
        {
            return Self::Terminal;
        }
        match background {
            Some(0..=6 | 8) => Self::Dark,
            Some(7 | 9..=15) => Self::Light,
            _ => Self::Terminal,
        }
    }

    fn surface(self, submitted: bool) -> Style {
        let bg = match (self, submitted) {
            (Self::Dark, false) => Color::Rgb(55, 55, 55),
            (Self::Dark, true) => Color::Rgb(70, 70, 70),
            (Self::Light, false) => Color::Rgb(235, 235, 235),
            (Self::Light, true) => Color::Rgb(222, 222, 222),
            (Self::Terminal, _) => return Style::default(),
        };
        Style::default().bg(bg)
    }

    fn has_rails(self) -> bool {
        matches!(self, Self::Terminal)
    }
}

pub(crate) struct NativeFrame<'a> {
    pub history: &'a PreviewHistory,
    pub prompt: &'a str,
    pub reply_text: &'a str,
    pub activity: Option<&'static str>,
    pub reply_complete: bool,
    pub draft: &'a str,
    pub caret: usize,
    pub directory: &'a Path,
    pub route: Option<(&'a str, &'a str)>,
    pub warning: Option<&'static str>,
    pub status: ComposerStatus,
    pub theme: NativeTheme,
}

#[derive(Debug)]
struct Areas {
    transcript: Rect,
    activity: Rect,
    composer: Rect,
    editor: Rect,
    context: Rect,
    keys: Rect,
}

fn areas(view: Rect, draft_lines: usize, active: bool, has_route: bool) -> Areas {
    let keys = u16::from(view.height >= 3);
    let context = u16::from(has_route && view.height >= 8);
    let pad = u16::from(view.height >= 8);
    let input =
        (draft_lines.clamp(1, 3) as u16).min(view.height.saturating_sub(keys + context + 2 * pad));
    let activity = u16::from(active && view.height > input + keys + context + 2 * pad);
    let occupied = input + keys + context + 2 * pad + activity;
    let free = view.height.saturating_sub(occupied);
    let gap = u16::from(view.height >= 8 && free > 0);
    let transcript = free - gap;
    let region = |row, height| Rect::new(view.x, view.y + row, view.width, height);
    let activity_row = transcript + gap;
    let composer = activity_row + activity;
    Areas {
        transcript: region(0, transcript),
        activity: region(activity_row, activity),
        composer: region(composer, input + 2 * pad),
        editor: region(composer + pad, input),
        context: region(view.height - keys - context, context),
        keys: region(view.height - keys, keys),
    }
}

fn safe_context(label: &str) -> String {
    label
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                '�'
            } else {
                ch
            }
        })
        .collect()
}

fn directory_label(path: &Path, cells: u16) -> String {
    let fits = |s: &str| Line::raw(s).width() <= usize::from(cells);
    let full = safe_context(&path.to_string_lossy());
    if fits(&full) {
        return full;
    }
    path.file_name()
        .map(|p| format!("…/{}", safe_context(&p.to_string_lossy())))
        .filter(|s| fits(s))
        .unwrap_or_else(|| {
            if cells > 0 {
                "…".to_owned()
            } else {
                String::new()
            }
        })
}

fn transcript<'a>(state: &'a NativeFrame<'a>, width: u16) -> Text<'a> {
    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            Span::styled("  >_ ", Style::default().fg(Color::Cyan)),
            Span::styled("Rejentt", Style::default().add_modifier(Modifier::BOLD)),
            Span::styled(concat!(" (v", env!("CARGO_PKG_VERSION"), ")"), SECONDARY),
        ]),
        Line::styled(
            format!(
                "     {}",
                directory_label(state.directory, width.saturating_sub(5))
            ),
            SECONDARY,
        ),
        Line::default(),
    ];
    if state.history.omitted {
        lines.push(Line::styled("  [Earlier turns omitted]", SECONDARY));
        lines.push(Line::default());
    }
    for turn in &state.history.turns {
        push_turn(
            &mut lines,
            &turn.prompt,
            &turn.reply,
            state.theme,
            turn.outcome == "Succeeded",
            width,
        );
        lines.push(Line::styled(format!("  [{}]", turn.outcome), SECONDARY));
        lines.push(Line::default());
    }
    if !state.prompt.is_empty() {
        push_turn(
            &mut lines,
            state.prompt,
            state.reply_text,
            state.theme,
            state.reply_complete,
            width,
        );
    } else if state.route.is_none() {
        lines.push(Line::styled(
            "  No manual model selected. /connect or rejentt setup.",
            SECONDARY,
        ));
    }
    if let Some(activity) = state.activity {
        lines.push(Line::styled(format!("· {activity}"), SECONDARY));
    }
    if let Some(warning) = state.warning {
        lines.push(Line::styled(
            format!("  {warning}"),
            Style::default().fg(Color::Yellow),
        ));
    }
    Text::from(lines)
}

enum Role {
    User,
    Assistant,
    TaskNotice,
}

fn push_turn<'a>(
    lines: &mut Vec<Line<'a>>,
    prompt: &'a str,
    reply: &'a str,
    theme: NativeTheme,
    complete: bool,
    width: u16,
) {
    append_role(
        lines,
        prompt
            .split('\n')
            .map(|line| Line::raw(line).style(theme.surface(true))),
        Role::User,
        width,
    );
    if !reply.is_empty() {
        lines.push(Line::default());
        if complete {
            let reply = super::reply_text::native_assistant_text(reply, true);
            append_role(lines, reply.lines, Role::Assistant, width);
        } else {
            append_role(
                lines,
                reply.split('\n').map(|line| Line::styled(line, SECONDARY)),
                Role::TaskNotice,
                width,
            );
        }
    }
}

fn append_role<'a>(
    target: &mut Vec<Line<'a>>,
    source: impl IntoIterator<Item = Line<'a>>,
    role: Role,
    width: u16,
) {
    let have_gutter = width >= 4;
    // Submitted prompts reserve the one-column reference margin. The
    // editable prompt instead keeps its separate existing end-caret cell.
    let right = u16::from(matches!(role, Role::User) && width >= 5);
    let content_width = width.saturating_sub(2 * u16::from(have_gutter) + right);
    let (marker, accent) = match role {
        Role::User => ("› ", SECONDARY.add_modifier(Modifier::BOLD)),
        Role::Assistant => ("• ", SECONDARY),
        Role::TaskNotice => ("! ", Style::default().fg(Color::Yellow)),
    };
    let mut first = true;
    for line in source {
        let style = line.style;
        let begin = |first| {
            Line::from(vec![Span::styled(
                if !have_gutter {
                    ""
                } else if first {
                    marker
                } else {
                    "  "
                },
                accent,
            )])
            .style(style)
        };
        let mut row = begin(first);
        let mut used = 0;
        for span in line.spans {
            for word in span.content.split_inclusive(char::is_whitespace) {
                let word_width = word.cell_width();
                if used > 0 && word_width <= content_width && used + word_width > content_width {
                    target.push(row);
                    row = begin(false);
                    used = 0;
                }
                for cluster in Span::raw(word).styled_graphemes(Style::default()) {
                    let cluster = cluster.symbol;
                    let cells = cluster.cell_width();
                    if cells > content_width {
                        continue;
                    }
                    if used + cells > content_width {
                        target.push(row);
                        row = begin(false);
                        used = 0;
                    }
                    if row.spans.len() > 1
                        && row.spans.last().is_some_and(|p| p.style == span.style)
                    {
                        row.spans
                            .last_mut()
                            .expect("fragment exists")
                            .content
                            .to_mut()
                            .push_str(cluster);
                    } else {
                        row.spans.push(Span::styled(cluster.to_owned(), span.style));
                    }
                    used += cells;
                }
            }
        }
        target.push(row);
        first = false;
    }
}

fn context(state: &NativeFrame<'_>, width: u16) -> Line<'static> {
    let limit = usize::from(width.saturating_sub(2));
    let Some((p, m)) = state.route else {
        return Line::default();
    };
    let route = format!("{} / {}", safe_context(p), safe_context(m));
    let route = if Line::raw(&route).width() <= limit {
        route
    } else {
        "Model…".to_owned()
    };
    let route_cells = Line::raw(&route).width();
    let mode = " · Ask";
    let show_mode = route_cells + mode.len() <= limit;
    let spare =
        (limit.saturating_sub(route_cells + if show_mode { mode.len() } else { 0 } + 3)) as u16;
    let directory = directory_label(state.directory, spare);
    let mut row = Line::from(vec![
        Span::raw("  "),
        Span::styled(route, Style::default().fg(Color::Yellow)),
    ]);
    if show_mode {
        row.spans.push(Span::styled(mode, SECONDARY));
    }
    if !directory.is_empty() {
        row.spans.push(Span::styled(" · ", SECONDARY));
        row.spans
            .push(Span::styled(directory, Style::default().fg(Color::Green)));
    }
    row
}

fn hints(state: &NativeFrame<'_>, width: u16, busy: bool) -> Line<'static> {
    let choices = if busy {
        ["Ctrl+C cancel   Esc exit", "Ctrl+C cancel", "Esc"]
    } else if palette::help_discovery(state.draft) {
        let action = if state.draft == palette::HELP_COMMAND {
            "Enter menu"
        } else {
            "Tab complete"
        };
        [action, "/help", "Esc"]
    } else {
        [
            "Ctrl+P commands   Ctrl+O newline   Esc exit",
            "Ctrl+P commands",
            "Esc",
        ]
    };
    let hit = choices
        .into_iter()
        .find(|s| s.len() + 2 <= usize::from(width))
        .unwrap_or("");
    Line::styled(format!("  {hit}"), SECONDARY)
}

pub(crate) fn render(frame: &mut Frame<'_>, state: NativeFrame<'_>, viewport: &mut ReplyViewport) {
    let (label, color, busy, pulse) = task_status(state.status);
    let lines = state.draft.split('\n').count();
    let surface = areas(
        frame.area(),
        lines,
        !label.is_empty() || lines > 1,
        state.route.is_some(),
    );
    let body =
        Paragraph::new(transcript(&state, surface.transcript.width)).wrap(Wrap { trim: false });
    let offset = if surface.transcript.is_empty() {
        viewport.measure(0, 0)
    } else {
        viewport.measure(
            body.line_count(surface.transcript.width),
            surface.transcript.height,
        )
    };
    frame.render_widget(body.scroll((offset, 0)), surface.transcript);
    let summary = status_text(label, lines, surface.activity.width.saturating_sub(2));
    let mut activity = Line::styled(format!("  {summary}"), Style::default().fg(color));
    if let Some(color) =
        pulse.filter(|_| activity.width() + 2 <= usize::from(surface.activity.width))
    {
        activity
            .spans
            .push(Span::styled(" ●", Style::default().fg(color)));
    }
    frame.render_widget(activity, surface.activity);
    let mut editor = surface.editor;
    if state.theme.has_rails() && editor.width >= 6 {
        // Unknown terminal background: preserve readable terminal colors.
        for y in surface.composer.top()..surface.composer.bottom() {
            for x in [surface.composer.left(), surface.composer.right() - 1] {
                frame.render_widget(Line::styled("│", SECONDARY), Rect::new(x, y, 1, 1));
            }
        }
        editor.x += 1;
        editor.width -= 2;
    } else {
        frame.render_widget(
            Block::default().style(state.theme.surface(false)),
            surface.composer,
        );
    }
    let placeholder = if busy {
        None
    } else if state.route.is_none() {
        Some("Use /connect to select a model")
    } else {
        Some("Ask Rejentt to do anything")
    };
    paint_draft(frame, state.draft, state.caret, editor, placeholder, true);
    frame.render_widget(context(&state, surface.context.width), surface.context);
    frame.render_widget(hints(&state, surface.keys.width, busy), surface.keys);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, Terminal};

    fn row(terminal: &Terminal<TestBackend>, y: u16) -> String {
        let cells = terminal.backend().buffer();
        (0..cells.area.width)
            .map(|x| cells[(x, y)].symbol())
            .collect()
    }

    #[test]
    fn compact_regions_are_disjoint_and_keep_the_editor() {
        for height in 0..=28 {
            for width in [1, 2, 3, 4, 47, 80] {
                for draft in [1, 2, 3, 10] {
                    for active in [false, true] {
                        for route in [false, true] {
                            let shape = areas(Rect::new(3, 2, width, height), draft, active, route);
                            let rows = [
                                shape.transcript,
                                shape.activity,
                                shape.composer,
                                shape.context,
                                shape.keys,
                            ];
                            let mut end = 2;
                            for zone in rows.into_iter().filter(|rect| !rect.is_empty()) {
                                assert!(zone.y >= end);
                                end = zone.bottom();
                            }
                            assert!(end <= 2 + height);
                            assert_eq!(shape.editor.is_empty(), height == 0);
                            assert!(shape.editor.y >= shape.composer.y);
                            assert!(shape.editor.bottom() <= shape.composer.bottom());
                        }
                    }
                }
            }
        }
        let mut terminal = Terminal::new(TestBackend::new(3, 2)).unwrap();
        terminal
            .draw(|frame| {
                render(
                    frame,
                    NativeFrame {
                        history: &PreviewHistory::default(),
                        prompt: "",
                        reply_text: "",
                        activity: None,
                        reply_complete: false,
                        draft: "界",
                        caret: 0,
                        directory: Path::new("/tmp/example"),
                        route: None,
                        warning: None,
                        status: ComposerStatus::Task(None),
                        theme: NativeTheme::Dark,
                    },
                    &mut ReplyViewport::default(),
                )
            })
            .unwrap();
        assert_eq!(terminal.backend().buffer()[(0, 1)].symbol(), "界");
    }

    #[test]
    fn actual_empty_and_ready_shell_geometry_at_same_reference_sizes() {
        for (width, height) in [(80, 24), (47, 16)] {
            for route in [None, Some(("ollama", "fixture"))] {
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                let mut reply = ReplyViewport::default();
                terminal
                    .draw(|f| {
                        render(
                            f,
                            NativeFrame {
                                history: &PreviewHistory::default(),
                                prompt: "",
                                reply_text: "",
                                activity: None,
                                reply_complete: false,
                                draft: "",
                                caret: 0,
                                directory: Path::new("/tmp/example"),
                                route,
                                warning: None,
                                status: ComposerStatus::Task(None),
                                theme: NativeTheme::Dark,
                            },
                            &mut reply,
                        )
                    })
                    .unwrap();
                let editor = height - 3 - u16::from(route.is_some());
                assert!(row(&terminal, 1).starts_with("  >_ Rejentt"));
                assert!(row(&terminal, 2).starts_with("     /tmp/example"));
                assert!(row(&terminal, editor).starts_with(if route.is_some() {
                    "› Ask Rejentt"
                } else {
                    "› Use /connect"
                }));
                for y in (editor - 1)..=(editor + 1) {
                    assert_eq!(
                        terminal.backend().buffer()[(width - 1, y)].bg,
                        Color::Rgb(55, 55, 55)
                    );
                }
                assert!(row(&terminal, height - 1).contains("Ctrl+P commands"));
                if route.is_some() {
                    assert!(row(&terminal, height - 2).contains("ollama / fixture"));
                }
            }
        }
    }

    #[test]
    fn owned_role_and_soft_wrap_keep_real_provenance_and_gutter() {
        let mut lines = Vec::new();
        let prompt = "相手の文章 alpha beta γamma これは折り返すまで続く";
        let response = "A **real** answer with code like `α` and a longer continuation with 日本語";
        push_turn(&mut lines, prompt, response, NativeTheme::Dark, true, 47);
        let layout = lines.iter().map(Line::to_string).collect::<Vec<_>>();
        assert!(layout[0].starts_with("› "));
        assert!(layout[1].starts_with("  "));
        let answer = layout
            .iter()
            .position(|line| line.starts_with("• "))
            .unwrap();
        assert!(layout[answer + 1].starts_with("  "));
        assert!(lines.iter().all(|line| line.width() <= 47));

        lines.clear();
        push_turn(
            &mut lines,
            "task",
            "Task failed.",
            NativeTheme::Dark,
            false,
            47,
        );
        assert!(lines
            .iter()
            .any(|line| line.to_string() == "! Task failed."));
        assert!(lines.iter().all(|line| !line.to_string().starts_with("• ")));
    }

    #[test]
    fn submitted_wrap_and_editable_end_caret_share_the_reference_text_capacity() {
        use ratatui::backend::Backend;

        for (width, height) in [(80, 24), (47, 16)] {
            let text_width = usize::from(width - 3);
            let content = "x".repeat(text_width + 1);
            let mut user = Vec::new();
            append_role(&mut user, [Line::raw(&content)], Role::User, width);
            assert_eq!(user.len(), 2);
            assert_eq!(user[0].width(), usize::from(width - 1));
            assert_eq!(user[1].to_string(), "  x");

            let mut assistant = Vec::new();
            append_role(
                &mut assistant,
                [Line::raw(&content)],
                Role::Assistant,
                width,
            );
            assert_eq!(assistant.len(), 1);
            assert_eq!(assistant[0].width(), usize::from(width));

            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            terminal
                .draw(|frame| {
                    render(
                        frame,
                        NativeFrame {
                            history: &PreviewHistory::default(),
                            prompt: "",
                            reply_text: "",
                            activity: None,
                            reply_complete: false,
                            draft: &content,
                            caret: content.len(),
                            directory: Path::new("/tmp/example"),
                            route: Some(("ollama", "fixture")),
                            warning: None,
                            status: ComposerStatus::Task(None),
                            theme: NativeTheme::Dark,
                        },
                        &mut ReplyViewport::default(),
                    )
                })
                .unwrap();
            let caret = terminal.backend_mut().get_cursor_position().unwrap();
            assert_eq!(caret.x, width - 1);
            let cells = terminal.backend().buffer();
            assert_eq!(cells[(width - 2, caret.y)].symbol(), "x");
            assert_eq!(cells[(width - 1, caret.y)].symbol(), " ");
            assert_eq!(cells[(width - 1, caret.y)].bg, Color::Rgb(55, 55, 55));
        }
    }

    #[test]
    fn supported_conversation_waiting_and_errors_share_one_shell() {
        let mut terminal = Terminal::new(TestBackend::new(47, 16)).unwrap();
        let mut reply = ReplyViewport::default();
        let mut history = PreviewHistory::default();
        history.record(
            "earlier real question",
            "earlier real answer",
            rejentt::task_lifecycle::TaskState::Succeeded,
        );
        terminal
            .draw(|f| {
                render(
                    f,
                    NativeFrame {
                        history: &history,
                        prompt: "Explain this file",
                        reply_text: "Actual task response",
                        activity: Some("File read"),
                        reply_complete: true,
                        draft: "second draft",
                        caret: 7,
                        directory: Path::new("/tmp/example"),
                        route: Some(("ollama", "fixture")),
                        warning: Some("Workspace access denied."),
                        status: ComposerStatus::LocalCancellationPending,
                        theme: NativeTheme::Dark,
                    },
                    &mut reply,
                )
            })
            .unwrap();
        let rows = (0..16).map(|y| row(&terminal, y)).collect::<Vec<_>>();
        assert!(rows.iter().any(|r| r.starts_with("› Explain this file")));
        assert!(rows.iter().any(|r| r.starts_with("• Actual task response")));
        assert!(rows.iter().any(|r| r.contains("Workspace access denied.")));
        assert!(rows.iter().any(|r| r.contains("cancelling")));
        assert!(rows[12].starts_with("› second draft"));
        assert!(rows[15].contains("Ctrl+C cancel"));
        assert_eq!(
            terminal.backend().buffer()[(0, 12)].bg,
            Color::Rgb(55, 55, 55)
        );
    }
}
