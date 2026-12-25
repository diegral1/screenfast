//! Byte-budgeted decoded-frame cache, keyed by `(asset, timestamp_us)` — integer keys only,
use crate::color::ColorInfo;
use crate::decode::DecodedFrame;
use crate::frame_math::{FrameSpan, estimate_frame_bytes, frame_covers};
use crate::{FramePixels, MediaEngineOptions};
use ezdit_core::AssetId;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
#[derive(Debug)]
pub(crate) struct CachedFrame {
    pub asset_id: AssetId,
    pub timestamp: f64,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub still: bool,
    pub pixels: Arc<FramePixels>,
    pub color: ColorInfo,
}
impl CachedFrame {
    pub(crate) fn from_decoded(asset_id: AssetId, d: DecodedFrame) -> Self {
        Self {
            asset_id,
            timestamp: d.timestamp,
            duration: d.duration,
            width: d.width,
            height: d.height,
            still: false,
            pixels: d.pixels,
            color: d.color,
        }
    }
    fn bytes(&self) -> usize {
        self.pixels
            .byte_len()
            .max(estimate_frame_bytes(self.width, self.height))
    }
    fn span(&self) -> FrameSpan {
        FrameSpan {
            timestamp: self.timestamp,
            duration: self.duration,
        }
    }
}
struct Entry {
    frame: Arc<CachedFrame>,
    bytes: usize,
    last_used: u64,
}
fn timestamp_us(t: f64) -> i64 {
    (t.max(0.0) * 1e6).round() as i64
}
pub(crate) struct FrameCache {
    max_bytes: usize,
    max_entries: usize,
    bytes: usize,
    len: usize,
    tick: u64,
    assets: HashMap<AssetId, BTreeMap<i64, Entry>>,
    protected: HashMap<AssetId, (f64, f64)>,
}
impl FrameCache {
    pub(crate) fn new(options: &MediaEngineOptions) -> Self {
        Self {
            max_bytes: options.max_frame_bytes.max(1),
            max_entries: options.max_frame_entries.max(1),
            bytes: 0,
            len: 0,
            tick: 0,
            assets: HashMap::new(),
            protected: HashMap::new(),
        }
    }
    pub(crate) fn set_protected(&mut self, asset: &AssetId, start: f64, end: f64) {
        let start = if start.is_finite() {
            start.max(0.0)
        } else {
            0.0
        };
        let end = if end.is_finite() {
            end.max(start)
        } else {
            start
        };
        self.protected.insert(asset.clone(), (start, end));
    }
    pub(crate) fn clear_protected(&mut self, asset: &AssetId) {
        self.protected.remove(asset);
    }
    fn is_protected(&self, f: &CachedFrame) -> bool {
        if f.still {
            return false;
        }
        let Some(&(start, end)) = self.protected.get(&f.asset_id) else {
            return false;
        };
        f.timestamp + f.duration.max(0.0) >= start - 1e-6 && f.timestamp <= end + 1e-6
    }
    pub(crate) fn len(&self) -> usize {
        self.len
    }
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }
    fn touch(&mut self, asset: &AssetId, ts_us: i64) -> Option<Arc<CachedFrame>> {
        self.tick += 1;
        let tick = self.tick;
        let e = self.assets.get_mut(asset)?.get_mut(&ts_us)?;
        e.last_used = tick;
        Some(Arc::clone(&e.frame))
    }
    fn still_at(&self, asset: &AssetId) -> bool {
        self.assets
            .get(asset)
            .and_then(|m| m.get(&0))
            .is_some_and(|e| e.frame.still)
    }
    pub(crate) fn find(&mut self, asset: &AssetId, time: f64) -> Option<Arc<CachedFrame>> {
        if self.still_at(asset) {
            return self.touch(asset, 0);
        }
        let candidates: Vec<i64> = self
            .assets
            .get(asset)?
            .range(..=(timestamp_us(time) + 200))
            .rev()
            .take(4)
            .map(|(ts, _)| *ts)
            .collect();
        let mut best: Option<(i64, f64)> = None;
        for ts in candidates {
            let Some(e) = self.assets.get(asset).and_then(|m| m.get(&ts)) else {
                continue;
            };
            let f = &e.frame;
            if f.still || frame_covers(f.span(), time) {
                let d = (f.timestamp - time).abs();
                if best.is_none_or(|(_, bd)| d < bd) {
                    best = Some((ts, d));
                }
            }
        }
        self.touch(asset, best?.0)
    }
    pub(crate) fn at_or_before(&mut self, asset: &AssetId, time: f64) -> Option<Arc<CachedFrame>> {
        if self.still_at(asset) {
            return self.touch(asset, 0);
        }
        let ts = *self
            .assets
            .get(asset)?
            .range(..=timestamp_us(time) + 2)
            .next_back()?
            .0;
        self.touch(asset, ts)
    }
    pub(crate) fn find_or_at_or_before(
        &mut self,
        asset: &AssetId,
        time: f64,
    ) -> Option<(Arc<CachedFrame>, bool)> {
        if let Some(f) = self.find(asset, time) {
            return Some((f, true));
        }
        self.at_or_before(asset, time).map(|f| (f, false))
    }
    pub(crate) fn insert(&mut self, frame: CachedFrame) -> Option<Arc<CachedFrame>> {
        let bytes = frame.bytes();
        if bytes > self.max_bytes {
            return None;
        }
        let ts_us = if frame.still {
            0
        } else {
            timestamp_us(frame.timestamp)
        };
        let frame = Arc::new(frame);
        self.tick += 1;
        let tick = self.tick;
        let map = self.assets.entry(frame.asset_id.clone()).or_default();
        match map.insert(
            ts_us,
            Entry {
                frame: Arc::clone(&frame),
                bytes,
                last_used: tick,
            },
        ) {
            Some(prev) => self.bytes = self.bytes.saturating_sub(prev.bytes),
            None => self.len += 1,
        }
        self.bytes += bytes;
        self.trim();
        Some(frame)
    }
    pub(crate) fn clear_asset(&mut self, asset: &AssetId) {
        self.protected.remove(asset);
        if let Some(map) = self.assets.remove(asset) {
            self.len -= map.len();
            self.bytes = map
                .values()
                .fold(self.bytes, |acc, e| acc.saturating_sub(e.bytes));
        }
    }
    pub(crate) fn trim_idle(&mut self, keep: &[(AssetId, f64)]) -> usize {
        let mut doomed: Vec<(AssetId, i64)> = Vec::new();
        for (asset, map) in &self.assets {
            for (ts, e) in map {
                let f = &e.frame;
                if !f.still
                    && !keep
                        .iter()
                        .any(|(a, t)| a == asset && frame_covers(f.span(), *t))
                {
                    doomed.push((asset.clone(), *ts));
                }
            }
        }
        doomed.iter().map(|(a, ts)| self.remove_entry(a, *ts)).sum()
    }
    fn remove_entry(&mut self, asset: &AssetId, ts_us: i64) -> usize {
        let Some(map) = self.assets.get_mut(asset) else {
            return 0;
        };
        let Some(e) = map.remove(&ts_us) else {
            return 0;
        };
        let empty = map.is_empty();
        if empty {
            self.assets.remove(asset);
        }
        self.bytes = self.bytes.saturating_sub(e.bytes);
        self.len -= 1;
        e.bytes
    }
    fn trim(&mut self) {
        while self.bytes > self.max_bytes || self.len > self.max_entries {
            // Phase 1: LRU entry outside every protected window.
            let mut victim: Option<(AssetId, i64, u64)> = None;
            for (asset, map) in &self.assets {
                for (ts, e) in map {
                    if self.is_protected(&e.frame) {
                        continue;
                    }
                    if victim
                        .as_ref()
                        .is_none_or(|(_, _, used)| e.last_used < *used)
                    {
                        victim = Some((asset.clone(), *ts, e.last_used));
                    }
                }
            }
            let victim = match victim {
                Some(v) => Some((v.0, v.1)),
                None => self.furthest_ahead(),
            };
            let Some((asset, ts)) = victim else { break };
            self.remove_entry(&asset, ts);
        }
    }
    fn furthest_ahead(&self) -> Option<(AssetId, i64)> {
        let mut best: Option<(AssetId, i64, f64, u64)> = None;
        for (asset, map) in &self.assets {
            let start = self.protected.get(asset).map_or(0.0, |(s, _)| *s);
            for (ts, e) in map {
                let ahead = e.frame.timestamp - start;
                if best
                    .as_ref()
                    .is_none_or(|(_, _, ba, bu)| ahead > *ba || (ahead == *ba && e.last_used < *bu))
                {
                    best = Some((asset.clone(), *ts, ahead, e.last_used));
                }
            }
        }
        best.map(|(a, ts, _, _)| (a, ts))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::MediaEngineOptions;
    fn frame(asset: &str, ts: f64, w: u32, h: u32) -> CachedFrame {
        CachedFrame {
            asset_id: AssetId::from(asset),
            timestamp: ts,
            duration: if ts == 0.0 { 0.0 } else { 0.5 },
            width: w,
            height: h,
            still: ts == 0.0,
            pixels: Arc::new(FramePixels::Rgba8 {
                width: w,
                height: h,
                pixels: vec![7; (w * h * 4) as usize],
            }),
            color: ColorInfo::default(),
        }
    }
    fn new_cache(bytes: usize, entries: usize) -> FrameCache {
        FrameCache::new(&MediaEngineOptions {
            max_frame_bytes: bytes,
            max_frame_entries: entries,
            ..MediaEngineOptions::default()
        })
    }
    fn find(c: &mut FrameCache, asset: &str, t: f64) -> Option<Arc<CachedFrame>> {
        c.find(&AssetId::from(asset), t)
    }
    fn has(c: &mut FrameCache, asset: &str, t: f64) -> bool {
        find(c, asset, t).is_some()
    }
    fn ins(c: &mut FrameCache, asset: &str, ts: f64) {
        c.insert(frame(asset, ts, 2, 2)).unwrap();
    }
    #[test]
    fn find_covers_at_or_before_oversized_and_leased_eviction() {
        let mut c = new_cache(1024, 10);
        for t in [2.0, 1.0, 3.0] {
            ins(&mut c, "a", t);
        }
        assert_eq!(find(&mut c, "a", 2.25).unwrap().timestamp, 2.0);
        assert_eq!(find(&mut c, "a", 3.0).unwrap().timestamp, 3.0);
        assert!(find(&mut c, "a", 9.9).is_none());
        for (t, expected) in [(3.5, 3.0), (2.0, 2.0), (1.5, 1.0)] {
            let got = c.at_or_before(&AssetId::from("a"), t).unwrap().timestamp;
            assert_eq!(got, expected, "at {t}");
        }
        assert!(c.at_or_before(&AssetId::from("a"), 0.5).is_none());
        let mut tiny = new_cache(10, 10);
        assert!(tiny.insert(frame("a", 1.0, 100, 100)).is_none());
        assert_eq!(tiny.len(), 0);
        let mut c = new_cache(40, 10);
        let first = c.insert(frame("a", 1.0, 2, 2)).unwrap();
        ins(&mut c, "a", 3.0);
        ins(&mut c, "a", 5.0);
        assert!(c.bytes() <= 40 && c.len() == 2);
        assert_eq!(
            first.pixels.size(),
            (2, 2),
            "evicted frame readable through the lease"
        );
    }
    #[test]
    fn protected_window_furthest_ahead_and_clearing() {
        let mut c = new_cache(16 * 5, 100);
        c.set_protected(&AssetId::from("a"), 5.0, 7.0);
        for t in [1.0, 2.0, 5.0, 5.5, 6.0] {
            ins(&mut c, "a", t);
        }
        ins(&mut c, "b", 1.0);
        assert!(!has(&mut c, "a", 1.0), "behind frame evicted first");
        for t in [5.0, 5.5, 6.0] {
            assert!(has(&mut c, "a", t), "protected {t}");
        }
        assert!(c.bytes() <= 16 * 5);
        let mut c = new_cache(16 * 3, 100);
        c.set_protected(&AssetId::from("a"), 5.0, 8.0);
        for t in [5.0, 6.0, 7.0, 5.5] {
            ins(&mut c, "a", t);
        }
        assert!(!has(&mut c, "a", 7.0), "furthest ahead evicted");
        assert!(has(&mut c, "a", 5.0) && has(&mut c, "a", 6.0));
        let mut c = new_cache(16 * 2, 100);
        c.set_protected(&AssetId::from("a"), 5.0, 7.0);
        ins(&mut c, "a", 5.0);
        c.clear_protected(&AssetId::from("a"));
        ins(&mut c, "b", 1.0);
        ins(&mut c, "b", 2.0);
        assert!(!has(&mut c, "a", 5.0), "unprotected: LRU evicts it");
        c.set_protected(&AssetId::from("a"), 5.0, 7.0);
        c.clear_asset(&AssetId::from("a"));
        ins(&mut c, "a", 5.0);
        ins(&mut c, "b", 3.0);
        ins(&mut c, "b", 4.0);
        assert!(!has(&mut c, "a", 5.0));
    }
    #[test]
    fn trim_idle_keeps_displayed_frame_and_stills() {
        let mut c = new_cache(1024, 10);
        for t in [1.0, 3.0, 5.0] {
            ins(&mut c, "a", t);
        }
        ins(&mut c, "b", 0.0);
        let before = c.bytes();
        let freed = c.trim_idle(&[(AssetId::from("a"), 3.25)]);
        assert_eq!(freed, before - c.bytes());
        assert!(!has(&mut c, "a", 1.0) && !has(&mut c, "a", 5.0));
        assert!(has(&mut c, "a", 3.25));
        assert!(has(&mut c, "b", 0.0), "stills survive idle trim");
    }
}
