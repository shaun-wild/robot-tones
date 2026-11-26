/* robot_tones.h: send short text between robots as beeps.
 *
 * C interface to the robot-tones Rust library (crate robot-tones-ffi).
 * Link with -lrobot_tones (librobot_tones.so / .dylib / .a).
 *
 * Samples are mono float, -1..1, at any sample rate (44100 or 48000 typical).
 * Times ("now") are seconds on any clock that only goes forward.
 * Events come back as JSON text; free every returned string with
 * rt_free_string and every sample buffer from rt_encode* with rt_free_samples.
 * A handle must be used from one thread at a time.
 *
 * Voices: "sturdy", "quick", "flash", "zip", "chime", "air", "calm".
 */
#ifndef ROBOT_TONES_H
#define ROBOT_TONES_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RtListener RtListener;
typedef struct RtStation RtStation;

/* Sound making. Return NULL on bad arguments (unknown voice, text too long). */
float *rt_encode(const char *text, const char *voice, uint32_t fs, size_t *len);
float *rt_encode_control(const char *kind /* "ack" or "nack" */, uint32_t fs, size_t *len);
void rt_free_samples(float *samples, size_t len);
void rt_free_string(char *s);

/* Streaming listener. voices: comma-separated names, or NULL / "" for all.
 * push and flush return a JSON array of events, for example
 * [{"type":"message","text":"ok","voice":"flash",...},{"type":"control","kind":"ack",...}] */
RtListener *rt_listener_new(uint32_t fs, const char *voices);
void rt_listener_free(RtListener *l);
char *rt_listener_push(RtListener *l, const float *samples, size_t len);
char *rt_listener_flush(RtListener *l);

/* Station: listener + "got it" / "say again, slower" handshake.
 * Loop: feed microphone blocks with rt_station_push_audio, call rt_station_tick
 * now and then, and drain rt_station_poll until it returns NULL. When it returns
 * {"type":"play"}, play rt_station_sound() and call rt_station_played when done. */
RtStation *rt_station_new(uint32_t fs, const char *first_voice /* NULL = "air" */);
void rt_station_free(RtStation *s);
int rt_station_send(RtStation *s, double now, const char *text); /* 0 ok, 1 busy, 2 too long, -1 bad args */
void rt_station_push_audio(RtStation *s, double now, const float *samples, size_t len);
void rt_station_tick(RtStation *s, double now);
void rt_station_played(RtStation *s, double now);
char *rt_station_poll(RtStation *s);
const float *rt_station_sound(const RtStation *s, size_t *len);

#ifdef __cplusplus
}
#endif

#endif
