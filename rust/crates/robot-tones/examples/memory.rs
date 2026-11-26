//! Measures the heap a listener uses: at rest, and at its peak while reading messages.
//!
//!     cargo run --release --example memory

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use robot_tones::{encode, Controls, Listener, ListenerConfig, Voice};

struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let n = NOW.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(n, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

fn main() {
    for fs in [48000, 16000] {
        let mut sound = vec![0.0f32; fs as usize];
        for v in [Voice::Flash, Voice::Air, Voice::Calm] {
            sound.extend(encode("Robot 7 to base: battery 82%, all good.", v, fs).unwrap());
            sound.extend(vec![0.0f32; fs as usize]);
        }
        for (label, controls) in [("messages and controls", Controls::Listen), ("messages only", Controls::Ignore)] {
            let base = NOW.load(Ordering::Relaxed);
            PEAK.store(base, Ordering::Relaxed);
            let mut ears = Listener::with_config(fs, ListenerConfig::default().voices(&Voice::WEB).controls(controls));
            let at_rest = NOW.load(Ordering::Relaxed) - base;
            let mut heard = 0;
            for block in sound.chunks(1024) {
                heard += ears.push(block).len();
            }
            let peak = PEAK.load(Ordering::Relaxed) - base;
            println!(
                "{fs} Hz, {label:22}: {:5.2} MB at rest, {:5.2} MB at peak ({heard} events)",
                at_rest as f64 / 1e6,
                peak as f64 / 1e6
            );
            drop(ears);
        }
    }
}
