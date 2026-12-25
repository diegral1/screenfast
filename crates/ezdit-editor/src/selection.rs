//! Selection channel for non-clip timeline items.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", content = "id", rename_all = "camelCase")]
/// What is selected on the timeline: a clip or an effects/text lane block.
pub enum TimelineSelection {
    /// A timeline clip by id.
    Clip(String),
    /// A zoom block by id.
    Zoom(String),
    /// A blur block by id.
    Blur(String),
    /// A camera-focus block by id.
    CameraFocus(String),
    /// A caption block by id.
    Caption(String),
    /// A keystroke block by id.
    Keystroke(String),
}
#[derive(Default)]
/// A tiny observable selection store with notification de-duplication.
pub struct TimelineSelectionStore {
    current: Option<TimelineSelection>,
    listeners: Vec<(u64, Box<dyn FnMut() + Send>)>,
    next_listener: u64,
}
impl TimelineSelectionStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self {
            current: None,
            listeners: Vec::new(),
            next_listener: 1,
        }
    }
    /// Borrows the current selection.
    pub fn get(&self) -> Option<&TimelineSelection> {
        self.current.as_ref()
    }
    /// Replaces the selection and notifies listeners when it actually changed.
    pub fn set(&mut self, next: Option<TimelineSelection>) {
        if self.current == next {
            return;
        }
        self.current = next;
        for (_, listener) in &mut self.listeners {
            listener();
        }
    }
    /// Subscribes to changes. Returns an id for [`TimelineSelectionStore::unsubscribe`].
    pub fn subscribe(&mut self, listener: impl FnMut() + Send + 'static) -> u64 {
        let id = self.next_listener;
        self.next_listener += 1;
        self.listeners.push((id, Box::new(listener)));
        id
    }
    /// Removes a listener registered with [`TimelineSelectionStore::subscribe`].
    pub fn unsubscribe(&mut self, id: u64) {
        self.listeners.retain(|(listener_id, _)| *listener_id != id);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blur_selection_is_distinct_from_caption_selection() {
        let blur = TimelineSelection::Blur("blur-1".to_owned());
        assert_ne!(blur, TimelineSelection::Caption("blur-1".to_owned()));
        let value = serde_json::to_value(&blur).expect("selection serialises");
        assert_eq!(value["type"], "blur");
        assert_eq!(
            serde_json::from_value::<TimelineSelection>(value).expect("selection deserialises"),
            blur
        );
    }
}
