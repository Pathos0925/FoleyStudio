//! Undo and redo.
//!
//! The history keeps whole states of the project (the groups with their cues, the sounds on the
//! timeline, the mix speakers and the frame numbering), not a list of edits. Every place that
//! changes the project already says so through `App::changed` or `App::edited`; the state from
//! before the change is what is kept then, so no edit has to know how to take itself back.
//! Sounds share their audio (`Arc<Sound>`), so a state is small, and the parts a step did not
//! touch are shared between states.
//!
//! What is selected, the highlighted group and In / Out travel with each state without being
//! steps of their own: undoing a delete selects the sounds again, undoing "Fill In–Out" brings
//! the range back.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui;

use crate::model::*;

/// How many steps back are kept.
const MAX_STEPS: usize = 200;

/// Changes that belong together are one step: everything during one press of a mouse button
/// (a slider dragged), and everything typed into one text field.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Merge {
    Press(u64),
    Typing(egui::Id),
}

/// What undo and redo bring back.
#[derive(Clone, PartialEq)]
struct Doc {
    groups: Arc<Vec<Group>>,
    clips: Arc<Vec<Clip>>,
    buses: Arc<Vec<Bus>>,
    fps: f64,
    frame_base: i64,
    /// The timeline's rows: how many, and the row of the sounds in no group.
    rows: (usize, usize),
}

impl Doc {
    /// The project as it is now. Parts equal to `prev`'s are shared with it.
    fn of(p: &Project, prev: Option<&Doc>) -> Doc {
        fn part<T: Clone + PartialEq>(now: &[T], prev: Option<&Arc<Vec<T>>>) -> Arc<Vec<T>> {
            match prev {
                Some(a) if a.as_slice() == now => a.clone(),
                _ => Arc::new(now.to_vec()),
            }
        }
        Doc {
            groups: part(&p.groups, prev.map(|d| &d.groups)),
            clips: part(&p.clips, prev.map(|d| &d.clips)),
            buses: part(&p.buses, prev.map(|d| &d.buses)),
            fps: p.fps,
            frame_base: p.frame_base,
            rows: (p.rows, p.loose_row),
        }
    }
    /// The very same state (for one made by `of` from the other: nothing changed).
    fn is(&self, other: &Doc) -> bool {
        Arc::ptr_eq(&self.groups, &other.groups) && Arc::ptr_eq(&self.clips, &other.clips) && Arc::ptr_eq(&self.buses, &other.buses) && self.fps == other.fps && self.frame_base == other.frame_base && self.rows == other.rows
    }
}

/// What goes along with a state without being a change itself.
#[derive(Clone, Default)]
struct Around {
    active: Option<String>,
    selected_cue: Option<(String, usize)>,
    selected_clip: Option<String>,
    picked: HashSet<String>,
    mark: Option<Mark>,
}

impl Around {
    fn of(p: &Project) -> Around {
        Around { active: p.active.clone(), selected_cue: p.selected_cue.clone(), selected_clip: p.selected_clip.clone(), picked: p.picked.clone(), mark: p.mark }
    }
}

#[derive(Clone)]
struct State {
    doc: Doc,
    around: Around,
}

impl State {
    fn of(p: &Project, prev: Option<&Doc>) -> State {
        State { doc: Doc::of(p, prev), around: Around::of(p) }
    }
    /// Makes the project this state again. In / Out only if the step changed them (`mark`).
    fn put(&self, p: &mut Project, mark: bool) {
        p.groups = self.doc.groups.to_vec();
        p.clips = self.doc.clips.to_vec();
        p.buses = self.doc.buses.to_vec();
        p.fps = self.doc.fps;
        p.frame_base = self.doc.frame_base;
        (p.rows, p.loose_row) = self.doc.rows;
        let a = &self.around;
        p.active = a.active.clone().filter(|id| p.group(id).is_some()).or_else(|| p.groups.first().map(|g| g.id.clone()));
        p.selected_cue = a.selected_cue.clone().filter(|(gid, i)| p.group(gid).is_some_and(|g| *i < g.cues.len()));
        p.selected_clip = a.selected_clip.clone().filter(|id| p.clip(id).is_some());
        p.picked = a.picked.iter().filter(|id| p.clip(id).is_some()).cloned().collect();
        if mark {
            p.mark = a.mark;
        }
    }
}

struct Step {
    state: State,
    /// The step changed In / Out (placing a pick to fill the range clears them).
    mark: bool,
}

pub struct History {
    /// The project as of the last change.
    now: State,
    undo: Vec<Step>,
    redo: Vec<Step>,
    merge: Option<Merge>,
}

impl Default for History {
    fn default() -> Self {
        History { now: State::of(&Project::default(), None), undo: Vec::new(), redo: Vec::new(), merge: None }
    }
}

impl History {
    /// Starts over from the project as it is (a video opened, a session loaded).
    pub fn reset(&mut self, p: &Project) {
        *self = History { now: State::of(p, None), ..Default::default() };
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The project changed (or may have): the state before it becomes a step to go back to.
    /// With the same `merge` as the change before, both are one step. Returns whether anything
    /// had changed.
    pub fn commit(&mut self, p: &Project, merge: Option<Merge>) -> bool {
        let doc = Doc::of(p, Some(&self.now.doc));
        if doc.is(&self.now.doc) {
            return false;
        }
        let joins = merge.is_some() && merge == self.merge && !self.undo.is_empty();
        if !joins {
            let mark = self.now.around.mark != p.mark;
            self.undo.push(Step { state: self.now.clone(), mark });
            if self.undo.len() > MAX_STEPS {
                self.undo.remove(0);
            }
        } else if self.undo.last().is_some_and(|s| s.state.doc == doc) {
            // Dragged back to where it began: nothing to undo after all.
            self.undo.pop();
        }
        self.redo.clear();
        self.merge = merge;
        self.now = State { doc, around: Around::of(p) };
        true
    }

    /// Notes what is selected and marked now, to come back with this state. Cheap: call it every frame.
    pub fn look(&mut self, p: &Project) {
        let a = &mut self.now.around;
        if a.active != p.active {
            a.active = p.active.clone();
        }
        if a.selected_cue != p.selected_cue {
            a.selected_cue = p.selected_cue.clone();
        }
        if a.selected_clip != p.selected_clip {
            a.selected_clip = p.selected_clip.clone();
        }
        if a.picked != p.picked {
            a.picked = p.picked.clone();
        }
        a.mark = p.mark;
    }

    /// Sounds that arrive late (a draft's audio is read in the background) belong to every
    /// state, so that undoing something done meanwhile does not take them away again.
    pub fn absorb_clips(&mut self, clips: &[Clip]) {
        let steps = self.undo.iter_mut().chain(self.redo.iter_mut()).map(|s| &mut s.state);
        for state in steps.chain(std::iter::once(&mut self.now)) {
            Arc::make_mut(&mut state.doc.clips).extend_from_slice(clips);
        }
    }

    /// Takes the last change back. Returns what it was ("moving “Take 2”"), or `None` with nothing to undo.
    pub fn undo(&mut self, p: &mut Project) -> Option<String> {
        self.commit(p, None); // anything not noted yet is a step of its own
        let step = self.undo.pop()?;
        let what = describe(&step.state.doc, &self.now.doc);
        self.look(p);
        self.redo.push(Step { state: self.now.clone(), mark: step.mark });
        self.go(step, p);
        Some(what)
    }

    /// Makes the change last undone again.
    pub fn redo(&mut self, p: &mut Project) -> Option<String> {
        self.commit(p, None); // a new change leaves nothing to redo
        let step = self.redo.pop()?;
        let what = describe(&self.now.doc, &step.state.doc);
        self.look(p);
        self.undo.push(Step { state: self.now.clone(), mark: step.mark });
        self.go(step, p);
        Some(what)
    }

    fn go(&mut self, step: Step, p: &mut Project) {
        step.state.put(p, step.mark);
        self.now = State { doc: step.state.doc, around: Around::of(p) };
        self.merge = None;
    }
}

/// What a change from `a` to `b` did, to finish "Undid …" and "Redid …".
fn describe(a: &Doc, b: &Doc) -> String {
    let sounds = |n: usize, one: &Clip| if n == 1 { format!("“{}”", one.name) } else { format!("{n} sounds") };
    let was: HashMap<&str, &Clip> = a.clips.iter().map(|c| (c.id.as_str(), c)).collect();
    let is: HashSet<&str> = b.clips.iter().map(|c| c.id.as_str()).collect();
    let added: Vec<&Clip> = b.clips.iter().filter(|c| !was.contains_key(c.id.as_str())).collect();
    let removed: Vec<&Clip> = a.clips.iter().filter(|c| !is.contains(c.id.as_str())).collect();
    // A sound cut in two: the new one is the rest of a sound that was there, which now ends sooner.
    let cut_from = |new: &Clip| a.clips.iter().find(|o| Arc::ptr_eq(&o.sound, &new.sound) && o.trim_out_ms == new.trim_out_ms && new.trim_in_ms > o.trim_in_ms && b.clips.iter().any(|c| c.id == o.id && c.trim_out_ms > o.trim_out_ms));
    match (added.len(), removed.len()) {
        (0, 0) => {}
        (n, 0) if added.iter().all(|c| cut_from(c).is_some()) => return format!("cutting {}", sounds(n, cut_from(added[0]).unwrap_or(added[0]))),
        (n, 0) => return format!("adding {}", sounds(n, added[0])),
        (0, n) => return format!("removing {}", sounds(n, removed[0])),
        _ => return "replacing sounds".into(),
    }
    let missing_from = |list: &'_ [Group], other: &[Group]| -> Option<String> { list.iter().find(|g| !other.iter().any(|o| o.id == g.id)).map(|g| g.name.clone()) };
    if let Some(name) = missing_from(&b.groups, &a.groups) {
        return format!("adding the group “{name}”");
    }
    if let Some(name) = missing_from(&a.groups, &b.groups) {
        return format!("removing the group “{name}”");
    }
    let changed: Vec<(&Clip, &Clip)> = b.clips.iter().filter_map(|c| was.get(c.id.as_str()).filter(|o| **o != c).map(|o| (*o, c))).collect();
    if let Some((_, first)) = changed.first() {
        let kind = clip_change(changed[0].0, changed[0].1);
        let verb = if changed.iter().all(|(o, c)| clip_change(o, c) == kind) { kind } else { "changing" };
        return format!("{verb} {}", sounds(changed.len(), first));
    }
    for g in b.groups.iter() {
        let Some(o) = a.groups.iter().find(|o| o.id == g.id).filter(|o| *o != g) else { continue };
        return if g.cues.len() > o.cues.len() {
            "adding a cue".into()
        } else if g.cues.len() < o.cues.len() {
            "removing a cue".into()
        } else if g.cues != o.cues {
            "changing a cue".into()
        } else if (Group { row: o.row, ..g.clone() }) == *o {
            format!("moving the group “{}” to another row", g.name)
        } else {
            format!("changing the group “{}”", g.name)
        };
    }
    if a.buses != b.buses {
        return "changing the mix speakers".into();
    }
    if a.rows != b.rows {
        return "changing the timeline's rows".into();
    }
    if a.fps != b.fps || a.frame_base != b.frame_base {
        return "changing the frame numbering".into();
    }
    "a change".into()
}

/// The one thing that changed about a sound, as a verb ("changing" for anything else, or more).
fn clip_change(o: &Clip, c: &Clip) -> &'static str {
    let only = |set: fn(&mut Clip, &Clip)| {
        let mut x = o.clone();
        set(&mut x, c);
        x == *c
    };
    if only(|x, c| x.start_ms = c.start_ms) {
        "moving"
    } else if only(|x, c| {
        x.fade_in_ms = c.fade_in_ms;
        x.fade_out_ms = c.fade_out_ms;
    }) {
        "fading"
    } else if only(|x, c| {
        x.start_ms = c.start_ms;
        x.trim_in_ms = c.trim_in_ms;
        x.trim_out_ms = c.trim_out_ms;
        x.fade_in_ms = c.fade_in_ms;
        x.fade_out_ms = c.fade_out_ms;
    }) {
        "trimming"
    } else if only(|x, c| x.vol_line.clone_from(&c.vol_line)) {
        "shaping the volume of"
    } else if only(|x, c| x.muted = c.muted) {
        if c.muted { "muting" } else { "unmuting" }
    } else if only(|x, c| x.name.clone_from(&c.name)) {
        "renaming"
    } else {
        "changing"
    }
}
