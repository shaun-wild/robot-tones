//! C ABI for robot tones, for C, C++, Swift, Kotlin/JNI, Python ctypes and so on.
//!
//! The header is `include/robot_tones.h`. Every function is safe to call
//! with null pointers (it then does nothing or returns null/an error).
//! Events come back as JSON text, freed with `rt_free_string`. A Rust panic
//! cannot cross into C: it aborts the program instead.

use std::ffi::{c_char, c_int, CStr, CString};
use std::ptr;

use robot_tones::talk::{SendError, Station, StationOutput, TalkConfig};
use robot_tones::{Control, Event, Listener, ListenerConfig, Voice};

/// A streaming listener, made by `rt_listener_new`.
pub struct RtListener(Listener);

/// A robot's ears and mouth with the handshake, made by `rt_station_new`.
pub struct RtStation {
    inner: Station,
    sound: Vec<f32>,
}

unsafe fn text<'a>(p: *const c_char) -> Option<&'a str> {
    if p.is_null() {
        return None;
    }
    // SAFETY: the caller promises a NUL-terminated string that outlives this call.
    unsafe { CStr::from_ptr(p) }.to_str().ok()
}

unsafe fn samples<'a>(p: *const f32, len: usize) -> &'a [f32] {
    if p.is_null() || len == 0 {
        return &[];
    }
    // SAFETY: the caller promises `len` readable floats at `p`.
    unsafe { std::slice::from_raw_parts(p, len) }
}

fn c_string(s: String) -> *mut c_char {
    CString::new(s).map_or(ptr::null_mut(), CString::into_raw)
}

fn hand_out(v: Vec<f32>, len: *mut usize) -> *mut f32 {
    let boxed = v.into_boxed_slice();
    if !len.is_null() {
        // SAFETY: checked non-null; the caller passes a writable size_t.
        unsafe { *len = boxed.len() };
    }
    Box::into_raw(boxed) as *mut f32
}

fn events_json(events: &[Event]) -> *mut c_char {
    let parts: Vec<String> = events.iter().map(Event::to_json).collect();
    c_string(format!("[{}]", parts.join(",")))
}

/// Encodes `text` in `voice` (e.g. "air") at `fs` Hz; returns samples and writes their count to `len`.
///
/// Returns null for an unknown voice or a text too long to send. Free the
/// samples with `rt_free_samples`.
///
/// # Safety
///
/// `text` and `voice` must be NUL-terminated UTF-8 strings; `len` must be
/// null or point to a writable `size_t`.
#[no_mangle]
pub unsafe extern "C" fn rt_encode(text: *const c_char, voice: *const c_char, fs: u32, len: *mut usize) -> *mut f32 {
    let (Some(t), Some(v)) = (unsafe { self::text(text) }, unsafe { self::text(voice) }) else {
        return ptr::null_mut();
    };
    let Some(v) = Voice::from_name(v) else { return ptr::null_mut() };
    match robot_tones::encode(t, v, fs) {
        Ok(x) => hand_out(x, len),
        Err(_) => ptr::null_mut(),
    }
}

/// Encodes "ack" ("got it") or "nack" ("say again, slower") at `fs` Hz.
///
/// Returns null for any other `kind`. Free with `rt_free_samples`.
///
/// # Safety
///
/// `kind` must be a NUL-terminated string; `len` null or writable.
#[no_mangle]
pub unsafe extern "C" fn rt_encode_control(kind: *const c_char, fs: u32, len: *mut usize) -> *mut f32 {
    let Some(kind) = (unsafe { text(kind) }).and_then(Control::from_name) else { return ptr::null_mut() };
    hand_out(kind.encode(fs), len)
}

/// Frees samples from `rt_encode` or `rt_encode_control`.
///
/// # Safety
///
/// `p` and `len` must come from one of those calls, and be freed once.
#[no_mangle]
pub unsafe extern "C" fn rt_free_samples(p: *mut f32, len: usize) {
    if !p.is_null() {
        // SAFETY: `p`/`len` came from `hand_out`, which leaked a boxed slice of this length.
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(p, len)) });
    }
}

/// Frees a string returned by this library.
///
/// # Safety
///
/// `s` must come from this library and be freed once.
#[no_mangle]
pub unsafe extern "C" fn rt_free_string(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: `s` came from `CString::into_raw`.
        drop(unsafe { CString::from_raw(s) });
    }
}

/// Creates a listener for `fs` Hz; `voices` is a comma-separated list, or null/"" for every voice.
///
/// Returns null if a voice name is unknown. Free with `rt_listener_free`.
///
/// # Safety
///
/// `voices` must be null or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rt_listener_new(fs: u32, voices: *const c_char) -> *mut RtListener {
    if fs == 0 {
        return ptr::null_mut();
    }
    let mut config = ListenerConfig::default();
    if let Some(list) = unsafe { text(voices) }.filter(|s| !s.trim().is_empty()) {
        let Some(vs) = list.split(',').map(|v| Voice::from_name(v.trim())).collect::<Option<Vec<_>>>() else {
            return ptr::null_mut();
        };
        config = config.voices(&vs);
    }
    Box::into_raw(Box::new(RtListener(Listener::with_config(fs, config))))
}

/// Frees a listener.
///
/// # Safety
///
/// `l` must come from `rt_listener_new` and be freed once.
#[no_mangle]
pub unsafe extern "C" fn rt_listener_free(l: *mut RtListener) {
    if !l.is_null() {
        // SAFETY: `l` came from `Box::into_raw` in `rt_listener_new`.
        drop(unsafe { Box::from_raw(l) });
    }
}

/// Feeds `len` samples in; returns what was heard as a JSON array (free with `rt_free_string`).
///
/// # Safety
///
/// `l` must be a live listener; `p` must point to `len` floats.
#[no_mangle]
pub unsafe extern "C" fn rt_listener_push(l: *mut RtListener, p: *const f32, len: usize) -> *mut c_char {
    // SAFETY: the caller passes a live listener, used from one thread at a time.
    let Some(l) = (unsafe { l.as_mut() }) else { return ptr::null_mut() };
    events_json(&l.0.push(unsafe { samples(p, len) }))
}

/// Ends the recording; returns the last events as a JSON array (free with `rt_free_string`).
///
/// # Safety
///
/// `l` must be a live listener.
#[no_mangle]
pub unsafe extern "C" fn rt_listener_flush(l: *mut RtListener) -> *mut c_char {
    // SAFETY: as in `rt_listener_push`.
    let Some(l) = (unsafe { l.as_mut() }) else { return ptr::null_mut() };
    events_json(&l.0.flush())
}

/// Creates a station for `fs` Hz that sends in `first_voice` first (null means "air").
///
/// Returns null if the voice is unknown. Free with `rt_station_free`.
///
/// # Safety
///
/// `first_voice` must be null or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn rt_station_new(fs: u32, first_voice: *const c_char) -> *mut RtStation {
    let voice = match unsafe { text(first_voice) } {
        None => Voice::Air,
        Some(name) => match Voice::from_name(name) {
            Some(v) => v,
            None => return ptr::null_mut(),
        },
    };
    if fs == 0 {
        return ptr::null_mut();
    }
    let config = TalkConfig { first_voice: voice, ..TalkConfig::default() };
    Box::into_raw(Box::new(RtStation { inner: Station::new(fs, config), sound: Vec::new() }))
}

/// Frees a station.
///
/// # Safety
///
/// `s` must come from `rt_station_new` and be freed once.
#[no_mangle]
pub unsafe extern "C" fn rt_station_free(s: *mut RtStation) {
    if !s.is_null() {
        // SAFETY: `s` came from `Box::into_raw` in `rt_station_new`.
        drop(unsafe { Box::from_raw(s) });
    }
}

/// Starts sending `text`; `now` is seconds on any steady clock.
///
/// Returns 0 when started, 1 if a message is still being sent, 2 if the
/// text is too long, -1 for bad arguments.
///
/// # Safety
///
/// `s` must be a live station; `text` a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn rt_station_send(s: *mut RtStation, now: f64, text: *const c_char) -> c_int {
    // SAFETY: the caller passes a live station, used from one thread at a time.
    let (Some(s), Some(t)) = (unsafe { s.as_mut() }, unsafe { self::text(text) }) else { return -1 };
    match s.inner.send(now, t) {
        Ok(()) => 0,
        Err(SendError::Busy) => 1,
        Err(SendError::TooLong(_)) => 2,
    }
}

/// Feeds microphone samples in; `now` is the time at the end of the block.
///
/// # Safety
///
/// `s` must be a live station; `p` must point to `len` floats.
#[no_mangle]
pub unsafe extern "C" fn rt_station_push_audio(s: *mut RtStation, now: f64, p: *const f32, len: usize) {
    // SAFETY: as in `rt_station_send`.
    if let Some(s) = unsafe { s.as_mut() } {
        s.inner.push_audio(now, unsafe { samples(p, len) });
    }
}

/// Lets timers run (call every 10-50 ms, or when `now` passes a deadline).
///
/// # Safety
///
/// `s` must be a live station.
#[no_mangle]
pub unsafe extern "C" fn rt_station_tick(s: *mut RtStation, now: f64) {
    // SAFETY: as in `rt_station_send`.
    if let Some(s) = unsafe { s.as_mut() } {
        s.inner.tick(now);
    }
}

/// Says the last sound handed out has finished playing.
///
/// # Safety
///
/// `s` must be a live station.
#[no_mangle]
pub unsafe extern "C" fn rt_station_played(s: *mut RtStation, now: f64) {
    // SAFETY: as in `rt_station_send`.
    if let Some(s) = unsafe { s.as_mut() } {
        s.inner.played(now);
    }
}

/// Returns the next output as JSON (free with `rt_free_string`), or null when there is none.
///
/// `{"type":"play"}` means: play `rt_station_sound` now, then call
/// `rt_station_played` when it ends. Anything else is an event.
///
/// # Safety
///
/// `s` must be a live station.
#[no_mangle]
pub unsafe extern "C" fn rt_station_poll(s: *mut RtStation) -> *mut c_char {
    // SAFETY: as in `rt_station_send`.
    let Some(s) = (unsafe { s.as_mut() }) else { return ptr::null_mut() };
    match s.inner.poll() {
        None => ptr::null_mut(),
        Some(StationOutput::Play(x)) => {
            s.sound = x;
            c_string(String::from(r#"{"type":"play"}"#))
        }
        Some(StationOutput::Event(e)) => c_string(e.to_json()),
    }
}

/// Returns the samples of the last `play` output and writes their count to `len`.
///
/// The pointer stays valid until the next `rt_station_poll` or `rt_station_free`.
///
/// # Safety
///
/// `s` must be a live station; `len` null or writable.
#[no_mangle]
pub unsafe extern "C" fn rt_station_sound(s: *const RtStation, len: *mut usize) -> *const f32 {
    // SAFETY: as in `rt_station_send`.
    let Some(s) = (unsafe { s.as_ref() }) else { return ptr::null() };
    if !len.is_null() {
        // SAFETY: checked non-null.
        unsafe { *len = s.sound.len() };
    }
    s.sound.as_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_through_the_c_functions() {
        unsafe {
            let mut n = 0;
            let x = rt_encode(c"ok".as_ptr(), c"flash".as_ptr(), 48000, &mut n);
            assert!(!x.is_null() && n > 1000);
            let l = rt_listener_new(48000, c"flash, air".as_ptr());
            let a = rt_listener_push(l, x, n);
            let b = rt_listener_flush(l);
            let all = format!("{}{}", CStr::from_ptr(a).to_str().unwrap(), CStr::from_ptr(b).to_str().unwrap());
            assert!(all.contains(r#""text":"ok""#), "{all}");
            rt_free_string(a);
            rt_free_string(b);
            rt_listener_free(l);
            rt_free_samples(x, n);
        }
    }

    #[test]
    fn bad_arguments_give_null_not_a_crash() {
        unsafe {
            assert!(rt_encode(ptr::null(), c"air".as_ptr(), 48000, ptr::null_mut()).is_null());
            assert!(rt_encode(c"hi".as_ptr(), c"modem".as_ptr(), 48000, ptr::null_mut()).is_null());
            assert!(rt_encode_control(c"maybe".as_ptr(), 48000, ptr::null_mut()).is_null());
            assert!(rt_listener_new(48000, c"air,nope".as_ptr()).is_null());
            assert!(rt_station_new(48000, c"nope".as_ptr()).is_null());
            assert_eq!(rt_station_send(ptr::null_mut(), 0.0, c"x".as_ptr()), -1);
            assert!(rt_listener_push(ptr::null_mut(), ptr::null(), 0).is_null());
            rt_free_string(ptr::null_mut());
            rt_listener_free(ptr::null_mut());
        }
    }
}
