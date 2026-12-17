use super::byte_at;
use crate::{i18n::tr, icons::ph, theme::Theme, widgets as w};
use egui::text::{ByteIndex, CCursor, CCursorRange, LayoutJob};
use egui::{Context, Event, Id, Key, Modifiers, Rect, TextEdit, Ui};
use std::ops::Range;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LineComment {
    Add,
    Remove,
}

#[derive(Default, Debug, Eq, PartialEq)]
enum CommentChord {
    #[default]
    Idle,
    Held,
    Ready,
}

fn ctrl(m: Modifiers) -> bool {
    m.ctrl && !m.alt && !m.shift && !m.mac_cmd
}

impl CommentChord {
    fn keys(&mut self, events: &mut Vec<Event>, mut modifiers: Modifiers) -> Option<LineComment> {
        let mut action = None;
        events.retain(|event| {
            match event {
                Event::ModifiersChanged(next) => modifiers = *next,
                Event::Key {
                    key: Key::K,
                    pressed: true,
                    repeat,
                    modifiers,
                    ..
                } if ctrl(*modifiers) => {
                    if !repeat {
                        *self = Self::Held;
                    }
                    return false;
                }
                Event::Key {
                    key: Key::K,
                    pressed: false,
                    ..
                } if *self == Self::Held => {
                    *self = Self::Ready;
                    return false;
                }
                Event::Key {
                    key: Key::C | Key::U,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if *self == Self::Ready && ctrl(*modifiers) => {
                    let Event::Key { key, .. } = event else { unreachable!() };
                    action = Some(if *key == Key::C {
                        LineComment::Add
                    } else {
                        LineComment::Remove
                    });
                    *self = Self::Idle;
                    return false;
                }
                // egui-winit emits Copy in place of the Ctrl+C key press.
                Event::Copy if *self == Self::Ready && ctrl(modifiers) => {
                    action = Some(LineComment::Add);
                    *self = Self::Idle;
                    return false;
                }
                Event::Key {
                    key: Key::ControlLeft | Key::ControlRight,
                    ..
                } => {}
                Event::Key { pressed: true, .. }
                | Event::Copy
                | Event::Cut
                | Event::Paste(_)
                | Event::Text(_)
                | Event::PointerButton { pressed: true, .. }
                | Event::WindowFocused(false) => *self = Self::Idle,
                _ => {}
            }
            true
        });
        action
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Options {
    case: bool,
    word: bool,
    regex: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum SearchError {
    Pattern,
    Limit,
}

// The ECMAScript engine is already used by the scripting host. The function is
// constant: the script, the pattern and the replacement are passed as values.
const MATCHES: &str = r#"
(text, query, matchCase, wholeWord, regex, replacement) => {
    let pattern;
    try {
        const source = regex ? query : query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
        pattern = new RegExp(source, matchCase ? 'gmu' : 'gimu');
    } catch (error) {
        if (error instanceof SyntaxError) return 'null';
        throw error;
    }
    const word = /[\p{L}\p{M}\p{N}_$]/u;
    const before = index => {
        let start = index - 1;
        const unit = text.charCodeAt(start);
        if (unit >= 0xDC00 && unit <= 0xDFFF) start--;
        return text.slice(Math.max(0, start), index);
    };
    const after = index => {
        const point = text.codePointAt(index);
        return point === undefined ? '' : String.fromCodePoint(point);
    };
    const matches = [];
    for (const match of text.matchAll(pattern)) {
        const start = match.index;
        const end = start + match[0].length;
        if (wholeWord && (word.test(before(start)) || word.test(after(end)))) continue;
        const value = replacement === undefined ? '' : !regex ? replacement :
            replacement.replace(/\\[nrt\\]|\$([$&]|\d{1,2}|<[^>]+>)/g, (token, ref) => {
                if (token[0] === '\\') return ({n: '\n', r: '\r', t: '\t', '\\': '\\'})[token[1]];
                if (ref === '$') return '$';
                if (ref === '&') return match[0];
                if (ref[0] === '<') return match.groups ? match.groups[ref.slice(1, -1)] ?? '' : token;
                if (+ref < match.length) return match[+ref] ?? '';
                if (ref.length === 2 && +ref[0] < match.length) return (match[+ref[0]] ?? '') + ref[1];
                return token;
            });
        matches.push([start, end, value]);
    }
    return JSON.stringify(matches);
}
"#;

#[derive(Debug)]
struct Hit {
    bytes: Range<usize>,
    chars: Range<usize>,
}

fn matches(
    text: &str,
    query: &str,
    options: Options,
    replacement: Option<&str>,
) -> Result<Vec<(Hit, String)>, SearchError> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let runtime = rquickjs::Runtime::new().map_err(|_| SearchError::Limit)?;
    runtime.set_memory_limit(64 * 1024 * 1024);
    let deadline = Instant::now() + Duration::from_millis(100);
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let context = rquickjs::Context::full(&runtime).map_err(|_| SearchError::Limit)?;
    let result: String = context
        .with(|ctx| {
            let find: rquickjs::Function = ctx.eval(MATCHES)?;
            find.call((text, query, options.case, options.word, options.regex, replacement))
        })
        .map_err(|_| SearchError::Limit)?;
    let offsets: Option<Vec<(usize, usize, String)>> = serde_json::from_str(&result).map_err(|_| SearchError::Limit)?;
    // JS counts UTF-16 code units, egui counts Unicode scalar values, and
    // String edits use byte offsets. The matches and all offsets are ordered.
    let mut positions = text
        .char_indices()
        .chain(std::iter::once((text.len(), '\0')))
        .enumerate();
    let mut next = positions.next().unwrap();
    let mut utf16 = 0;
    let mut at = |target| {
        while utf16 < target {
            utf16 += next.1.1.len_utf16();
            next = positions.next().unwrap();
        }
        (next.0, next.1.0)
    };
    Ok(offsets
        .ok_or(SearchError::Pattern)?
        .into_iter()
        .map(|(start, end, value)| {
            let (a, bs) = at(start);
            let (b, be) = at(end);
            (
                Hit {
                    bytes: bs..be,
                    chars: a..b,
                },
                value,
            )
        })
        .collect())
}

fn choose(hits: &[Hit], cursor: CCursorRange, backward: bool, include: bool) -> Option<usize> {
    if hits.is_empty() {
        return None;
    }
    let (a, b) = cursor_indices(cursor);
    let exact = hits.binary_search_by_key(&(a.min(b), a.max(b)), |h| (h.chars.start, h.chars.end));
    let n = hits.len();
    Some(match exact {
        Ok(i) if include => i,
        Ok(i) if backward => (i + n - 1) % n,
        Ok(i) => (i + 1) % n,
        Err(_) if backward => hits.iter().rposition(|h| h.chars.end <= a.min(b)).unwrap_or(n - 1),
        Err(_) => hits
            .iter()
            .position(|h| h.chars.start >= a.min(b) || (include && h.chars.end > a.min(b)))
            .unwrap_or(0),
    })
}

fn cursor_indices(cursor: CCursorRange) -> (usize, usize) {
    (cursor.primary.index.0, cursor.secondary.index.0)
}

fn cursor_range(primary: usize, secondary: usize) -> CCursorRange {
    CCursorRange {
        primary: CCursor::new(primary),
        secondary: CCursor::new(secondary),
        h_pos: None,
    }
}

pub(super) fn set_cursor(ctx: &Context, id: Id, range: CCursorRange) {
    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(range));
    state.store(ctx, id);
}

fn code_cursor(ctx: &Context, id: Id, text: &str) -> CCursorRange {
    TextEdit::load_state(ctx, id)
        .and_then(|state| state.cursor.char_range())
        .unwrap_or_else(|| CCursorRange::one(CCursor::new(text.chars().count())))
}

fn store_edit(ctx: &Context, id: Id, text: &mut String, replacement: String, cursor: CCursorRange) {
    let mut state = TextEdit::load_state(ctx, id).unwrap_or_default();
    if *text != replacement {
        let before = code_cursor(ctx, id, text);
        let mut undo = state.undoer();
        undo.add_undo(&(before, std::mem::replace(text, replacement)));
        undo.add_undo(&(cursor, text.clone()));
        state.set_undoer(undo);
    }
    state.cursor.set_char_range(Some(cursor));
    state.store(ctx, id);
}

fn word_at(text: &str, cursor: CCursorRange) -> Option<&str> {
    let (a, b) = cursor_indices(cursor);
    let start = byte_at(text, a.min(b));
    let end = byte_at(text, a.max(b));
    if start != end {
        let selection = &text[start..end];
        return (!selection.contains('\n')).then_some(selection);
    }
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let left = text[..start].trim_end_matches(word).len();
    let right = text[start..].len() - text[start..].trim_start_matches(word).len();
    (left < start + right).then_some(&text[left..start + right])
}

fn line_offset(text: &str, query: &str) -> Option<usize> {
    let line: usize = query.trim().parse().ok()?;
    let mut lines = text.split('\n');
    let offset = (&mut lines)
        .take(line.checked_sub(1)?)
        .map(|s| s.chars().count() + 1)
        .sum();
    (lines.next().is_some()).then_some(offset)
}

fn line_comments(text: &str, cursor: CCursorRange, prefix: &str, action: LineComment) -> (String, CCursorRange) {
    let (a, b) = cursor_indices(cursor);
    let start = byte_at(text, a.min(b));
    let end = byte_at(text, a.max(b));
    let last = if start < end && text.as_bytes()[end - 1] == b'\n' {
        end - 1
    } else {
        end
    };
    let first = text[..start].rfind('\n').map_or(0, |i| i + 1);
    let end_line = text[last..].find('\n').map_or(text.len(), |i| last + i);
    let block = &text[first..end_line];
    let multiple = block.contains('\n');
    let indent = block
        .split('\n')
        .filter(|s| !s.trim().is_empty())
        .map(|s| s[..s.len() - s.trim_start().len()].chars().count())
        .min()
        .unwrap_or(0);
    let insert = format!("{prefix} ");
    let mut changes = Vec::new();
    let mut offset = first;
    let mut ci = text[..first].chars().count();
    for line in block.split('\n') {
        let contents = line.strip_suffix('\r').unwrap_or(line);
        let body = contents.trim_start();
        let leading = contents.len() - body.len();
        match action {
            LineComment::Add if !multiple || !body.is_empty() => {
                let col = if body.is_empty() {
                    leading
                } else {
                    byte_at(line, indent)
                };
                changes.push((offset + col, ci + line[..col].chars().count(), 0, insert.as_str()));
            }
            LineComment::Remove => {
                if let Some(after) = body.strip_prefix(prefix) {
                    let len = prefix.len() + usize::from(after.starts_with(' '));
                    changes.push((offset + leading, ci + line[..leading].chars().count(), len, ""));
                }
            }
            _ => {}
        }
        offset += line.len() + 1;
        ci += line.chars().count() + 1;
    }
    let map = |at: usize| {
        let mut moved = at;
        for &(_, col, removed, added) in &changes {
            // Keep a selected line's opening boundary at its beginning,
            // including the start of the first untouched line.
            if at < col || (a != b && at == col && at == a.min(b)) {
                break;
            }
            moved = moved + added.len() - removed.min(at - col);
        }
        moved
    };
    let mut result = text.to_owned();
    for &(byte, _, removed, added) in changes.iter().rev() {
        result.replace_range(byte..byte + removed, added);
    }
    (result, cursor_range(map(a), map(b)))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Find,
    Replace,
    Go,
}

#[derive(Default)]
pub(super) struct Essentials {
    owner: Option<Id>,
    panel: Option<Panel>,
    query: String,
    replacement: String,
    options: Options,
    line: String,
    invalid_line: bool,
    chord: CommentChord,
    chord_modifiers: Modifiers,
    search: Option<Search>,
    buttons: Vec<Id>,
    focus: Option<Id>,
    restore_code_focus: bool,
    reveal: Option<usize>,
}

struct Search {
    text: String,
    query: String,
    options: Options,
    hits: Vec<Hit>,
    error: Option<SearchError>,
}

fn find_id(code: Id) -> Id {
    code.with("find")
}
fn replace_id(code: Id) -> Id {
    code.with("replace")
}
fn line_id(code: Id) -> Id {
    code.with("go-to-line")
}

fn focus_field(ctx: &Context, id: Id, value: &str) {
    ctx.memory_mut(|m| m.request_focus(id));
    set_cursor(ctx, id, cursor_range(value.chars().count(), 0));
}

fn take_key(ui: &Ui, key: Key, test: impl Fn(Modifiers) -> bool) -> bool {
    ui.input_mut(|input| {
        let n = input.events.len();
        input.events.retain(|e| {
            !matches!(
                e, Event::Key { key: k, pressed: true, modifiers, .. } if *k == key && test(*modifiers)
            )
        });
        input.events.len() != n
    })
}

impl Essentials {
    pub(super) fn reset(&mut self, owner: Option<Id>) {
        if self.owner != owner {
            self.owner = owner;
            self.panel = None;
            self.chord = CommentChord::Idle;
            self.chord_modifiers = Modifiers::NONE;
            self.search = None;
            self.buttons.clear();
            self.focus = None;
            self.restore_code_focus = false;
            self.reveal = None;
        }
    }

    fn has_focus(&self, ctx: &Context, code: Id, previous: bool) -> bool {
        ctx.memory(|m| {
            let has = |id| {
                if previous {
                    m.had_focus_last_frame(id)
                } else {
                    m.has_focus(id)
                }
            };
            has(code)
                || self.buttons.iter().any(|id| has(*id))
                || match self.panel {
                    Some(Panel::Find) => has(find_id(code)),
                    Some(Panel::Replace) => has(find_id(code)) || has(replace_id(code)),
                    Some(Panel::Go) => has(line_id(code)),
                    None => false,
                }
        })
    }

    pub(super) fn handles_escape(&self, ctx: &Context, code: Id) -> bool {
        self.owner == Some(code)
            && self.panel.is_some()
            && (self.has_focus(ctx, code, false) || self.has_focus(ctx, code, true))
    }

    fn close(&mut self, ctx: &Context, code: Id) {
        self.panel = None;
        self.search = None;
        self.buttons.clear();
        self.focus = None;
        self.restore_code_focus = true;
        ctx.memory_mut(|m| m.request_focus(code));
    }

    fn refresh(&mut self, text: &str) -> bool {
        if self
            .search
            .as_ref()
            .is_some_and(|s| s.query == self.query && s.options == self.options && s.text == text)
        {
            return false;
        }
        let (hits, error) = match matches(text, &self.query, self.options, None) {
            Ok(hits) => (hits.into_iter().map(|(hit, _)| hit).collect(), None),
            Err(error) => (Vec::new(), Some(error)),
        };
        self.search = Some(Search {
            text: text.into(),
            query: self.query.clone(),
            options: self.options,
            hits,
            error,
        });
        true
    }

    fn hits(&self) -> &[Hit] {
        self.search.as_ref().map_or(&[], |s| s.hits.as_slice())
    }

    fn select(&mut self, ctx: &Context, id: Id, text: &str, backward: bool, include: bool) {
        let cursor = code_cursor(ctx, id, text);
        if let Some(i) = choose(self.hits(), cursor, backward, include) {
            let r = self.hits()[i].chars.clone();
            set_cursor(ctx, id, cursor_range(r.end, r.start));
            self.reveal = Some(r.start);
        }
    }

    fn replace(&mut self, ctx: &Context, id: Id, text: &mut String, all: bool) {
        let cursor = code_cursor(ctx, id, text);
        let Ok(found) = matches(text, &self.query, self.options, Some(&self.replacement)) else {
            // Search itself may fit the budget while expanding replacements exceeds it.
            if let Some(s) = &mut self.search {
                s.error = Some(SearchError::Limit);
            }
            return;
        };
        if found.is_empty() {
            return;
        }
        if let Some(s) = &mut self.search {
            s.error = None;
        }
        let (a, b) = cursor_indices(cursor);
        if all {
            let mut result = String::new();
            let mut last = 0;
            let mut mapped = [a, b];
            for (hit, value) in found {
                result.push_str(&text[last..hit.bytes.start]);
                result.push_str(&value);
                last = hit.bytes.end;
                let len = value.chars().count();
                for (i, original) in [a, b].into_iter().enumerate() {
                    if original > hit.chars.start {
                        let removed = hit.chars.len().min(original - hit.chars.start);
                        mapped[i] -= removed;
                        mapped[i] += if original >= hit.chars.end {
                            len
                        } else {
                            removed.min(len)
                        };
                    }
                }
            }
            result.push_str(&text[last..]);
            store_edit(ctx, id, text, result, cursor_range(mapped[0], mapped[1]));
            self.refresh(text);
            self.reveal = Some(mapped[0]);
        } else if let Some(i) = choose(self.hits(), cursor, false, true) {
            let Some((hit, value)) = found.get(i) else { return };
            let mut result = text.clone();
            result.replace_range(hit.bytes.clone(), value);
            let end = hit.chars.start + value.chars().count();
            let advance = end + usize::from(hit.chars.is_empty());
            self.refresh(&result);
            let next = self
                .hits()
                .iter()
                .find(|h| h.chars.start >= advance)
                .or_else(|| self.hits().first());
            let range = next.map_or_else(|| cursor_range(end, end), |h| cursor_range(h.chars.end, h.chars.start));
            self.reveal = Some(range.secondary.index.0);
            store_edit(ctx, id, text, result, range);
        }
    }

    pub(super) fn shortcuts(&mut self, ui: &Ui, id: Id, text: &str, readonly: bool) -> Option<LineComment> {
        self.reset(Some(id));
        let prior_modifiers = std::mem::replace(&mut self.chord_modifiers, ui.input(|i| i.modifiers));
        if self.handles_escape(ui.ctx(), id) && take_key(ui, Key::Escape, |m| !m.any()) {
            self.close(ui.ctx(), id);
            self.chord = CommentChord::Idle;
            return None;
        }
        if readonly && self.panel == Some(Panel::Replace) {
            let replace_focused = ui.memory(|m| m.has_focus(replace_id(id)));
            self.panel = Some(Panel::Find);
            if replace_focused {
                self.focus = Some(find_id(id));
                focus_field(ui.ctx(), find_id(id), &self.query);
            }
        }
        if self.has_focus(ui.ctx(), id, false) {
            let from_code = ui.memory(|m| m.has_focus(id));
            let open = if take_key(ui, Key::F, ctrl) {
                Some((
                    if self.panel == Some(Panel::Replace) {
                        Panel::Replace
                    } else {
                        Panel::Find
                    },
                    false,
                ))
            } else if !readonly && take_key(ui, Key::H, ctrl) {
                Some((Panel::Replace, true))
            } else if take_key(ui, Key::G, ctrl) {
                self.panel = Some(Panel::Go);
                self.line.clear();
                self.invalid_line = false;
                self.focus = Some(line_id(id));
                focus_field(ui.ctx(), line_id(id), "");
                self.chord = CommentChord::Idle;
                return None;
            } else {
                None
            };
            if let Some((panel, replacement)) = open {
                if from_code && let Some(seed) = word_at(text, code_cursor(ui.ctx(), id, text)) {
                    self.query = if self.options.regex {
                        seed.chars()
                            .flat_map(|ch| {
                                let escape = ".+*?^${}()|[]\\".contains(ch).then_some('\\');
                                escape.into_iter().chain(std::iter::once(ch))
                            })
                            .collect()
                    } else {
                        seed.into()
                    };
                }
                self.panel = Some(panel);
                self.refresh(text);
                if from_code {
                    self.select(ui.ctx(), id, text, false, true);
                }
                let (field, value) = if replacement {
                    (replace_id(id), &self.replacement)
                } else {
                    (find_id(id), &self.query)
                };
                self.focus = Some(field);
                focus_field(ui.ctx(), field, value);
                self.chord = CommentChord::Idle;
                return None;
            }
        }
        if !readonly && ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| self.chord.keys(&mut i.events, prior_modifiers))
        } else {
            self.chord = CommentChord::Idle;
            None
        }
    }

    pub(super) fn apply_comment(&self, ctx: &Context, id: Id, text: &mut String, prefix: &str, action: LineComment) {
        let (output, range) = line_comments(text, code_cursor(ctx, id, text), prefix, action);
        store_edit(ctx, id, text, output, range);
    }

    pub(super) fn show(&mut self, ui: &mut Ui, t: &Theme, id: Id, rect: Rect, text: &mut String, readonly: bool) {
        let Some(panel) = self.panel else { return };
        let scoped = self.has_focus(ui.ctx(), id, false);
        let field_focused = ui.memory(|m| match panel {
            Panel::Find => m.has_focus(find_id(id)),
            Panel::Replace => m.has_focus(find_id(id)) || m.has_focus(replace_id(id)),
            Panel::Go => m.has_focus(line_id(id)),
        });
        let enter = field_focused && take_key(ui, Key::Enter, |m| !m.any());
        let next = panel != Panel::Go && scoped && (enter || take_key(ui, Key::F3, |m| !m.any()));
        let prev = panel != Panel::Go
            && scoped
            && ((field_focused && take_key(ui, Key::Enter, |m| m.shift_only()))
                || take_key(ui, Key::F3, |m| m.shift_only()));
        if panel != Panel::Go {
            self.refresh(text);
        }
        let width = if panel == Panel::Go { 330.0_f32 } else { 452.0_f32 }.min((rect.width() - 12.0).max(0.0));
        let pos = egui::pos2(
            if panel == Panel::Go {
                rect.center().x - width / 2.0
            } else {
                rect.right() - width - 6.0
            },
            rect.top() + 4.0,
        );
        let mut edited = false;
        self.buttons.clear();
        let popup = egui::Area::new(id.with("editing-tools"))
            .fixed_pos(pos)
            .default_size(egui::vec2(width, 104.0))
            .fade_in(false)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                if !ui.is_sizing_pass()
                    && let Some(field) = self.focus.take()
                {
                    let value = if field == line_id(id) {
                        &self.line
                    } else if field == replace_id(id) {
                        &self.replacement
                    } else {
                        &self.query
                    };
                    focus_field(ui.ctx(), field, value);
                }
                let frame = egui::Frame::popup(ui.style());
                let margins = frame.total_margin().sum().x;
                frame.show(ui, |ui| {
                    ui.set_width((width - margins).max(0.0));
                    if panel == Panel::Go {
                        self.show_line(ui, t, id, text, enter);
                    } else {
                        edited = self.show_find(ui, t, id, text, readonly, panel, next, prev);
                    }
                });
            });
        if self.panel == Some(Panel::Go)
            && ui.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !popup.response.rect.contains(p))
            })
        {
            // Let the clicked widget take focus.
            self.panel = None;
            self.buttons.clear();
        }
        if edited || self.reveal.is_some() {
            ui.ctx().request_repaint();
        }
    }

    fn show_line(&mut self, ui: &mut Ui, t: &Theme, id: Id, text: &str, enter: bool) {
        let (go, close) = ui
            .horizontal(|ui| {
                let field = ui.add(
                    w::field(&mut self.line)
                        .id(line_id(id))
                        .hint_text(tr("Go to line"))
                        .desired_width(140.0),
                );
                if field.changed() {
                    self.invalid_line = false;
                }
                let go = self.button(w::secondary(ui, tr("Go")));
                let close = self.button(w::tool_button(ui, t, ph::X, tr("Close"), false, 28.0));
                (go, close)
            })
            .inner;
        if close {
            self.close(ui.ctx(), id);
        } else if go || enter {
            if let Some(index) = line_offset(text, &self.line) {
                set_cursor(ui.ctx(), id, cursor_range(index, index));
                self.reveal = Some(index);
                self.close(ui.ctx(), id);
            } else {
                self.invalid_line = true;
                focus_field(ui.ctx(), line_id(id), &self.line);
            }
        }
        if self.invalid_line {
            ui.colored_label(t.warn, tr("Line out of range"));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn show_find(
        &mut self,
        ui: &mut Ui,
        t: &Theme,
        id: Id,
        text: &mut String,
        readonly: bool,
        panel: Panel,
        mut next: bool,
        mut prev: bool,
    ) -> bool {
        let mut close = false;
        let mut toggle = false;
        ui.horizontal(|ui| {
            if !readonly {
                let icon = if panel == Panel::Replace {
                    ph::CARET_DOWN
                } else {
                    ph::CARET_RIGHT
                };
                toggle = self.button(w::tool_button(
                    ui,
                    t,
                    icon,
                    tr("Replace"),
                    panel == Panel::Replace,
                    26.0,
                ));
            }
            ui.add(
                w::field(&mut self.query)
                    .id(find_id(id))
                    .hint_text(tr("Find"))
                    .desired_width(140.0),
            );
            for (flag, glyph, hint) in [
                (&mut self.options.case, "Aa", tr("Match case")),
                (&mut self.options.word, "ab", tr("Whole word")),
                (&mut self.options.regex, ".*", tr("Regular expression")),
            ] {
                let response = w::tool_button(ui, t, glyph, hint, *flag, 24.0);
                self.buttons.push(response.id);
                if response.clicked() {
                    *flag = !*flag;
                }
            }
            prev |= self.button(w::tool_button(ui, t, ph::ARROW_UP, tr("Previous match"), false, 26.0));
            next |= self.button(w::tool_button(ui, t, ph::ARROW_DOWN, tr("Next match"), false, 26.0));
            close = self.button(w::tool_button(ui, t, ph::X, tr("Close"), false, 26.0));
        });
        if close {
            self.close(ui.ctx(), id);
            return false;
        }
        if toggle {
            if panel == Panel::Replace {
                self.panel = Some(Panel::Find);
                focus_field(ui.ctx(), find_id(id), &self.query);
            } else {
                self.panel = Some(Panel::Replace);
                focus_field(ui.ctx(), replace_id(id), &self.replacement);
            }
        }
        if self.refresh(text) {
            self.select(ui.ctx(), id, text, false, true);
        }
        if next || prev {
            self.select(ui.ctx(), id, text, prev, false);
        }
        let mut edited = false;
        if self.panel == Some(Panel::Replace) && !readonly {
            let (replace, all) = ui
                .horizontal(|ui| {
                    ui.add(
                        w::field(&mut self.replacement)
                            .id(replace_id(id))
                            .hint_text(tr("Replace"))
                            .desired_width(166.0),
                    );
                    let enabled = !self.hits().is_empty();
                    let replace = self.button(w::button(ui, w::Kind::Secondary, enabled, None, tr("Replace")));
                    let all = self.button(w::button(ui, w::Kind::Secondary, enabled, None, tr("Replace all")));
                    (replace, all)
                })
                .inner;
            if replace || all {
                self.replace(ui.ctx(), id, text, all);
                edited = true;
            }
        }
        if let Some(s) = &self.search {
            if let Some(error) = &s.error {
                ui.colored_label(
                    t.warn,
                    match error {
                        SearchError::Pattern => tr("Invalid regular expression"),
                        SearchError::Limit => tr("Search limit reached"),
                    },
                );
            } else if !self.query.is_empty() {
                if s.hits.is_empty() {
                    ui.label(tr("No matches"));
                } else {
                    let (a, b) = cursor_indices(code_cursor(ui.ctx(), id, text));
                    let current = s
                        .hits
                        .binary_search_by_key(&(a.min(b), a.max(b)), |h| (h.chars.start, h.chars.end));
                    let selected = current.map_or(0, |i| i + 1);
                    ui.label(format!("{selected} / {}", s.hits.len()));
                }
            }
        }
        edited
    }

    fn button(&mut self, response: egui::Response) -> bool {
        self.buttons.push(response.id);
        response.clicked()
    }

    pub(super) fn highlight(&self, job: &mut LayoutJob, t: &Theme, ctx: &Context, id: Id) {
        let Some(search) = &self.search else { return };
        if self.panel == Some(Panel::Go) || search.hits.is_empty() || search.text != job.text {
            return;
        }
        let (a, b) = cursor_indices(code_cursor(ctx, id, &job.text));
        let current = a.min(b)..a.max(b);
        let sections = std::mem::take(&mut job.sections);
        for section in sections {
            let mut at = section.byte_range.start.0;
            let end = section.byte_range.end.0;
            let start_hit = search.hits.partition_point(|h| h.bytes.end <= at);
            for hit in &search.hits[start_hit..] {
                if hit.bytes.start >= end {
                    break;
                }
                let start = hit.bytes.start.max(at);
                let stop = hit.bytes.end.min(end);
                if stop <= start {
                    continue;
                }
                let mut part = section.clone();
                part.byte_range = ByteIndex(at)..ByteIndex(start);
                if at < start {
                    job.sections.push(part.clone());
                    part.leading_space = 0.0;
                } else if at != section.byte_range.start.0 {
                    part.leading_space = 0.0;
                }
                part.byte_range = ByteIndex(start)..ByteIndex(stop);
                part.format.background = if hit.chars == current {
                    t.accent.gamma_multiply(0.35)
                } else {
                    t.accent_soft()
                };
                job.sections.push(part);
                at = stop;
            }
            if at < end {
                let mut tail = section;
                if at != tail.byte_range.start.0 {
                    tail.leading_space = 0.0;
                }
                tail.byte_range.start = ByteIndex(at);
                job.sections.push(tail);
            }
        }
    }

    pub(super) fn keep_code_selection<R>(&self, ui: &mut Ui, id: Id, draw: impl FnOnce(&mut Ui) -> R) -> R {
        // egui collapses the text selection of unfocused TextEdits when it
        // clears their IME state. Search still owns a selection in the code.
        let saved = if self.panel.is_some() || self.restore_code_focus {
            TextEdit::load_state(ui.ctx(), id).and_then(|state| state.cursor.char_range())
        } else {
            None
        };
        let output = draw(ui);
        if let Some(range) = saved
            && !ui.memory(|m| m.has_focus(id))
        {
            set_cursor(ui.ctx(), id, range);
        }
        output
    }

    pub(super) fn empty_match_at(&self, ctx: &Context, id: Id, text: &str) -> Option<usize> {
        let (a, b) = cursor_indices(code_cursor(ctx, id, text));
        if self.panel == Some(Panel::Go) || a != b {
            return None;
        }
        let hits = self.hits();
        let i = hits
            .binary_search_by_key(&(a, a), |h| (h.chars.start, h.chars.end))
            .ok()?;
        Some(hits[i].chars.start)
    }

    pub(super) fn search_is_open(&self) -> bool {
        matches!(self.panel, Some(Panel::Find | Panel::Replace))
    }

    pub(super) fn finish_frame(&mut self, ctx: &Context, id: Id) {
        if std::mem::take(&mut self.restore_code_focus) {
            ctx.memory_mut(|m| {
                if !m.has_focus(id) {
                    m.request_focus(id);
                }
            });
        }
    }

    pub(super) fn take_reveal(&mut self) -> Option<usize> {
        self.reveal.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, RawInput, pos2};

    const CTRL: Modifiers = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::NONE
    };

    fn key(key: Key, modifiers: Modifiers, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        }
    }

    fn result(text: &str, query: &str, options: Options) -> Vec<Range<usize>> {
        matches(text, query, options, None)
            .unwrap()
            .into_iter()
            .map(|(hit, _)| hit.chars)
            .collect()
    }

    #[test]
    fn search_matches_literal_case_word_and_ecmascript_patterns() {
        let text = "🙂foo FOO foo_ foobar foo\nfoo.bar";
        assert_eq!(
            result(text, "foo", Options::default()),
            [1..4, 5..8, 9..12, 14..17, 21..24, 25..28]
        );
        assert_eq!(
            result(
                text,
                "foo",
                Options {
                    word: true,
                    ..Options::default()
                }
            ),
            [1..4, 5..8, 21..24, 25..28]
        );
        assert_eq!(
            result(
                text,
                "foo",
                Options {
                    word: true,
                    case: true,
                    regex: false
                }
            ),
            [1..4, 21..24, 25..28]
        );
        assert_eq!(
            result(text, "foo.bar", Options::default()),
            std::iter::once(25..32).collect::<Vec<_>>()
        );
        assert_eq!(
            result(
                text,
                r"(?<=\bfoo)\.",
                Options {
                    regex: true,
                    ..Options::default()
                }
            ),
            std::iter::once(28..29).collect::<Vec<_>>()
        );
        assert_eq!(
            result(
                text,
                r"^foo",
                Options {
                    regex: true,
                    ..Options::default()
                }
            ),
            std::iter::once(25..28).collect::<Vec<_>>()
        );
        assert_eq!(
            result(
                "🙂a\na",
                r"(?=a)",
                Options {
                    regex: true,
                    ..Options::default()
                }
            ),
            [1..1, 3..3]
        );
        assert!(result("a", "", Options::default()).is_empty());
        assert!(matches!(
            matches(
                text,
                "(",
                Options {
                    regex: true,
                    ..Options::default()
                },
                None
            ),
            Err(SearchError::Pattern)
        ));
    }

    #[test]
    fn pathological_pattern_is_bounded() {
        let doc = "a".repeat(8192) + "!";
        assert!(matches!(
            matches(
                &doc,
                "(a+)+$",
                Options {
                    regex: true,
                    ..Options::default()
                },
                None
            ),
            Err(SearchError::Limit)
        ));
    }

    #[test]
    fn line_selection_and_comment_prefixes() {
        for prefix in ["//", "#", "--"] {
            let code = "  α\n    β\nγ";
            let (commented, selection) = line_comments(code, cursor_range(10, 0), prefix, LineComment::Add);
            assert_eq!(commented, format!("  {prefix} α\n  {prefix}   β\nγ"));
            assert_eq!(selection.secondary.index.0, 0);
            let restored = line_comments(&commented, selection, prefix, LineComment::Remove);
            assert_eq!(restored.0, code);
            assert_eq!(cursor_indices(restored.1), (10, 0));
        }

        let (commented, cursor) = line_comments("  α\nβ", cursor_range(3, 3), "//", LineComment::Add);
        assert_eq!(commented, "  // α\nβ");
        assert_eq!(cursor_indices(cursor), (6, 6));
        let code = "  // α\n    β\n// γ";
        let (uncommented, selection) = line_comments(code, cursor_range(0, 13), "//", LineComment::Remove);
        assert_eq!(uncommented, "  α\n    β\n// γ");
        assert_eq!(cursor_indices(selection), (0, 10));
        assert_eq!(line_offset("αβ\nx\n", "3"), Some(5));
        assert_eq!(line_offset("αβ\nx\n", "4"), None);
        assert_eq!(line_offset("αβ\nx\n", "0"), None);
        assert_eq!(
            line_comments("  \r\nα", cursor_range(1, 1), "#", LineComment::Add).0,
            "  # \r\nα"
        );
    }

    #[test]
    fn comment_chord_requires_releasing_k_and_preserves_unrelated_events() {
        let mut chord = CommentChord::default();
        let k_down = key(Key::K, CTRL, true);
        let k_up = key(Key::K, CTRL, false);
        let u_down = key(Key::U, CTRL, true);
        assert_eq!(
            chord.keys(&mut vec![k_down.clone(), u_down.clone(), k_up.clone()], CTRL),
            None
        );
        assert_eq!(
            chord.keys(&mut vec![k_down.clone(), k_up.clone(), u_down], CTRL),
            Some(LineComment::Remove)
        );
        assert_eq!(
            chord.keys(&mut vec![k_down.clone(), k_up.clone(), Event::Copy], CTRL),
            Some(LineComment::Add)
        );
        assert_eq!(
            chord.keys(
                &mut vec![
                    Event::ModifiersChanged(CTRL),
                    k_down.clone(),
                    k_up.clone(),
                    Event::Copy,
                    Event::ModifiersChanged(Modifiers::NONE),
                ],
                Modifiers::NONE,
            ),
            Some(LineComment::Add)
        );
        let c_down = key(Key::C, CTRL, true);
        assert_eq!(
            chord.keys(&mut vec![k_down.clone(), k_up.clone(), c_down], CTRL),
            Some(LineComment::Add)
        );
        let mut copy = vec![Event::Copy];
        assert_eq!(chord.keys(&mut copy, CTRL), None);
        assert_eq!(copy, vec![Event::Copy]);
        let slash = key(Key::Slash, CTRL, true);
        let mut cancelled = vec![k_down, k_up, slash.clone(), Event::Copy];
        assert_eq!(chord.keys(&mut cancelled, CTRL), None);
        assert_eq!(cancelled, vec![slash, Event::Copy]);
    }

    #[test]
    fn replace_single_all_and_undo() {
        let ctx = Context::default();
        let id = Id::new("test-replace");
        let mut text = "a1 a2 a3".to_owned();
        let mut search = Essentials {
            query: r"(a)(\d)".into(),
            replacement: "$2-$1".into(),
            options: Options {
                regex: true,
                ..Options::default()
            },
            ..Essentials::default()
        };
        search.refresh(&text);
        set_cursor(&ctx, id, cursor_range(2, 0));
        search.replace(&ctx, id, &mut text, false);
        assert_eq!(text, "1-a a2 a3");
        assert_eq!(cursor_indices(code_cursor(&ctx, id, &text)), (6, 4));
        search.replace(&ctx, id, &mut text, true);
        assert_eq!(text, "1-a 2-a 3-a");
        let state = TextEdit::load_state(&ctx, id).unwrap();
        let mut undo = state.undoer();
        let before_all = undo.undo(&(code_cursor(&ctx, id, &text), text)).unwrap().clone();
        assert_eq!(before_all.1, "1-a a2 a3");
        assert_eq!(undo.undo(&before_all).unwrap().1, "a1 a2 a3");

        let mut text = "aa".to_string();
        search.query = "(?=a)".into();
        search.replacement.clear();
        search.refresh(&text);
        set_cursor(&ctx, id, cursor_range(0, 0));
        search.replace(&ctx, id, &mut text, false);
        assert_eq!(cursor_indices(code_cursor(&ctx, id, &text)), (1, 1));
        assert_eq!(text, "aa");
        assert_eq!(search.empty_match_at(&ctx, id, &text), Some(1));
        set_cursor(&ctx, id, cursor_range(0, 0));
        search.replacement = "_".into();
        search.replace(&ctx, id, &mut text, false);
        assert_eq!(text, "_aa");
        assert_eq!(cursor_indices(code_cursor(&ctx, id, &text)), (2, 2));
    }

    fn test_context() -> Context {
        let ctx = Context::default();
        crate::theme::install_fonts(&ctx, "Inter");
        ctx
    }

    struct EditorFrame {
        ctx: Context,
        id: Id,
        essentials: Essentials,
        text: String,
        readonly: bool,
        other: String,
    }

    impl EditorFrame {
        fn frame(&mut self, events: Vec<Event>) {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(900.0, 600.0))),
                events,
                ..RawInput::default()
            };
            let mut output = self.ctx.run_ui(raw, |ui| {
                let t = Theme::by_name("Tern Dark");
                let r = ui.max_rect();
                if let Some(action) = self.essentials.shortcuts(ui, self.id, &self.text, self.readonly) {
                    self.essentials
                        .apply_comment(ui.ctx(), self.id, &mut self.text, "//", action);
                }
                self.essentials.show(ui, &t, self.id, r, &mut self.text, self.readonly);
                let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, _wrap| {
                    let mut job =
                        LayoutJob::simple_singleline(text.as_str().into(), egui::FontId::default(), Color32::WHITE);
                    self.essentials.highlight(&mut job, &t, ui.ctx(), self.id);
                    ui.fonts_mut(|f| f.layout_job(job))
                };
                self.essentials.keep_code_selection(ui, self.id, |ui| {
                    let mut readonly = self.text.as_str();
                    let buffer: &mut dyn egui::TextBuffer = if self.readonly { &mut readonly } else { &mut self.text };
                    ui.add(TextEdit::multiline(buffer).id(self.id).layouter(&mut layouter));
                });
                ui.add(TextEdit::singleline(&mut self.other).id(self.id.with("unrelated")));
                self.essentials.finish_frame(ui.ctx(), self.id);
            });
            output.textures_delta.clear();
        }

        fn press(&mut self, key_code: Key, modifiers: Modifiers) {
            self.frame(vec![key(key_code, modifiers, true)]);
            self.frame(vec![key(key_code, modifiers, false)]);
        }

        fn click_button(&mut self, index: usize) {
            self.frame(vec![]);
            self.frame(vec![]);
            let id = self.essentials.buttons[index];
            let pos = self.ctx.read_response(id).unwrap().rect.center();
            self.frame(vec![Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.frame(vec![Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }

        fn cursor(&self) -> (usize, usize) {
            cursor_indices(code_cursor(&self.ctx, self.id, &self.text))
        }

        fn focus(&mut self, id: Id) {
            self.ctx.memory_mut(|m| m.request_focus(id));
            self.frame(vec![]);
            assert!(self.ctx.memory(|m| m.has_focus(id)));
        }
    }

    #[test]
    fn popup_keys_restore_focus_and_preserve_unrelated_input() {
        let id = Id::new("code-view");
        let mut e = EditorFrame {
            ctx: test_context(),
            id,
            essentials: Essentials::default(),
            text: "Foo\nbar foo\nlast".into(),
            readonly: false,
            other: String::new(),
        };
        e.focus(id);
        set_cursor(&e.ctx, id, cursor_range(2, 0));
        e.press(Key::F, CTRL);
        assert_eq!(e.essentials.query, "Fo");
        assert!(e.essentials.search_is_open());
        assert!(e.ctx.memory(|m| m.has_focus(find_id(id))));
        e.frame(vec![Event::Text("foo".into())]);
        assert_eq!(e.cursor(), (3, 0));
        e.press(Key::Enter, Modifiers::NONE);
        assert_eq!(e.cursor(), (11, 8));
        e.press(Key::F3, Modifiers::NONE);
        assert_eq!(e.cursor(), (3, 0));
        e.press(Key::Enter, Modifiers::SHIFT);
        assert_eq!(e.cursor(), (11, 8));
        e.press(Key::F3, Modifiers::SHIFT);
        assert_eq!(e.cursor(), (3, 0));
        assert!(e.ctx.memory(|m| m.has_focus(find_id(id))));
        e.press(Key::H, CTRL);
        assert!(e.ctx.memory(|m| m.has_focus(replace_id(id))));
        e.press(Key::F, CTRL);
        assert!(e.ctx.memory(|m| m.has_focus(find_id(id))));
        e.press(Key::Escape, Modifiers::NONE);
        assert!(e.ctx.memory(|m| m.has_focus(id)));
        assert_eq!(e.cursor(), (3, 0));

        e.press(Key::G, CTRL);
        assert!(e.ctx.memory(|m| m.has_focus(line_id(id))));
        e.frame(vec![Event::Text("4".into())]);
        e.press(Key::Enter, Modifiers::NONE);
        assert!(e.essentials.invalid_line);
        e.frame(vec![Event::Text("3".into())]);
        e.press(Key::Enter, Modifiers::NONE);
        assert_eq!(e.cursor(), (12, 12));
        assert!(e.ctx.memory(|m| m.has_focus(id)));
        assert_eq!(e.essentials.take_reveal(), Some(12));
        e.press(Key::G, CTRL);
        e.press(Key::Escape, Modifiers::NONE);
        assert_eq!(e.cursor(), (12, 12));
        assert!(e.ctx.memory(|m| m.has_focus(id)));

        e.focus(id.with("unrelated"));
        for k in [Key::F, Key::H, Key::G, Key::K, Key::C, Key::U] {
            e.press(k, CTRL);
            assert!(e.ctx.memory(|m| m.has_focus(id.with("unrelated"))));
        }
        assert!(e.essentials.panel.is_none());
        e.frame(vec![Event::Text("outside".into())]);
        assert_eq!(e.other, "outside");

        e.readonly = true;
        e.focus(id);
        e.press(Key::H, CTRL);
        e.press(Key::K, CTRL);
        e.press(Key::C, CTRL);
        assert_eq!(e.text, "Foo\nbar foo\nlast");
        assert!(e.essentials.panel.is_none());
        e.press(Key::F, CTRL);
        assert!(e.essentials.panel == Some(Panel::Find));
    }

    #[test]
    fn find_options_and_replace_buttons_in_the_popup() {
        let id = Id::new("popup-buttons");
        let mut e = EditorFrame {
            ctx: test_context(),
            id,
            essentials: Essentials::default(),
            text: "Foo foo foo_ Foo".into(),
            readonly: false,
            other: String::new(),
        };
        e.focus(id);
        set_cursor(&e.ctx, id, cursor_range(1, 1));
        e.press(Key::H, CTRL);
        assert!(e.ctx.memory(|m| m.has_focus(replace_id(id))));
        assert_eq!(e.essentials.hits().len(), 4);
        e.click_button(1); // Match case.
        assert_eq!(e.essentials.hits().len(), 2);
        e.click_button(2); // Whole word.
        assert!(e.essentials.options.word);
        e.click_button(3); // Regular expression.
        assert!(e.essentials.options.regex);
        e.focus(replace_id(id));
        e.frame(vec![Event::Text("bar".into())]);
        e.click_button(7); // Replace.
        assert_eq!(e.text, "bar foo foo_ Foo");
        e.click_button(8); // Replace all.
        assert_eq!(e.text, "bar foo foo_ bar");
        e.click_button(6); // Close.
        assert!(e.essentials.panel.is_none());
        assert!(e.ctx.memory(|m| m.has_focus(id)));
    }
}
