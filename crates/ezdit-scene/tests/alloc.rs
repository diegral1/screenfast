#![allow(clippy::panic, clippy::unwrap_used, clippy::expect_used)]
//! Counting-allocator guard: steady-state `SceneBuilder::build` must not allocate (both fixtures in one binary).
use ezdit_model::Project;
use ezdit_scene::{BuildSceneOptions, SceneBuilder};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static COUNTING: AtomicBool = AtomicBool::new(false);
struct CountingAllocator;
// SAFETY: delegates every allocation to the system allocator and only increments a counter while `COUNTING` is set.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: `layout` comes straight from the allocator contract.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: `pointer` was allocated by `System` with the same layout.
        unsafe { System.dealloc(pointer, layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: forwarded verbatim to the system allocator.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}
#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;
fn project() -> Project {
    serde_json::from_str(concat!(
        r##"{"id":"alloc","name":"Alloc","canvas":{"width":1920,"height":1080,"fps":60},"background":{"type":"gradient","from":"#151513","to":"#10100f","angle":135},"tracks":["##,
        r##"{"id":"video","kind":"video","name":"Video","clips":["##,
        r##"{"id":"first","kind":"screen","start":0,"duration":4,"videoFadeIn":0.2,"videoFadeOut":0.2,"effects":{"cursor":true,"motionBlur":0.5},"transform":{"x":120,"y":90,"width":1600,"height":900,"scale":1,"rotation":0,"opacity":1,"radius":18},"mask":{"shape":"rounded","radius":24,"feather":3,"borderWidth":2,"borderColor":"#ffffff"}},"##,
        r##"{"id":"second","kind":"webcam","start":4,"duration":4,"videoFadeIn":0.2,"videoFadeOut":0.2,"effects":{"cursor":true,"motionBlur":0.5},"transform":{"x":120,"y":90,"width":1600,"height":900,"scale":1,"rotation":0,"opacity":1,"radius":18},"mask":{"shape":"rounded","radius":24,"feather":3,"borderWidth":2,"borderColor":"#ffffff"}}]},"##,
        r##"{"id":"audio","kind":"audio","name":"Audio","clips":[{"id":"narration","kind":"audio","start":0,"duration":8,"transform":{"x":120,"y":90,"width":1600,"height":900,"scale":1,"rotation":0,"opacity":1,"radius":18}}]}]}"##
    )).expect("alloc fixture")
}
fn perf_project() -> Project {
    serde_json::from_str(concat!(
        r##"{"id":"perf-scene","name":"Performance fixture","canvas":{"width":1920,"height":1080,"fps":60},"##,
        r##""background":{"type":"gradient","from":"#1b1f2a","to":"#07090d","angle":135,"padding":0.08},"tracks":[{"id":"video","kind":"video","name":"Screen","clips":["##,
        r##"{"id":"screen","kind":"screen","start":0,"duration":10,"videoFadeIn":0.4,"videoFadeOut":0.4,"effects":{"motionBlur":0.5,"cursor":true},"transform":{"x":420,"y":110,"width":1600,"height":900,"scale":1,"rotation":0,"opacity":1,"radius":18},"keyframes":{"scale":[{"time":0,"value":1},{"time":5,"value":1.25}]},"crop":{"x":0,"y":0,"width":1,"height":1},"shadow":{"opacity":0.35,"blur":40,"offsetY":20},"mask":{"shape":"rounded","radius":16}},"##,
        r##"{"id":"webcam","kind":"webcam","start":1,"duration":8,"mediaId":"asset-webcam","crossfade":0.6,"transform":{"x":120,"y":700,"width":480,"height":270,"scale":1,"rotation":0,"opacity":1,"radius":24}}]}]}"##
    )).expect("performance fixture")
}
#[test]
fn scene_builder_does_not_allocate_in_steady_state() {
    let projects = [project(), perf_project()];
    let options = BuildSceneOptions::default();
    let mut builders: Vec<SceneBuilder> = projects
        .iter()
        .map(|project| SceneBuilder::new(project.canvas.width, project.canvas.height))
        .collect();
    for step in 0..32 {
        builders[0].build(&projects[0], f64::from(step) * 0.25, &options);
    }
    for frame in 0..60 {
        let scene = builders[1].build(&projects[1], 2.0 + f64::from(frame) / 60.0, &options);
        assert_eq!(scene.active_layers().len(), 2);
    }
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    COUNTING.store(true, Ordering::Relaxed);
    for step in 0..100 {
        let scene = builders[0].build(&projects[0], 4.5 + f64::from(step) * 0.03, &options);
        assert!(scene.layer_count <= scene.layers.len());
    }
    for frame in 0..300 {
        let scene = builders[1].build(&projects[1], 2.0 + f64::from(frame) / 60.0, &options);
        std::hint::black_box(scene);
    }
    COUNTING.store(false, Ordering::Relaxed);
    let allocated = ALLOCATIONS.load(Ordering::Relaxed) - before;
    assert_eq!(
        allocated, 0,
        "scene build allocated {allocated} times in steady state"
    );
}
