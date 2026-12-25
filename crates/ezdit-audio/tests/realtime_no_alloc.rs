//! Guards the realtime contract: the mixer must not touch the allocator while it renders.
//! The library crate forbids `unsafe`, so the counting allocator lives here in a test target. It
//! only counts on the thread that arms it, which keeps the measurement exact even if the test
//! harness runs other tests in parallel.
use ezdit_audio::mixer::{LoadedBuffer, MasterGain, Mixer, MixerCommand, MixerSegment};
use ezdit_audio::{AudioBuffer, AudioClock};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
struct CountingAllocator;
static ALLOCATOR_CALLS: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    static TRACKING: Cell<bool> = const { Cell::new(false) };
}
// SAFETY: every method forwards to the system allocator with the same layout; the thread-local
// check only reads a `Cell<bool>` and never allocates.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_if_tracking();
        // SAFETY: caller upholds the `GlobalAlloc` contract.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        count_if_tracking();
        // SAFETY: pointer and layout come from a matching system allocation.
        unsafe { System.dealloc(pointer, layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_if_tracking();
        // SAFETY: caller upholds the `GlobalAlloc` contract.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_if_tracking();
        // SAFETY: pointer and layout come from a matching system allocation.
        unsafe { System.realloc(pointer, layout, new_size) }
    }
}
#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;
fn count_if_tracking() {
    // `try_with` avoids initialising (and therefore allocating) a TLS slot lazily.
    let _ = TRACKING.try_with(|flag| {
        if flag.get() {
            ALLOCATOR_CALLS.fetch_add(1, Ordering::Relaxed);
        }
    });
}
fn arm() {
    ALLOCATOR_CALLS.store(0, Ordering::Relaxed);
    TRACKING.with(|flag| flag.set(true));
}
fn disarm() -> usize {
    TRACKING.with(|flag| flag.set(false));
    ALLOCATOR_CALLS.load(Ordering::Relaxed)
}
#[test]
fn mixer_renders_without_allocating() {
    let (mut commands, command_rx) = rtrb::RingBuffer::new(16);
    let (retired, _retired_rx) = rtrb::RingBuffer::new(4);
    let clock = AudioClock::new(48_000);
    let master = MasterGain::new(1.0);
    let mut mixer = Mixer::new(command_rx, retired, clock.clone(), master, 48_000, 2);
    clock.start(0.0);
    commands
        .push(MixerCommand::LoadBuffer(LoadedBuffer {
            slot: 0,
            start: 0.0,
            buffer: AudioBuffer {
                sample_rate: 48_000,
                channels: 2,
                samples: vec![0.25; 48_000 * 2 * 4],
            },
        }))
        .expect("command queue has room");
    let mut segment = MixerSegment {
        id: 1,
        start: 0.0,
        end: 4.0,
        source_in: 0.0,
        buffer: 0,
        ..MixerSegment::default()
    };
    segment.set_envelope(&[ezdit_audio::plan::GainPoint {
        time: 0.0,
        gain: 0.5,
    }]);
    commands
        .push(MixerCommand::AddSegment(segment))
        .expect("command queue has room");
    // Warm up: drain the commands and grow nothing that the measured loop needs.
    let mut block = vec![0.0_f32; 512 * 2];
    mixer.process(&mut block);
    assert_eq!(mixer.segment_count(), 1);
    arm();
    for _ in 0..128 {
        mixer.process(&mut block);
    }
    let allocations = disarm();
    assert_eq!(allocations, 0, "the realtime mixer must not allocate");
    assert!(block.iter().all(|sample| (*sample - 0.125).abs() < 1e-6));
}
