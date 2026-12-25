//! Undo/redo history and gesture transactions, with structurally-shared snapshots.
use crate::schema::{
    Background, BlurBlock, CameraFocusSegment, Canvas, Caption, Clip, KeystrokeChip,
    KeystrokeOverlayStyle, Project, ProjectAsset, Track, TrackKind, ZoomSegment,
};
use crate::{Extra, ProjectId};
use std::sync::Arc;
pub(crate) const HISTORY_LIMIT: usize = 100;
fn share_str(prev: Option<&Arc<str>>, new: &str) -> Arc<str> {
    match prev {
        Some(p) if &**p == new => Arc::clone(p),
        _ => Arc::from(new),
    }
}
fn share_slice<T: Clone + PartialEq>(prev: &Arc<[Arc<T>]>, new: &[T]) -> Arc<[Arc<T>]> {
    let (pl, nl) = (prev.len(), new.len());
    let mut pre = 0;
    while pre < pl.min(nl) && *prev[pre] == new[pre] {
        pre += 1;
    }
    if pre == pl && pre == nl {
        return Arc::clone(prev);
    }
    // Share the matching suffix too, so an insertion or removal in the middle
    // (length change) still reuses every unchanged element around it.
    let mut suf = 0;
    while suf < pl.min(nl) - pre && *prev[pl - 1 - suf] == new[nl - 1 - suf] {
        suf += 1;
    }
    let mut out = Vec::with_capacity(nl);
    out.extend(prev[..pre].iter().map(Arc::clone));
    out.extend(new[pre..nl - suf].iter().map(|item| Arc::new(item.clone())));
    out.extend(prev[pl - suf..].iter().map(Arc::clone));
    out.into()
}
fn share_opt<T: Clone + PartialEq>(
    prev: Option<&Arc<[Arc<T>]>>,
    new: &Option<Vec<T>>,
) -> Option<Arc<[Arc<T>]>> {
    match (prev, new) {
        (Some(p), Some(v)) => Some(share_slice(p, v)),
        (_, Some(v)) => Some(v.iter().map(|i| Arc::new(i.clone())).collect()),
        _ => None,
    }
}
fn fresh_slice<T: Clone>(new: &[T]) -> Arc<[Arc<T>]> {
    new.iter().map(|i| Arc::new(i.clone())).collect()
}
fn plain_slice<T: Clone>(shared: &Arc<[Arc<T>]>) -> Vec<T> {
    shared.iter().map(|item| (**item).clone()).collect()
}
fn plain_opt<T: Clone>(shared: &Option<Arc<[Arc<T>]>>) -> Option<Vec<T>> {
    shared.as_ref().map(|slice| plain_slice(slice))
}
#[derive(Clone, Debug)]
struct SharedTrack {
    id: crate::TrackId,
    kind: TrackKind,
    name: Arc<str>,
    muted: bool,
    locked: bool,
    clips: Arc<[Arc<Clip>]>,
    extra: Arc<Extra>,
}
impl SharedTrack {
    fn meta_eq(&self, track: &Track) -> bool {
        self.id == track.id
            && self.kind == track.kind
            && *self.name == track.name
            && self.muted == track.muted
            && self.locked == track.locked
            && *self.extra == track.extra
    }
    fn matches(&self, track: &Track) -> bool {
        self.meta_eq(track)
            && self.clips.len() == track.clips.len()
            && self.clips.iter().zip(&track.clips).all(|(a, b)| **a == *b)
    }
    fn from_track(track: &Track, prev: Option<&Arc<Self>>) -> Arc<Self> {
        if let Some(p) = prev
            && p.matches(track)
        {
            return Arc::clone(p);
        }
        Arc::new(Self {
            id: track.id.clone(),
            kind: track.kind,
            name: share_str(prev.map(|p| &p.name), &track.name),
            muted: track.muted,
            locked: track.locked,
            clips: match prev {
                Some(p) => share_slice(&p.clips, &track.clips),
                None => fresh_slice(&track.clips),
            },
            extra: match prev {
                Some(p) if *p.extra == track.extra => Arc::clone(&p.extra),
                _ => Arc::new(track.extra.clone()),
            },
        })
    }
    fn to_track(&self) -> Track {
        Track {
            id: self.id.clone(),
            kind: self.kind,
            name: (*self.name).to_owned(),
            muted: self.muted,
            locked: self.locked,
            clips: plain_slice(&self.clips),
            extra: (*self.extra).clone(),
        }
    }
}
fn share_tracks(prev: &Arc<[Arc<SharedTrack>]>, new: &[Track]) -> Arc<[Arc<SharedTrack>]> {
    let (pl, nl) = (prev.len(), new.len());
    let mut pre = 0;
    while pre < pl.min(nl) && prev[pre].matches(&new[pre]) {
        pre += 1;
    }
    if pre == pl && pre == nl {
        return Arc::clone(prev);
    }
    let mut suf = 0;
    while suf < pl.min(nl) - pre && prev[pl - 1 - suf].matches(&new[nl - 1 - suf]) {
        suf += 1;
    }
    let mut out = Vec::with_capacity(nl);
    out.extend(prev[..pre].iter().map(Arc::clone));
    for (i, track) in new.iter().enumerate().take(nl - suf).skip(pre) {
        out.push(SharedTrack::from_track(track, prev.get(i)));
    }
    out.extend(prev[pl - suf..].iter().map(Arc::clone));
    out.into()
}
#[derive(Clone, Debug)]
pub(crate) struct HistorySnapshot {
    version: u32,
    id: ProjectId,
    name: Arc<str>,
    created_at: Arc<str>,
    updated_at: Arc<str>,
    canvas: Canvas,
    background: Arc<Background>,
    tracks: Arc<[Arc<SharedTrack>]>,
    captions: Arc<[Arc<Caption>]>,
    zooms: Option<Arc<[Arc<ZoomSegment>]>>,
    blurs: Option<Arc<[Arc<BlurBlock>]>>,
    camera_focus: Arc<[Arc<CameraFocusSegment>]>,
    keystrokes: Option<Arc<[Arc<KeystrokeChip>]>>,
    keystroke_style: Option<KeystrokeOverlayStyle>,
    assets: Option<Arc<[Arc<ProjectAsset>]>>,
    extra: Arc<Extra>,
}
impl HistorySnapshot {
    pub(crate) fn from_project(project: &Project, prev: Option<&Self>) -> Self {
        let (tracks, captions, camera_focus) = match prev {
            Some(p) => (
                share_tracks(&p.tracks, &project.tracks),
                share_slice(&p.captions, &project.captions),
                share_slice(&p.camera_focus, &project.camera_focus),
            ),
            None => (
                project
                    .tracks
                    .iter()
                    .map(|t| SharedTrack::from_track(t, None))
                    .collect(),
                fresh_slice(&project.captions),
                fresh_slice(&project.camera_focus),
            ),
        };
        Self {
            version: project.version,
            id: project.id.clone(),
            name: share_str(prev.map(|p| &p.name), &project.name),
            created_at: share_str(prev.map(|p| &p.created_at), &project.created_at),
            updated_at: share_str(prev.map(|p| &p.updated_at), &project.updated_at),
            canvas: project.canvas,
            background: match prev {
                Some(p) if *p.background == project.background => Arc::clone(&p.background),
                _ => Arc::new(project.background.clone()),
            },
            tracks,
            captions,
            zooms: share_opt(prev.and_then(|p| p.zooms.as_ref()), &project.zooms),
            blurs: share_opt(prev.and_then(|p| p.blurs.as_ref()), &project.blurs),
            camera_focus,
            keystrokes: share_opt(
                prev.and_then(|p| p.keystrokes.as_ref()),
                &project.keystrokes,
            ),
            keystroke_style: project.keystroke_style.clone(),
            assets: share_opt(prev.and_then(|p| p.assets.as_ref()), &project.assets),
            extra: match prev {
                Some(p) if *p.extra == project.extra => Arc::clone(&p.extra),
                _ => Arc::new(project.extra.clone()),
            },
        }
    }
    pub(crate) fn to_project(&self) -> Project {
        Project {
            version: self.version,
            id: self.id.clone(),
            name: (*self.name).to_owned(),
            created_at: (*self.created_at).to_owned(),
            updated_at: (*self.updated_at).to_owned(),
            canvas: self.canvas,
            background: (*self.background).clone(),
            tracks: self.tracks.iter().map(|t| t.to_track()).collect(),
            captions: plain_slice(&self.captions),
            zooms: plain_opt(&self.zooms),
            blurs: plain_opt(&self.blurs),
            camera_focus: plain_slice(&self.camera_focus),
            keystrokes: plain_opt(&self.keystrokes),
            keystroke_style: self.keystroke_style.clone(),
            assets: plain_opt(&self.assets),
            extra: (*self.extra).clone(),
        }
    }
    pub(crate) fn to_arc(&self) -> Arc<Project> {
        Arc::new(self.to_project())
    }
}
#[derive(Clone, Debug)]
pub(crate) struct HistoryEntry {
    pub(crate) label: String,
    pub(crate) snapshot: HistorySnapshot,
}
#[derive(Clone, Debug)]
struct Transaction {
    label: String,
    snapshot: HistorySnapshot,
    original: Arc<Project>,
    depth: u32,
}
#[derive(Debug, Default)]
/// Undo/redo stacks plus the open gesture transaction.
pub struct History {
    past: Vec<HistoryEntry>,
    future: Vec<HistoryEntry>,
    transaction: Option<Transaction>,
}
impl History {
    /// Creates an empty history.
    pub fn new() -> Self {
        Self::default()
    }
    /// Drops every snapshot and any open transaction.
    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
        self.transaction = None;
    }
    /// Records one completed edit and clears the redo stack.
    pub fn record(&mut self, label: impl Into<String>, previous: Arc<Project>) {
        self.future.clear();
        let snapshot =
            HistorySnapshot::from_project(&previous, self.past.last().map(|e| &e.snapshot));
        self.push(HistoryEntry {
            label: label.into(),
            snapshot,
        });
    }
    /// Starts a transaction. Nested calls only increase the depth.
    pub fn begin(&mut self, label: impl Into<String>, snapshot: Arc<Project>) {
        match &mut self.transaction {
            Some(t) => t.depth += 1,
            None => {
                let snap =
                    HistorySnapshot::from_project(&snapshot, self.past.last().map(|e| &e.snapshot));
                self.transaction = Some(Transaction {
                    label: label.into(),
                    snapshot: snap,
                    original: snapshot,
                    depth: 1,
                });
            }
        }
    }
    /// Commits the outermost transaction as one undo entry.
    pub fn commit(&mut self, current: &Arc<Project>) -> bool {
        if let Some(t) = self.transaction.as_mut()
            && t.depth > 1
        {
            t.depth -= 1;
            return false;
        }
        let Some(t) = self.transaction.take() else {
            return false;
        };
        if !Arc::ptr_eq(current, &t.original) {
            self.future.clear();
            self.push(HistoryEntry {
                label: t.label,
                snapshot: t.snapshot,
            });
        }
        true
    }
    /// Cancels the open transaction and returns its starting snapshot.
    pub fn cancel(&mut self) -> Option<Arc<Project>> {
        self.transaction.take().map(|t| t.original)
    }
    /// Returns `true` while a transaction is open.
    pub fn in_transaction(&self) -> bool {
        self.transaction.is_some()
    }
    /// Undoes the last entry. Inside a transaction this cancels the gesture instead.
    pub fn undo(&mut self, current: &mut Arc<Project>) -> bool {
        if let Some(t) = self.transaction.take() {
            *current = t.original;
            return true;
        }
        let Some(entry) = self.past.pop() else {
            return false;
        };
        let cur = HistorySnapshot::from_project(current, Some(&entry.snapshot));
        let restored = entry.snapshot.to_arc();
        self.future.push(HistoryEntry {
            label: entry.label,
            snapshot: cur,
        });
        *current = restored;
        true
    }
    /// Redoes the last undone entry. Returns `false` inside a transaction.
    pub fn redo(&mut self, current: &mut Arc<Project>) -> bool {
        if self.in_transaction() {
            return false;
        }
        let Some(entry) = self.future.pop() else {
            return false;
        };
        let cur = HistorySnapshot::from_project(current, Some(&entry.snapshot));
        let restored = entry.snapshot.to_arc();
        self.push(HistoryEntry {
            label: entry.label,
            snapshot: cur,
        });
        *current = restored;
        true
    }
    /// Returns `true` when there is something to undo.
    pub fn can_undo(&self) -> bool {
        self.transaction.is_some() || !self.past.is_empty()
    }
    /// Returns `true` when there is something to redo.
    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
    /// Returns the number of undo entries.
    pub fn len(&self) -> usize {
        self.past.len()
    }
    /// Returns `true` when there are no undo entries.
    pub fn is_empty(&self) -> bool {
        self.past.is_empty()
    }
    fn push(&mut self, entry: HistoryEntry) {
        self.past.push(entry);
        if self.past.len() > HISTORY_LIMIT {
            self.past.drain(0..self.past.len() - HISTORY_LIMIT);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProjectId;
    fn project(name: &str) -> Arc<Project> {
        Arc::new(Project::blank(ProjectId::from("p"), name))
    }
    fn shared<T: ?Sized>(a: &Arc<T>, b: &Arc<T>, msg: &str) {
        assert!(Arc::ptr_eq(a, b), "{msg}");
    }
    fn not_shared<T: ?Sized>(a: &Arc<T>, b: &Arc<T>, msg: &str) {
        assert!(!Arc::ptr_eq(a, b), "{msg}");
    }
    fn caption(id: &str, text: &str) -> crate::Caption {
        let v = serde_json::json!({"id": id, "start": 0.0, "end": 1.0, "text": text});
        serde_json::from_value(v).expect("caption")
    }
    #[test]
    fn undo_transactions_sharing_and_captions_cases() {
        let mut h = History::new();
        let mut current = project("A");
        h.record("Rename", project("Start"));
        assert!(h.can_undo() && h.undo(&mut current));
        assert_eq!(current.name, "Start");
        assert!(h.can_redo() && h.redo(&mut current));
        assert_eq!(current.name, "A");
        let base = project("Start");
        let mut current = project("A");
        h.begin("Drag", Arc::clone(&base));
        h.begin("Nested", Arc::clone(&base));
        assert!(h.in_transaction() && !h.commit(&current) && h.in_transaction());
        assert!(h.commit(&current) && !h.in_transaction());
        assert!(h.undo(&mut current));
        assert_eq!(current.name, "Start");
        let before = h.len();
        h.begin("Drag", Arc::clone(&base));
        assert!(h.commit(&base));
        assert_eq!(h.len(), before);
        h.begin("Drag", Arc::clone(&base));
        assert!(Arc::ptr_eq(&h.cancel().expect("snapshot"), &base));
        assert!(!h.in_transaction());
        let mut h = History::new();
        let mut current = project("A");
        h.begin("Drag", Arc::clone(&base));
        assert!(h.undo(&mut current));
        assert_eq!(current.name, "Start");
        assert!(!h.in_transaction() && !h.can_undo() && !h.redo(&mut current));
        let mut h = History::new();
        for index in 0..(HISTORY_LIMIT + 7) {
            h.record("Edit", project(&format!("Name {index}")));
        }
        assert_eq!(h.len(), HISTORY_LIMIT);
        h.begin("Drag", project("Start"));
        h.clear();
        assert!(h.is_empty() && !h.can_undo() && !h.can_redo() && !h.in_transaction());
        let mut base = Project::blank(ProjectId::from("p"), "A");
        base.tracks = vec![crate::factory::create_track(
            crate::TrackKind::Video,
            1,
            None,
        )];
        base.captions = vec![caption("c", "hi")];
        let mut history = History::new();
        history.record("Edit", Arc::new(base.clone()));
        let mut renamed = base.clone();
        renamed.name = "B".into();
        history.record("Rename", Arc::new(renamed.clone()));
        let (f, s) = (&history.past[0].snapshot, &history.past[1].snapshot);
        shared(&f.tracks, &s.tracks, "tracks shared");
        shared(&f.captions, &s.captions, "captions shared");
        shared(&f.background, &s.background, "background shared");
        let (prev_tracks, prev_captions) = (Arc::clone(&s.tracks), Arc::clone(&s.captions));
        let mut edited = renamed;
        edited.captions[0].text = "changed".into();
        history.record("Caption", Arc::new(edited));
        let third = &history.past[2].snapshot;
        not_shared(&prev_captions, &third.captions, "changed captions rebuilt");
        shared(&prev_tracks, &third.tracks, "tracks still shared");
        assert_eq!(
            history.past[2].snapshot.to_arc().captions[0].text,
            "changed"
        );
        let demo = crate::create_demo_project();
        let screen = demo
            .find_clip(&crate::ClipId::from("clip-screen"))
            .expect("clip")
            .clone();
        let tid = crate::TrackId::from("t");
        let mut track = crate::factory::create_track(crate::TrackKind::Video, 1, Some(tid));
        for (i, id) in ["c0", "c1", "c2"].into_iter().enumerate() {
            let mut clip = screen.clone();
            clip.id = crate::ClipId::from(id);
            (clip.start, clip.duration) = (i as f64 * 10.0, 10.0);
            track.clips.push(clip);
        }
        let mut base = Project::blank(ProjectId::from("p"), "A");
        base.tracks = vec![track];
        let mut history = History::new();
        history.record("One", Arc::new(base.clone()));
        let mut edited = base;
        edited.tracks[0].clips[1].start = 11.0;
        history.record("Edit clip", Arc::new(edited));
        let (f, s) = (&history.past[0].snapshot, &history.past[1].snapshot);
        not_shared(&f.tracks, &s.tracks, "track slice rebuilt");
        shared(
            &f.tracks[0].clips[0],
            &s.tracks[0].clips[0],
            "clip 0 shared",
        );
        not_shared(
            &f.tracks[0].clips[1],
            &s.tracks[0].clips[1],
            "clip 1 cloned",
        );
        shared(
            &f.tracks[0].clips[2],
            &s.tracks[0].clips[2],
            "clip 2 shared",
        );
        assert_eq!(
            history.past[1].snapshot.to_arc().tracks[0].clips[1].start,
            11.0
        );
        let mut base = Project::blank(ProjectId::from("p"), "A");
        base.captions = vec![caption("a", "first"), caption("c", "third")];
        let mut history = History::new();
        history.record("One", Arc::new(base.clone()));
        base.captions.insert(1, caption("b", "inserted"));
        history.record("Insert", Arc::new(base));
        let (f, s) = (&history.past[0].snapshot, &history.past[1].snapshot);
        assert_eq!(s.captions.len(), 3);
        shared(&f.captions[0], &s.captions[0], "prefix shared");
        shared(&f.captions[1], &s.captions[2], "suffix shared");
        assert_eq!(
            history.past[1].snapshot.to_arc().captions[1].text,
            "inserted"
        );
    }
}
