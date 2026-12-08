//! The gpui window: file list | conflict sides | live result preview.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Editor, EditorState, InputEvent, Position};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    WindowExt as _, h_flex, h_resizable, resizable_panel, v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, ClickEvent, Context, Entity, FocusHandle, HighlightStyle, Hsla, KeyBinding,
    ScrollHandle, SharedString, StyledText, Subscription, TitlebarOptions, Window, WindowBounds,
    WindowOptions, actions, div, px, size,
};

use crate::conflict::Hunk;
use crate::github::{GitHub, PrInfo};
use crate::model::Session;
use crate::picks::{self, Pick, RowKind, SideDiff};
use crate::resolution::{Origin, Resolution};

actions!(
    manydiff,
    [
        NextHunk,
        PrevHunk,
        NextFile,
        PrevFile,
        SaveFile,
        EditResult,
        ResetHunk,
        Quit,
        ToggleFileList,
        Take1,
        Take2,
        Take3,
        Take4,
        Take5,
        Take6,
        Take7,
        Take8,
        Take9
    ]
);

const CONTEXT: &str = "Manydiff";

/// Opens the window and runs until it is closed. The process exits with 0 if
/// every loaded file was saved fully resolved, 1 otherwise.
pub fn run(session: Session) -> bool {
    let all_resolved = Arc::new(AtomicBool::new(false));
    let flag = all_resolved.clone();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            bind_keys(cx);
            crate::menus::install(cx);

            let on_close = flag.clone();
            cx.on_window_closed(move |cx, _| {
                if cx.windows().is_empty() {
                    exit(&on_close);
                }
            })
            .detach();
            let on_quit = flag.clone();
            cx.on_action(move |_: &Quit, _| exit(&on_quit));

            let bounds = Bounds::centered(None, size(px(1500.), px(950.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("manydiff".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            let flag = flag.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| AppView::new(session, flag, window, cx))
            })
            .expect("failed to open window");
            cx.activate(true);
        });
    all_resolved.load(Ordering::SeqCst)
}

fn exit(all_resolved: &AtomicBool) -> ! {
    std::process::exit(if all_resolved.load(Ordering::SeqCst) {
        0
    } else {
        1
    })
}

fn bind_keys(cx: &mut App) {
    let nav = Some("Manydiff && !Input");
    let ctx = Some(CONTEXT);
    // Modifier shortcuts first: macOS menus display the first binding of each
    // action (see menus.rs), and these also work while the editor has focus.
    cx.bind_keys([
        KeyBinding::new("alt-cmd-down", NextHunk, ctx),
        KeyBinding::new("alt-cmd-up", PrevHunk, ctx),
        KeyBinding::new("shift-cmd-]", NextFile, ctx),
        KeyBinding::new("shift-cmd-[", PrevFile, ctx),
        KeyBinding::new("cmd-e", EditResult, ctx),
        KeyBinding::new("cmd-b", ToggleFileList, ctx),
        KeyBinding::new("cmd-backspace", ResetHunk, ctx),
        KeyBinding::new("cmd-1", Take1, ctx),
        KeyBinding::new("cmd-2", Take2, ctx),
        KeyBinding::new("cmd-3", Take3, ctx),
        KeyBinding::new("cmd-4", Take4, ctx),
        KeyBinding::new("cmd-5", Take5, ctx),
        KeyBinding::new("cmd-6", Take6, ctx),
        KeyBinding::new("cmd-7", Take7, ctx),
        KeyBinding::new("cmd-8", Take8, ctx),
        KeyBinding::new("cmd-9", Take9, ctx),
    ]);
    cx.bind_keys([
        KeyBinding::new("j", NextHunk, nav),
        KeyBinding::new("down", NextHunk, nav),
        KeyBinding::new("k", PrevHunk, nav),
        KeyBinding::new("up", PrevHunk, nav),
        KeyBinding::new("shift-j", NextFile, nav),
        KeyBinding::new("shift-k", PrevFile, nav),
        KeyBinding::new("e", EditResult, nav),
        KeyBinding::new("b", ToggleFileList, nav),
        KeyBinding::new("u", ResetHunk, nav),
        KeyBinding::new("1", Take1, nav),
        KeyBinding::new("2", Take2, nav),
        KeyBinding::new("3", Take3, nav),
        KeyBinding::new("4", Take4, nav),
        KeyBinding::new("5", Take5, nav),
        KeyBinding::new("6", Take6, nav),
        KeyBinding::new("7", Take7, nav),
        KeyBinding::new("8", Take8, nav),
        KeyBinding::new("9", Take9, nav),
        KeyBinding::new("cmd-s", SaveFile, ctx),
        KeyBinding::new("ctrl-s", SaveFile, ctx),
        KeyBinding::new("cmd-q", Quit, None),
    ]);
}

/// The result file of `file` open in an editor (see `edit.rs`).
struct Editing {
    file: usize,
    state: Entity<EditorState>,
    _sub: Subscription,
}

pub struct AppView {
    session: Session,
    file: usize,
    hunk: usize,
    /// Commit ids whose full message is expanded.
    expanded: HashSet<String>,
    editing: Option<Editing>,
    preview_scroll: ScrollHandle,
    focus: FocusHandle,
    all_resolved: Arc<AtomicBool>,
    /// PR per commit id. Absent: lookup pending (or GitHub unavailable).
    prs: HashMap<String, Option<PrInfo>>,
    /// Whether PR lookups are running at all (gh + GitHub remote present).
    pr_lookup_active: bool,
    /// Sides set aside while working out a merge: (file, hunk, side).
    /// Purely visual; never affects the result.
    dismissed: HashSet<(usize, usize, usize)>,
    show_file_list: bool,
    /// Whether the result shows what changed within edited lines.
    show_line_changes: bool,
    /// Last diff row clicked in a side card, for shift-click ranges:
    /// (file, hunk, side, row).
    line_anchor: Option<(usize, usize, usize, usize)>,
}

impl AppView {
    fn new(
        session: Session,
        all_resolved: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut view = AppView {
            session,
            file: 0,
            hunk: 0,
            expanded: HashSet::new(),
            editing: None,
            preview_scroll: ScrollHandle::new(),
            focus,
            all_resolved,
            prs: HashMap::new(),
            pr_lookup_active: false,
            dismissed: HashSet::new(),
            show_file_list: true,
            show_line_changes: false,
            line_anchor: None,
        };
        view.spawn_pr_lookups(cx);
        view
    }

    /// Looks up the PR of every side's commit in the background, current
    /// file first, updating the view as each one lands.
    fn spawn_pr_lookups(&mut self, cx: &mut Context<Self>) {
        let mut commits: Vec<String> = Vec::new();
        for f in &self.session.files {
            for h in f.conflict.hunks() {
                for s in &h.sides {
                    if let Some(c) = &s.label.commit_id {
                        if !commits.contains(c) {
                            commits.push(c.clone());
                        }
                    }
                }
            }
        }
        if commits.is_empty() {
            return;
        }
        self.pr_lookup_active = true;
        let repo = self.session.repo.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let gh = {
                let repo = repo.clone();
                executor.spawn(async move { GitHub::discover(&repo) }).await
            };
            let Some(gh) = gh else {
                let _ = this.update(cx, |this, cx| {
                    this.pr_lookup_active = false;
                    cx.notify();
                });
                return;
            };
            for commit in commits {
                let (gh, repo, c) = (gh.clone(), repo.clone(), commit.clone());
                let pr = executor.spawn(async move { gh.find_pr(&repo, &c) }).await;
                let alive = this.update(cx, |this, cx| {
                    this.prs.insert(commit, pr);
                    cx.notify();
                });
                if alive.is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    fn toggle_file_list(&mut self, cx: &mut Context<Self>) {
        self.show_file_list = !self.show_file_list;
        crate::menus::refresh(self.show_file_list, cx);
        cx.notify();
    }

    fn is_dismissed(&self, side: usize) -> bool {
        self.dismissed.contains(&(self.file, self.hunk, side))
    }

    fn toggle_dismissed(&mut self, side: usize, cx: &mut Context<Self>) {
        let key = (self.file, self.hunk, side);
        if !self.dismissed.remove(&key) {
            self.dismissed.insert(key);
        }
        cx.notify();
    }

    fn restore_all(&mut self, cx: &mut Context<Self>) {
        let (file, hunk) = (self.file, self.hunk);
        self.dismissed.retain(|&(f, h, _)| (f, h) != (file, hunk));
        cx.notify();
    }

    fn current_hunk(&self) -> &Hunk {
        self.session.files[self.file]
            .conflict
            .hunks()
            .nth(self.hunk)
            .expect("hunk index in range")
    }

    fn resolution(&self) -> &Resolution {
        &self.session.files[self.file].resolutions[self.hunk]
    }

    fn set_resolution(&mut self, r: Resolution, window: &mut Window, cx: &mut Context<Self>) {
        self.session.files[self.file].resolutions[self.hunk] = r;
        self.scroll_preview_to_hunk();
        self.sync_editor(window, cx);
        cx.notify();
    }

    fn select(&mut self, file: usize, hunk: usize, window: &mut Window, cx: &mut Context<Self>) {
        if file != self.file {
            self.stop_editing(window, cx);
        }
        self.file = file;
        self.hunk = hunk;
        self.scroll_preview_to_hunk();
        self.move_editor_cursor_to_hunk(window, cx);
        cx.notify();
    }

    /// First line of the current hunk in the rendered result.
    fn hunk_line(&self) -> Option<usize> {
        self.session.files[self.file]
            .render()
            .lines
            .iter()
            .position(|l| l.origin.hunk() == Some(self.hunk))
    }

    fn scroll_preview_to_hunk(&self) {
        if let Some(ix) = self.hunk_line() {
            // Keep a little context above the hunk visible.
            self.preview_scroll.scroll_to_item(ix.saturating_sub(3));
        }
    }

    fn step_hunk(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.session.files[self.file].conflict.hunk_count() as isize;
        let next = (self.hunk as isize + delta).clamp(0, n - 1) as usize;
        self.select(self.file, next, window, cx);
    }

    fn step_file(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.session.files.len() as isize;
        let next = (self.file as isize + delta).clamp(0, n - 1) as usize;
        self.select(next, 0, window, cx);
    }

    fn take(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        if side < self.current_hunk().sides.len() {
            self.set_resolution(Resolution::Sides(vec![side]), window, cx);
        }
    }

    /// Adds `side` to the end of the combined result, or removes it if
    /// present. While picking lines, picks or unpicks all of its changes.
    fn toggle_side(&mut self, side: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Resolution::Picks(_) = self.resolution() {
            let hunk = self.current_hunk();
            let changes = picks::side_diffs(hunk)
                .map(|d| d[side].all_changes())
                .unwrap_or_default();
            if let Some(r) = self.resolution().toggle_picks(hunk, side, &changes) {
                self.set_resolution(r, window, cx);
            }
            return;
        }
        let mut ids = match self.resolution() {
            Resolution::Sides(ids) => ids.clone(),
            _ => Vec::new(),
        };
        if let Some(pos) = ids.iter().position(|&i| i == side) {
            ids.remove(pos);
        } else {
            ids.push(side);
        }
        let r = if ids.is_empty() {
            Resolution::Unresolved
        } else {
            Resolution::Sides(ids)
        };
        self.set_resolution(r, window, cx);
    }

    /// Picks or unpicks the change on diff row `row` of `side`. With shift,
    /// every change from the previously clicked row of the same side.
    fn click_row(
        &mut self,
        side: usize,
        row: usize,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let here = (self.file, self.hunk, side);
        let rows = match self.line_anchor {
            Some((f, h, s, a)) if shift && (f, h, s) == here => a.min(row)..a.max(row) + 1,
            _ => row..row + 1,
        };
        self.line_anchor = Some((here.0, here.1, here.2, row));
        let hunk = self.current_hunk();
        let Some(diffs) = picks::side_diffs(hunk) else {
            return;
        };
        let changes: Vec<_> = diffs[side].rows[rows.start..rows.end.min(diffs[side].rows.len())]
            .iter()
            .filter_map(|r| r.change)
            .collect();
        if let Some(r) = self.resolution().toggle_picks(hunk, side, &changes) {
            self.set_resolution(r, window, cx);
        }
    }

    /// Opens the whole result file in an editor, cursor on the current
    /// conflict. Edits flow back into per-conflict state (see `edit.rs`).
    fn start_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file = self.file;
        let text = self.session.files[file].render().text;
        let state = cx.new(|cx| EditorState::new(window, cx).default_value(text));
        let sub = cx.subscribe_in(
            &state,
            window,
            move |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let text = state.read(cx).value().to_string();
                    if let Some(f) = this.session.files.get_mut(file) {
                        if crate::edit::apply_result_edit(f, &text) {
                            cx.notify();
                        }
                    }
                }
            },
        );
        self.editing = Some(Editing {
            file,
            state,
            _sub: sub,
        });
        self.move_editor_cursor_to_hunk(window, cx);
        cx.notify();
    }

    fn toggle_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            self.stop_editing(window, cx);
        } else {
            self.start_editing(window, cx);
        }
    }

    /// After a choice changed outside the editor, show the new result in it.
    fn sync_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.editing.as_ref().filter(|e| e.file == self.file) else {
            return;
        };
        let text = self.session.files[self.file].render().text;
        let state = e.state.clone();
        if state.read(cx).value().as_ref() != text.as_str() {
            state.update(cx, |s, cx| s.set_value(text, window, cx));
            self.move_editor_cursor_to_hunk(window, cx);
        }
    }

    fn move_editor_cursor_to_hunk(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.editing.as_ref().map(|e| e.state.clone()) else {
            return;
        };
        let line = self.hunk_line().unwrap_or(0) as u32;
        state.update(cx, |s, cx| {
            s.set_cursor_position(Position::new(line, 0), window, cx)
        });
    }

    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            self.focus.focus(window, cx);
            cx.notify();
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let file = self.file;
        let path = self.session.files[file].path.clone();
        match self.session.save(file) {
            Ok(()) => {
                let f = &self.session.files[file];
                let left = f.conflict.hunk_count() - f.resolved_count();
                let note = if left == 0 {
                    Notification::success(format!("Saved {path}: fully resolved"))
                } else {
                    Notification::warning(format!(
                        "Saved {path} with {left} conflict(s) still marked"
                    ))
                };
                window.push_notification(note, cx);
                self.all_resolved
                    .store(self.session.all_saved_resolved(), Ordering::SeqCst);
                if left == 0 {
                    // Move on to the next file that still needs work.
                    if let Some(next) = self.session.files.iter().position(|f| !f.saved_resolved) {
                        self.select(next, 0, window, cx);
                    }
                }
            }
            Err(e) => window.push_notification(Notification::error(format!("{e:#}")), cx),
        }
        cx.notify();
    }
}

fn side_color(side: usize, cx: &App) -> Hsla {
    let t = cx.theme();
    let palette = [t.blue, t.green, t.magenta, t.yellow, t.cyan, t.red];
    palette[side % palette.len()]
}

/// A coloured dot and number per side.
fn side_dots(sides: &[usize], cx: &App) -> gpui_kit::Div {
    h_flex().gap_1().children(sides.iter().map(|&k| {
        h_flex()
            .gap_0p5()
            .text_xs()
            .child(div().size(px(8.)).rounded_full().bg(side_color(k, cx)))
            .child((k + 1).to_string())
    }))
}

/// Sides with picked lines, in the order first picked.
fn picked_sides(picks: &[Pick]) -> Vec<usize> {
    let mut sides = Vec::new();
    for p in picks {
        if !sides.contains(&p.side) {
            sides.push(p.side);
        }
    }
    sides
}

fn mono_lines(text: &str) -> Vec<String> {
    text.split_inclusive('\n')
        .map(|l| l.strip_suffix('\n').unwrap_or(l).replace('\t', "    "))
        .collect()
}

/// One line of code. Long lines soft-wrap (mid-token if they must) instead
/// of spilling out of their pane, so the parent must bound the width.
fn line_row(text: impl Into<SharedString>) -> gpui_kit::Div {
    div().min_h(px(18.)).min_w_0().child(text.into())
}

/// A line of code with `ranges` (byte offsets) highlighted in `color`.
fn highlighted_row(text: String, ranges: Vec<Range<usize>>, color: Hsla) -> gpui_kit::Div {
    let style = HighlightStyle {
        background_color: Some(color),
        ..Default::default()
    };
    div()
        .min_h(px(18.))
        .min_w_0()
        .child(StyledText::new(text).with_highlights(ranges.into_iter().map(|r| (r, style))))
}

impl AppView {
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let root = self.session.repo.root.display().to_string();
        let total: usize = self
            .session
            .files
            .iter()
            .map(|f| f.conflict.hunk_count())
            .sum();
        let resolved: usize = self.session.files.iter().map(|f| f.resolved_count()).sum();
        h_flex()
            .px_3()
            .py_2()
            .gap_3()
            .border_b_1()
            .border_color(t.border)
            .child(
                Button::new("toggle-files")
                    .ghost()
                    .small()
                    .icon(if self.show_file_list {
                        IconName::PanelLeftClose
                    } else {
                        IconName::PanelLeftOpen
                    })
                    .tooltip(if self.show_file_list {
                        "Hide file list (⌘B)"
                    } else {
                        "Show file list (⌘B)"
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_file_list(cx))),
            )
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .child("manydiff"),
            )
            .child(div().text_color(t.muted_foreground).child(root))
            // With the list hidden, keep the current file visible here.
            .when(!self.show_file_list, |d| {
                let f = &self.session.files[self.file];
                d.child(div().child(f.path.clone())).child(
                    div().text_color(t.muted_foreground).child(format!(
                        "file {} of {}",
                        self.file + 1,
                        self.session.files.len()
                    )),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .text_color(t.muted_foreground)
                    .child(format!("{resolved}/{total} conflicts resolved")),
            )
            .child(
                Button::new("save")
                    .primary()
                    .small()
                    .icon(IconName::Check)
                    .label("Save file (⌘S)")
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.save(window, cx)),
                    ),
            )
    }

    fn render_file_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let groups: Vec<_> = (0..self.session.files.len())
            .map(|ix| self.render_file_group(ix, cx).into_any_element())
            .collect();
        let t = cx.theme();
        v_flex()
            .size_full()
            .bg(t.sidebar)
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child("CONFLICTED FILES"),
            )
            .child(
                v_flex()
                    .id("files")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .children(groups),
            )
    }

    /// A file row; the current file also lists its conflicts underneath.
    fn render_file_group(&self, ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.session.files[ix];
        let selected = ix == self.file;
        let done = f.resolved_count() == f.conflict.hunk_count();
        let conflicts = if selected {
            Some(self.render_conflict_rows(cx).into_any_element())
        } else {
            None
        };
        let t = cx.theme();
        v_flex()
            .flex_none()
            .child(
                v_flex()
                    .id(("file", ix))
                    .px_3()
                    .py_1p5()
                    .gap_0p5()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(t.list_hover))
                    .hover(|d| d.bg(t.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.select(ix, 0, window, cx)
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Icon::new(if selected {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .xsmall()
                                .text_color(t.muted_foreground),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .when(selected, |d| {
                                        d.font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    })
                                    .child(f.path.clone()),
                            )
                            .when(f.saved_resolved, |d| {
                                d.child(Tag::success().small().child("saved"))
                            })
                            .child(
                                if done { Tag::success() } else { Tag::warning() }
                                    .small()
                                    .child(format!(
                                        "{}/{}",
                                        f.resolved_count(),
                                        f.conflict.hunk_count()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .pl_5()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(f.description.clone()),
                    ),
            )
            .children(conflicts)
    }

    /// One row per conflict of the current file: status, lines, a hint.
    fn render_conflict_rows(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.session.files[self.file];
        let rendered = f.render();
        let mut rows = Vec::new();
        for hunk in f.conflict.hunks() {
            let h = hunk.index;
            let lines: Vec<usize> = rendered
                .lines
                .iter()
                .enumerate()
                .filter(|(_, l)| l.origin.hunk() == Some(h))
                .map(|(i, _)| i + 1)
                .collect();
            let range = match (lines.first(), lines.last()) {
                (Some(a), Some(b)) if a == b => format!("L{a}"),
                (Some(a), Some(b)) => format!("L{a}–{b}"),
                _ => "empty".to_string(),
            };
            // Recognisable hint: first non-blank line of the base (or a side).
            let hint = hunk
                .bases
                .iter()
                .chain(hunk.sides.iter())
                .flat_map(|term| term.text.lines())
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("")
                .to_string();
            let current = h == self.hunk;
            let status = self.render_conflict_status(&f.resolutions[h], cx);
            let t = cx.theme();
            rows.push(
                v_flex()
                    .id(("conflict", h))
                    .flex_none()
                    .pl(px(30.))
                    .pr_3()
                    .py_1()
                    .gap_0p5()
                    .cursor_pointer()
                    .border_l_2()
                    .border_color(if current { t.primary } else { t.transparent })
                    .when(current, |d| d.bg(t.list_active))
                    .hover(|d| d.bg(t.list_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let file = this.file;
                        this.select(file, h, window, cx)
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .text_sm()
                            .child(format!("Conflict {}", h + 1))
                            .child(div().text_xs().text_color(t.muted_foreground).child(range))
                            .child(div().flex_1())
                            .child(status),
                    )
                    .when(!hint.is_empty(), |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .font_family(t.mono_font_family.clone())
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(hint),
                        )
                    }),
            );
        }
        v_flex().flex_none().pb_1().children(rows)
    }

    fn render_conflict_status(&self, r: &Resolution, cx: &App) -> gpui_kit::AnyElement {
        let t = cx.theme();
        match r {
            Resolution::Unresolved => Tag::danger().small().child("open").into_any_element(),
            Resolution::Sides(ids) => side_dots(ids, cx).into_any_element(),
            Resolution::Picks(p) => side_dots(&picked_sides(p), cx)
                .child(
                    div()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child("lines"),
                )
                .into_any_element(),
            Resolution::Base(_) => div()
                .text_xs()
                .text_color(t.muted_foreground)
                .child("base")
                .into_any_element(),
            Resolution::Custom(_) => Tag::info().small().child("edited").into_any_element(),
        }
    }

    fn render_hunk_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let f = &self.session.files[self.file];
        let n = f.conflict.hunk_count();
        let resolution = self.resolution();
        let editing_here = self.editing.is_some();
        h_flex()
            .px_3()
            .py_2()
            .gap_2()
            .border_b_1()
            .border_color(t.border)
            .child(
                Button::new("prev-hunk")
                    .ghost()
                    .small()
                    .icon(IconName::ChevronLeft)
                    .disabled(self.hunk == 0)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.step_hunk(-1, window, cx)
                    })),
            )
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(format!("Conflict {} of {n}", self.hunk + 1)),
            )
            .child(
                Button::new("next-hunk")
                    .ghost()
                    .small()
                    .icon(IconName::ChevronRight)
                    .disabled(self.hunk + 1 >= n)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.step_hunk(1, window, cx)
                    })),
            )
            .child(match resolution {
                Resolution::Unresolved => Tag::danger().small().child("unresolved"),
                Resolution::Sides(ids) => Tag::success().small().child(format!(
                    "using side{} {}",
                    if ids.len() > 1 { "s" } else { "" },
                    ids.iter()
                        .map(|i| (i + 1).to_string())
                        .collect::<Vec<_>>()
                        .join(" + ")
                )),
                Resolution::Picks(p) => {
                    let sides = picked_sides(p);
                    Tag::success().small().child(format!(
                        "lines from side{} {}",
                        if sides.len() > 1 { "s" } else { "" },
                        sides
                            .iter()
                            .map(|i| (i + 1).to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                }
                Resolution::Base(_) => Tag::success().small().child("using base"),
                Resolution::Custom(_) => Tag::info().small().child("custom edit"),
            })
            .child(div().flex_1())
            .child(if editing_here {
                Button::new("done-edit")
                    .primary()
                    .small()
                    .label("Done editing (⌘E)")
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.stop_editing(window, cx)
                        }),
                    )
            } else {
                Button::new("edit")
                    .small()
                    .label("Edit result (e)")
                    .tooltip("Edit the whole result file, starting at this conflict")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.start_editing(window, cx)
                    }))
            })
            .child(
                Button::new("reset")
                    .ghost()
                    .small()
                    .label("Reset (u)")
                    .disabled(!resolution.is_resolved())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.set_resolution(Resolution::Unresolved, window, cx)
                    })),
            )
    }

    fn render_side_card(&self, k: usize, cx: &mut Context<Self>) -> gpui_kit::AnyElement {
        let hunk = self.current_hunk();
        let side = &hunk.sides[k];
        let color = side_color(k, cx);
        let resolution = self.resolution();
        // Position of this side in the result when used whole.
        let position = match resolution {
            Resolution::Sides(ids) => ids.iter().position(|&i| i == k),
            _ => None,
        };
        // Lines can be picked when all sides share one base to place them in.
        let pick_base = picks::common_base(hunk);
        let diff = SideDiff::new(picks::side_base(hunk, k), &side.text);
        let picked: HashSet<Pick> = resolution
            .picks(hunk)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.side == k)
            .collect();
        let is_picked = |r: &picks::Row| {
            let add = |s| Pick {
                side: k,
                change: picks::Change::Add(s),
            };
            r.change
                .is_some_and(|change| picked.contains(&Pick { side: k, change }))
                || r.replaced_by.is_some_and(|s| picked.contains(&add(s)))
        };
        let n_changes = diff.all_changes().len();
        let picking = matches!(resolution, Resolution::Picks(_));
        let used = position.is_some() || (picking && !picked.is_empty());
        let commit = side.label.commit_id.clone();
        let expanded = commit.as_ref().is_some_and(|c| self.expanded.contains(c));
        let message = match (&commit, expanded) {
            (Some(c), true) => self.session.cached_message(c),
            _ => None,
        };
        let dismissed = self.is_dismissed(k);
        let pr_link = self.render_pr_link(k, commit.as_deref(), cx);
        let t = cx.theme();
        let mono = t.mono_font_family.clone();

        if dismissed {
            // Collapsed to one quiet line; still identifiable, trivially restored.
            return h_flex()
                .flex_none()
                .px_2()
                .py_1()
                .gap_2()
                .border_1()
                .border_dashed()
                .rounded_md()
                .border_color(t.border)
                .text_sm()
                .text_color(t.muted_foreground)
                .child(div().size(px(8.)).rounded_full().bg(color.opacity(0.5)))
                .child(format!("Side {}", k + 1))
                .when_some(side.label.change_id.clone(), |d, id| {
                    d.child(div().font_family(mono.clone()).child(id))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(side.label.summary.clone()),
                )
                .when_some(position, |d, p| {
                    d.child(Tag::info().small().child(format!("#{} in result", p + 1)))
                })
                .children(pr_link)
                .child(
                    Button::new(("restore", k))
                        .ghost()
                        .xsmall()
                        .label("Restore")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_dismissed(k, cx)
                        })),
                )
                .into_any_element();
        }

        let body = v_flex()
            .p_2()
            .font_family(mono.clone())
            .text_sm()
            .when(side.text.is_empty(), |d| {
                d.child(
                    div()
                        .text_color(t.muted_foreground)
                        .child("(empty: this side deletes these lines)"),
                )
            })
            .children(diff.rows.iter().enumerate().map(|(row, r)| {
                let text = r.text.strip_suffix('\n').unwrap_or(r.text);
                let text = text.replace('\t', "    ");
                let (marker, bg) = match r.kind {
                    RowKind::Same => (" ", None),
                    RowKind::Added => ("+", Some(t.success.opacity(0.15))),
                    RowKind::Removed => ("-", Some(t.danger.opacity(0.12))),
                };
                let deleted = r.kind == RowKind::Removed;
                let clickable = pick_base.is_some() && r.change.is_some();
                let is_picked = is_picked(r);
                h_flex()
                    .id(("side-line", k * 100_000 + row))
                    .items_stretch()
                    .child(
                        div()
                            .w(px(3.))
                            .min_h(px(18.))
                            .flex_none()
                            .mr_1()
                            .when(is_picked, |d| d.bg(color)),
                    )
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .when_some(bg, |d, c| d.bg(c))
                            .when(is_picked, |d| d.bg(color.opacity(0.22)))
                            .when(deleted, |d| d.text_color(t.muted_foreground))
                            // Marker in its own column so wrapped lines stay indented.
                            .child(div().w(px(16.)).flex_none().child(marker))
                            .child(line_row(text).flex_1().when(deleted, |d| d.line_through())),
                    )
                    .when(clickable, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.bg(color.opacity(0.08)))
                            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                                this.click_row(k, row, e.modifiers().shift, window, cx)
                            }))
                    })
                    .into_any_element()
            }));

        v_flex()
            .flex_none()
            .border_1()
            .rounded_md()
            .border_color(if used { color } else { t.border })
            .when(used, |d| d.border_2())
            .child(
                h_flex()
                    .px_2()
                    .py_1p5()
                    .gap_2()
                    .bg(color.opacity(0.10))
                    .child(div().size(px(10.)).rounded_full().bg(color))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(format!("Side {}", k + 1)),
                    )
                    .when_some(side.label.change_id.clone(), |d, id| {
                        d.child(
                            div()
                                .font_family(mono.clone())
                                .text_sm()
                                .text_color(t.muted_foreground)
                                .child(id),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(side.label.summary.clone()),
                    )
                    .when_some(position, |d, p| {
                        d.child(Tag::info().small().child(format!("#{} in result", p + 1)))
                    })
                    .when(picking && used, |d| {
                        d.child(Tag::info().small().child(format!(
                            "{} of {n_changes} change{} picked",
                            picked.len(),
                            if n_changes == 1 { "" } else { "s" }
                        )))
                    })
                    .children(pr_link)
                    .when_some(commit.clone(), |d, c| {
                        d.child(
                            Button::new(("msg", k))
                                .ghost()
                                .xsmall()
                                .icon(if expanded {
                                    IconName::ChevronUp
                                } else {
                                    IconName::ChevronDown
                                })
                                .label("Message")
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if !this.expanded.remove(&c) {
                                        this.session.commit_message(&c);
                                        this.expanded.insert(c.clone());
                                    }
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        Button::new(("dismiss", k))
                            .ghost()
                            .xsmall()
                            .label("Dismiss")
                            .tooltip("Set this side aside for now (doesn't change the result)")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.toggle_dismissed(k, cx)
                            })),
                    )
                    .child(
                        Button::new(("toggle", k))
                            .xsmall()
                            .label(match (picking, used) {
                                (true, true) => "Unpick all",
                                (true, false) => "Pick all",
                                (false, true) => "Remove",
                                (false, false) => "Append",
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.toggle_side(k, window, cx)
                            })),
                    )
                    .child(
                        Button::new(("take", k))
                            .primary()
                            .xsmall()
                            .label(if k < 9 {
                                format!("Take ({})", k + 1)
                            } else {
                                "Take".into()
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.take(k, window, cx)
                            })),
                    ),
            )
            .when_some(message, |d, m| {
                d.child(
                    div()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(t.border)
                        .bg(t.muted)
                        .font_family(mono.clone())
                        .text_sm()
                        .children(mono_lines(&m).into_iter().map(line_row)),
                )
            })
            .child(body)
            .into_any_element()
    }

    /// Link to the side's PR, a pending indicator, or nothing.
    fn render_pr_link(
        &self,
        k: usize,
        commit: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let commit = commit?;
        match self.prs.get(commit) {
            None if self.pr_lookup_active => Some(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("PR…")
                    .into_any_element(),
            ),
            None | Some(None) => None,
            Some(Some(pr)) => {
                let url = pr.url.clone();
                let tag = match pr.state.as_str() {
                    "MERGED" => Tag::info(),
                    "OPEN" => Tag::success(),
                    _ => Tag::secondary(),
                };
                Some(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new(("pr", k))
                                .link()
                                .xsmall()
                                .label(format!("#{}", pr.number))
                                .tooltip(format!("{}\n{}", pr.title, pr.url))
                                .on_click(move |_: &ClickEvent, _, cx: &mut App| cx.open_url(&url)),
                        )
                        .child(tag.small().child(pr.state.to_lowercase()))
                        .into_any_element(),
                )
            }
        }
    }

    fn render_bases(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let hunk = self.current_hunk();
        let t = cx.theme();
        let mono = t.mono_font_family.clone();
        // N-sided conflicts carry N-1 bases, usually identical; show each distinct one once.
        let mut seen = HashSet::new();
        let bases: Vec<(usize, &crate::conflict::Term)> = hunk
            .bases
            .iter()
            .enumerate()
            .filter(|(_, b)| seen.insert((b.label.commit_id.clone(), b.text.clone())))
            .collect();
        v_flex()
            .flex_none()
            .gap_2()
            .children(bases.into_iter().map(|(i, b)| {
                v_flex()
                    .border_1()
                    .border_dashed()
                    .rounded_md()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .px_2()
                            .py_1()
                            .gap_2()
                            .text_color(t.muted_foreground)
                            .child("Base")
                            .child(div().flex_1().child(b.label.display()))
                            .child(
                                Button::new(("base", i))
                                    .xsmall()
                                    .label("Take base")
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.set_resolution(Resolution::Base(i), window, cx)
                                        },
                                    )),
                            ),
                    )
                    .child(
                        v_flex()
                            .p_2()
                            .font_family(mono.clone())
                            .text_sm()
                            .text_color(t.muted_foreground)
                            .children(mono_lines(&b.text).into_iter().map(line_row)),
                    )
            }))
    }

    fn render_hunk_view(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let n_sides = self.current_hunk().sides.len();
        let (gone, active): (Vec<usize>, Vec<usize>) =
            (0..n_sides).partition(|&k| self.is_dismissed(k));
        let cards: Vec<_> = active
            .iter()
            .map(|&k| self.render_side_card(k, cx))
            .collect();
        // Dismissed sides sink to the bottom, collapsed.
        let dismissed_group = (!gone.is_empty()).then(|| {
            let rows: Vec<_> = gone.iter().map(|&k| self.render_side_card(k, cx)).collect();
            v_flex()
                .flex_none()
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!("DISMISSED ({})", gone.len()))
                        .child(
                            Button::new("restore-all")
                                .ghost()
                                .xsmall()
                                .label("Restore all")
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.restore_all(cx)),
                                ),
                        ),
                )
                .children(rows)
        });
        v_flex()
            .size_full()
            .child(self.render_hunk_header(cx))
            .child(
                v_flex()
                    .id("sides")
                    .flex_1()
                    .p_3()
                    .gap_3()
                    .overflow_y_scrollbar()
                    .children(cards)
                    .child(self.render_bases(cx))
                    .children(dismissed_group),
            )
    }

    fn render_preview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.session.files[self.file];
        let rendered = f.render();
        let editing = self
            .editing
            .as_ref()
            .filter(|e| e.file == self.file)
            .map(|e| e.state.clone());
        let t = cx.theme();
        let unresolved = f.conflict.hunk_count() - f.resolved_count();
        let digits = rendered.lines.len().max(1).ilog10() as f32 + 1.;
        let gutter_w = px(9. * digits + 16.);

        let show_changes = self.show_line_changes;
        let rows = rendered.lines.iter().enumerate().flat_map(|(i, line)| {
            let (tint, bar) = match line.origin {
                Origin::Context => (None, None),
                Origin::Edited => (Some(t.info.opacity(0.12)), Some(t.info)),
                Origin::Side { side, .. } => {
                    let c = side_color(side, cx);
                    (Some(c.opacity(0.12)), Some(c))
                }
                Origin::Base { .. } => (Some(t.muted), Some(t.muted_foreground)),
                Origin::Custom { .. } => (Some(t.info.opacity(0.12)), Some(t.info)),
                Origin::Unresolved { .. } => (Some(t.danger.opacity(0.15)), Some(t.danger)),
            };
            let hunk = line.origin.hunk();
            let current = hunk == Some(self.hunk);
            let bar_el = || {
                div()
                    .w(px(if current { 4. } else { 3. }))
                    .min_h(px(18.))
                    .flex_none()
                    .when_some(bar, |d, c| d.bg(if current { c } else { c.opacity(0.6) }))
            };
            let text = line.text.replace('\t', "    ");
            // For an edit of a base line: the old line, and what changed.
            let edit = line
                .replaces
                .as_ref()
                .filter(|_| show_changes)
                .map(|b| b.replace('\t', "    "))
                .filter(|old| *old != text)
                .map(|old| {
                    let (removed, inserted) = crate::inline::changed_ranges(&old, &text);
                    (old, removed, inserted)
                });
            let was_row = edit.as_ref().map(|(old, removed, _)| {
                h_flex()
                    .id(("was", i))
                    .items_stretch()
                    .min_h(px(18.))
                    .bg(t.danger.opacity(0.06))
                    .text_color(t.muted_foreground)
                    .child(div().w(gutter_w).flex_none().pr_2().text_right().child("−"))
                    .child(bar_el())
                    .child(
                        highlighted_row(old.clone(), removed.clone(), t.danger.opacity(0.3))
                            .flex_1()
                            .pl_2(),
                    )
                    .into_any_element()
            });
            let text_el = match edit {
                Some((_, _, inserted)) => {
                    highlighted_row(text, inserted, t.success.opacity(0.35)).into_any_element()
                }
                None => line_row(text).into_any_element(),
            };
            let row = h_flex()
                .id(("line", i))
                .items_stretch()
                .min_h(px(18.))
                .when_some(tint, |d, c| d.bg(c))
                .when_some(hunk, |d, h| {
                    d.cursor_pointer().on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            let file = this.file;
                            this.select(file, h, window, cx)
                        },
                    ))
                })
                .child(
                    div()
                        .w(gutter_w)
                        .flex_none()
                        .pr_2()
                        .text_right()
                        .whitespace_nowrap()
                        .text_color(t.muted_foreground)
                        .child((i + 1).to_string()),
                )
                .child(bar_el())
                .child(div().flex_1().min_w_0().pl_2().child(text_el))
                .into_any_element();
            was_row.into_iter().chain([row])
        });

        v_flex()
            .size_full()
            .child(
                h_flex()
                    .px_3()
                    .py_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Result"),
                    )
                    .child(div().text_color(t.muted_foreground).child(f.path.clone()))
                    .when(editing.is_some(), |d| {
                        d.child(Tag::info().small().child("editing"))
                    })
                    .child(div().flex_1())
                    .when(editing.is_none(), |d| {
                        d.child(
                            Button::new("toggle-line-changes")
                                .ghost()
                                .xsmall()
                                .label("Show edits")
                                .selected(self.show_line_changes)
                                .toggled(self.show_line_changes)
                                .tooltip(
                                    "Highlight what changed within lines that edit a base line",
                                )
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.show_line_changes = !this.show_line_changes;
                                    cx.notify();
                                })),
                        )
                    })
                    .child(if unresolved == 0 {
                        Tag::success().small().child("no conflicts left")
                    } else {
                        Tag::danger()
                            .small()
                            .child(format!("{unresolved} unresolved"))
                    }),
            )
            .child(match editing {
                Some(state) => div()
                    .flex_1()
                    .overflow_hidden()
                    .child(Editor::new(&state).h_full().bordered(false))
                    .into_any_element(),
                None => div()
                    .id("preview")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.preview_scroll)
                    .font_family(t.mono_font_family.clone())
                    .text_sm()
                    .py_1()
                    .children(rows)
                    .into_any_element(),
            })
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        h_flex()
            .px_3()
            .py_1()
            .gap_4()
            .text_xs()
            .text_color(t.muted_foreground)
            .border_t_1()
            .border_color(t.border)
            .child("j/k conflict")
            .child("J/K file")
            .child("b file list")
            .child("1–9 take side")
            .child("e edit result")
            .child("u reset")
            .child("⌘S save")
            .child("⌘Q quit")
    }
}

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        v_flex()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &NextHunk, w, cx| this.step_hunk(1, w, cx)))
            .on_action(cx.listener(|this, _: &PrevHunk, w, cx| this.step_hunk(-1, w, cx)))
            .on_action(cx.listener(|this, _: &NextFile, w, cx| this.step_file(1, w, cx)))
            .on_action(cx.listener(|this, _: &PrevFile, w, cx| this.step_file(-1, w, cx)))
            .on_action(cx.listener(|this, _: &SaveFile, w, cx| this.save(w, cx)))
            .on_action(cx.listener(|this, _: &ToggleFileList, _, cx| this.toggle_file_list(cx)))
            .on_action(cx.listener(|this, _: &EditResult, w, cx| this.toggle_editing(w, cx)))
            .on_action(cx.listener(|this, _: &ResetHunk, w, cx| {
                this.set_resolution(Resolution::Unresolved, w, cx)
            }))
            .on_action(cx.listener(|this, _: &Take1, w, cx| this.take(0, w, cx)))
            .on_action(cx.listener(|this, _: &Take2, w, cx| this.take(1, w, cx)))
            .on_action(cx.listener(|this, _: &Take3, w, cx| this.take(2, w, cx)))
            .on_action(cx.listener(|this, _: &Take4, w, cx| this.take(3, w, cx)))
            .on_action(cx.listener(|this, _: &Take5, w, cx| this.take(4, w, cx)))
            .on_action(cx.listener(|this, _: &Take6, w, cx| this.take(5, w, cx)))
            .on_action(cx.listener(|this, _: &Take7, w, cx| this.take(6, w, cx)))
            .on_action(cx.listener(|this, _: &Take8, w, cx| this.take(7, w, cx)))
            .on_action(cx.listener(|this, _: &Take9, w, cx| this.take(8, w, cx)))
            .child(self.render_toolbar(cx))
            .child(
                div().flex_1().overflow_hidden().child(
                    h_resizable("main")
                        .child(
                            resizable_panel()
                                .size(px(260.))
                                .visible(self.show_file_list)
                                .child(self.render_file_list(cx)),
                        )
                        .child(resizable_panel().child(self.render_hunk_view(cx)))
                        .child(
                            resizable_panel()
                                .size(px(560.))
                                .child(self.render_preview(cx)),
                        ),
                ),
            )
            .child(self.render_status_bar(cx))
    }
}
