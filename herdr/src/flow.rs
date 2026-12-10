//! The delivery line for the watched session, tied to GhostCTO profiles:
//! code is written, the Security profile checks it, then the Committer
//! profile records it. The code stage names the profile that wrote the code,
//! such as Web Designer for a UI change.
//!
//! Only profile runs move a change forward; git and other tools are not
//! watched. A change closes when the Committer profile has run and the turn
//! ends or new code is written. A Committer run with no Security run since
//! the last edit is marked as having skipped security, and an edit after a
//! Security run makes that run stale.

use std::collections::HashMap;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::contract::Roles;
use crate::events::{Event, Kind};

const HISTORY: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Code,
    Security,
    Commit,
}

const STAGES: [Stage; 3] = [Stage::Code, Stage::Security, Stage::Commit];

impl Stage {
    fn word(self, short: bool) -> &'static str {
        match (self, short) {
            (Stage::Code, _) => "code",
            (Stage::Security, false) => "security",
            (Stage::Security, true) => "sec",
            (Stage::Commit, _) => "commit",
        }
    }
}

/// One change on its way from edit to commit. Times are Unix seconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    /// Last file edit.
    pub code: Option<u64>,
    /// Profiles that made the edits, in the order they first edited.
    pub authors: Vec<String>,
    /// Last Security profile run after the last edit.
    pub security: Option<u64>,
    /// First Committer profile run.
    pub commit: Option<u64>,
}

impl Change {
    pub fn skipped_security(&self) -> bool {
        self.commit.is_some() && self.security.is_none()
    }

    fn started(&self) -> bool {
        self.code.is_some() || self.security.is_some() || self.commit.is_some()
    }
}

#[derive(Clone, Debug, Default)]
pub struct Flow {
    /// The change still open.
    pub current: Change,
    /// Closed changes, oldest first.
    pub history: Vec<Change>,
    /// The stage the open change reached last in the current turn.
    pub at: Option<Stage>,
    /// The profile each agent started last in the current turn.
    active: HashMap<String, String>,
    /// Which profiles are the Security and Committer stages.
    roles: Roles,
}

impl Flow {
    pub fn new(roles: Roles) -> Self {
        Flow {
            roles,
            ..Flow::default()
        }
    }

    pub fn apply(&mut self, event: &Event) {
        // The first hook version wrote no time, so its events cannot be ordered.
        if event.ts == 0 {
            return;
        }
        match event.kind() {
            Some(Kind::Skill) => {
                if let Some(slug) = &event.profile {
                    self.active.insert(event.agent.clone(), slug.clone());
                }
                self.skill(event);
            }
            Some(Kind::Tool)
                if matches!(
                    event.tool.as_str(),
                    "Edit" | "Write" | "MultiEdit" | "NotebookEdit"
                ) =>
            {
                self.close();
                let author = self
                    .active
                    .get(&event.agent)
                    .or_else(|| self.active.get(""));
                if let Some(slug) = author.filter(|s| !self.current.authors.contains(s)) {
                    self.current.authors.push(slug.clone());
                }
                self.current.code = Some(event.ts);
                self.current.security = None;
                self.at = Some(Stage::Code);
            }
            Some(Kind::Stop) => {
                self.active.clear();
                self.close();
                self.at = None;
            }
            _ => {}
        }
    }

    fn skill(&mut self, event: &Event) {
        let Some(slug) = event.profile.as_deref() else {
            return;
        };
        match slug {
            s if s == self.roles.security && self.current.commit.is_none() => {
                self.current.security = Some(event.ts);
                self.at = Some(Stage::Security);
            }
            s if s == self.roles.commit => {
                self.current.commit.get_or_insert(event.ts);
                self.at = Some(Stage::Commit);
            }
            _ => {}
        }
    }

    /// Moves the open change to history once the Committer profile ran.
    fn close(&mut self) {
        if self.current.commit.is_none() {
            return;
        }
        self.history.push(std::mem::take(&mut self.current));
        if self.history.len() > HISTORY {
            self.history.remove(0);
        }
        self.at = None;
    }

    /// Rows to draw, newest first: the open change, then up to `closed`
    /// closed ones. The flag is true for the open change.
    pub fn rows(&self, closed: usize) -> Vec<(bool, &Change)> {
        let mut rows = Vec::new();
        if self.current.started() {
            rows.push((true, &self.current));
        }
        for change in self.history.iter().rev().take(closed) {
            rows.push((false, change));
        }
        rows
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Done,
    Pending,
    Active,
    Skipped,
    Unseen,
}

fn marks(change: &Change, live: bool, at: Option<Stage>) -> [Mark; 3] {
    let done = |t: Option<u64>| {
        if t.is_some() {
            Mark::Done
        } else {
            Mark::Pending
        }
    };
    let mut m = [
        match (change.code, live) {
            (Some(_), _) => Mark::Done,
            (None, true) => Mark::Pending,
            (None, false) => Mark::Unseen,
        },
        done(change.security),
        done(change.commit),
    ];
    if change.skipped_security() {
        m[1] = Mark::Skipped;
    }
    if live && let Some(i) = at.and_then(|s| STAGES.iter().position(|x| *x == s)) {
        m[i] = Mark::Active;
    }
    m
}

fn mark_span(mark: Mark, blink: bool) -> Span<'static> {
    let (glyph, style) = match mark {
        Mark::Done => ("●", Style::new().fg(Color::Green)),
        Mark::Pending => ("○", Style::new().add_modifier(Modifier::DIM)),
        Mark::Active if blink => ("○", Style::new().fg(Color::Yellow)),
        Mark::Active => (
            "◉",
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        ),
        Mark::Skipped => (
            "✗",
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        Mark::Unseen => ("·", Style::new().add_modifier(Modifier::DIM)),
    };
    Span::styled(glyph, style)
}

fn reached(mark: Mark) -> bool {
    matches!(mark, Mark::Done | Mark::Skipped | Mark::Active)
}

pub fn line(
    change: &Change,
    label: &str,
    live: bool,
    at: Option<Stage>,
    blink: bool,
    width: u16,
    names: &dyn Fn(&str) -> String,
) -> Line<'static> {
    let short = width < 52;
    let code_word = match change.authors.split_last() {
        None => "code".to_string(),
        Some((last, [])) => names(last),
        Some((last, rest)) => format!("{} +{}", names(last), rest.len()),
    };
    let m = marks(change, live, at);
    let mut spans = vec![Span::styled(
        format!("{label:<9.9} "),
        Style::new().add_modifier(Modifier::DIM),
    )];
    for (i, stage) in STAGES.iter().enumerate() {
        if i > 0 {
            let (rule, style) = if reached(m[i]) {
                ("━━ ", Style::new().fg(Color::Green))
            } else {
                ("── ", Style::new().add_modifier(Modifier::DIM))
            };
            spans.push(Span::styled(rule, style));
        }
        spans.push(mark_span(m[i], blink));
        let word_style = match m[i] {
            Mark::Skipped => Style::new().fg(Color::Red),
            Mark::Active => Style::new().fg(Color::Yellow),
            Mark::Done => Style::new(),
            _ => Style::new().add_modifier(Modifier::DIM),
        };
        let word = match stage {
            Stage::Code => code_word.as_str(),
            other => other.word(short),
        };
        spans.push(Span::styled(format!(" {word} "), word_style));
    }
    if m[1] == Mark::Skipped || (live && change.skipped_security()) {
        spans.push(Span::styled(
            " no security check",
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ));
    }
    Line::from(spans)
}

/// Rows the strip needs: a title and the changes.
pub fn height(flow: &Flow) -> u16 {
    let rows = flow.rows(3).len() as u16;
    if rows == 0 { 0 } else { rows + 1 }
}

/// How long ago a change was committed, short enough for the row label.
fn age(now: u64, ts: u64) -> String {
    match now.saturating_sub(ts) {
        s @ 0..=59 => format!("{s}s ago"),
        s @ 60..=3599 => format!("{}m ago", s / 60),
        s @ 3600..=86399 => format!("{}h ago", s / 3600),
        s => format!("{}d ago", s / 86400),
    }
}

pub fn draw(
    f: &mut Frame,
    area: Rect,
    flow: &Flow,
    working: bool,
    frame: usize,
    now: u64,
    names: &dyn Fn(&str) -> String,
) {
    let mut lines = vec![Line::styled(
        "Delivery  code → Security → Committer",
        Style::new().add_modifier(Modifier::BOLD),
    )];
    for (live, change) in flow.rows(3) {
        let label = match (live, change.commit) {
            (false, Some(ts)) => age(now, ts),
            (true, _) if working => "working".to_string(),
            _ => "open".to_string(),
        };
        lines.push(line(
            change,
            &label,
            live,
            flow.at,
            working && live && frame % 2 == 1,
            area.width,
            names,
        ));
    }
    f.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(json: String) -> Event {
        crate::contract::event(&json)
    }

    fn skill(ts: u64, skill: &str) -> Event {
        ev(format!(
            r#"{{"v":1,"pane":"p","session":"s","agent":"","ts":{ts},"kind":"skill","skill":"{skill}"}}"#
        ))
    }

    fn tool(ts: u64, tool: &str, detail: &str) -> Event {
        ev(format!(
            r#"{{"v":1,"pane":"p","session":"s","agent":"","ts":{ts},"kind":"tool","tool":"{tool}","detail":"{detail}"}}"#
        ))
    }

    fn stop(ts: u64) -> Event {
        ev(format!(
            r#"{{"v":1,"pane":"p","session":"s","agent":"","ts":{ts},"kind":"stop"}}"#
        ))
    }

    fn plain(slug: &str) -> String {
        slug.to_string()
    }

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn checked_change_runs_the_whole_line_and_closes_at_turn_end() {
        let mut f = Flow::default();
        f.apply(&tool(1, "Edit", "/a.rs"));
        f.apply(&skill(2, "ghostcto:security"));
        f.apply(&skill(3, "ghostcto:committer"));
        assert!(f.history.is_empty(), "open until the turn ends");
        f.apply(&stop(4));
        let c = &f.history[0];
        assert_eq!((c.code, c.security, c.commit), (Some(1), Some(2), Some(3)));
        assert!(!c.skipped_security());
        assert!(f.rows(3).iter().all(|(live, _)| !live));
        let l = text(&line(c, "1m ago", false, None, false, 80, &plain));
        assert!(l.contains("● code ━━ ● security ━━ ● commit"), "{l}");
        assert!(!l.contains("no security"));
    }

    #[test]
    fn git_alone_is_not_a_commit() {
        let mut f = Flow::default();
        f.apply(&tool(1, "Write", "/a.rs"));
        f.apply(&tool(2, "Bash", "git commit, git push"));
        f.apply(&stop(3));
        assert!(f.history.is_empty());
        let l = text(&line(&f.current, "open", true, f.at, false, 80, &plain));
        assert!(l.contains("● code ── ○ security ── ○ commit"), "{l}");
    }

    #[test]
    fn committer_without_security_is_marked_skipped() {
        let mut f = Flow::default();
        f.apply(&tool(1, "Write", "/a.rs"));
        f.apply(&skill(2, "ghostcto-committer"));
        let l = text(&line(&f.current, "working", true, f.at, false, 80, &plain));
        assert!(l.contains("✗ security ━━ ◉ commit"), "{l}");
        assert!(l.contains("no security check"), "{l}");
        f.apply(&tool(3, "Edit", "/b.rs"));
        assert!(f.history[0].skipped_security(), "next edit closes it");
        let l = text(&line(&f.history[0], "x", false, None, false, 80, &plain));
        assert!(l.contains("✗ security ━━ ● commit") && l.contains("no security check"));
        assert_eq!(f.current.code, Some(3));
    }

    #[test]
    fn an_edit_after_the_check_makes_it_stale() {
        let mut f = Flow::default();
        f.apply(&tool(1, "Edit", "/a.rs"));
        f.apply(&skill(2, "ghostcto-security"));
        f.apply(&tool(3, "Edit", "/a.rs"));
        f.apply(&skill(4, "ghostcto:committer"));
        f.apply(&stop(5));
        assert!(f.history[0].skipped_security());
    }

    #[test]
    fn live_row_pulses_the_active_stage() {
        let mut f = Flow::default();
        f.apply(&tool(1, "Edit", "/a.rs"));
        let l = text(&line(&f.current, "working", true, f.at, false, 80, &plain));
        assert!(l.contains("◉ code ── ○ security"), "{l}");
        let l = text(&line(&f.current, "working", true, f.at, true, 80, &plain));
        assert!(l.contains("○ code ── ○ security"), "{l}");
    }

    #[test]
    fn untimed_events_are_ignored() {
        let mut f = Flow::default();
        f.apply(&ev(
            r#"{"v":1,"pane":"p","skill":"ghostcto:committer"}"#.to_string()
        ));
        assert!(f.rows(3).is_empty());
    }

    #[test]
    fn code_names_the_profile_that_wrote_it() {
        let mut f = Flow::default();
        f.apply(&skill(1, "ghostcto:web-designer"));
        f.apply(&tool(2, "Edit", "/page.css"));
        let l = text(&line(&f.current, "open", true, f.at, false, 80, &plain));
        assert!(l.contains("◉ web-designer ── ○ security"), "{l}");
        f.apply(&skill(3, "ghostcto:developer"));
        f.apply(&tool(4, "Edit", "/a.rs"));
        f.apply(&skill(5, "ghostcto:security"));
        f.apply(&skill(6, "ghostcto:committer"));
        f.apply(&stop(7));
        let c = &f.history[0];
        assert_eq!(c.authors, vec!["web-designer", "developer"]);
        let l = text(&line(c, "x", false, None, false, 80, &plain));
        assert!(
            l.contains("● developer +1 ━━ ● security ━━ ● commit"),
            "{l}"
        );
        f.apply(&tool(8, "Edit", "/b.rs"));
        assert!(f.current.authors.is_empty(), "profiles end with the turn");
        let l = text(&line(&f.current, "open", true, f.at, false, 80, &plain));
        assert!(l.contains(" code ── "), "{l}");
    }

    #[test]
    fn ages_fit_the_label() {
        assert_eq!(age(100, 70), "30s ago");
        assert_eq!(age(1000, 700), "5m ago");
        assert_eq!(age(1_600_000, 0), "18d ago");
    }

    #[test]
    fn narrow_panes_use_short_words() {
        let mut f = Flow::default();
        f.apply(&tool(1, "Edit", "/a.rs"));
        f.apply(&skill(2, "ghostcto:committer"));
        f.apply(&stop(3));
        let l = text(&line(&f.history[0], "x", false, None, false, 40, &plain));
        assert!(
            l.contains("✗ sec ") && l.contains("no security check"),
            "{l}"
        );
    }
}
