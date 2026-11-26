/* Encode a message, then hear it with the streaming listener.
 *
 *   cargo build --release -p robot-tones-ffi
 *   cc examples/c/hello.c -Icrates/robot-tones-ffi/include -Ltarget/release -lrobot_tones -lm -o hello
 *   LD_LIBRARY_PATH=target/release ./hello
 */
#include <stdio.h>
#include <string.h>

#include "robot_tones.h"

int main(void) {
    const uint32_t fs = 48000;
    size_t n = 0, m = 0;
    float *msg = rt_encode("Hello from C", "air", fs, &n);
    float *ack = rt_encode_control("ack", fs, &m);
    if (!msg || !ack) {
        fprintf(stderr, "encode failed\n");
        return 1;
    }
    printf("encoded %zu + %zu samples (%.2f s)\n", n, m, (double)(n + m) / fs);

    RtListener *ears = rt_listener_new(fs, NULL);
    int messages = 0, controls = 0;
    const float *parts[2] = {msg, ack};
    size_t lens[2] = {n, m};
    for (int p = 0; p < 3; p++) {
        char *events;
        if (p < 2) {
            for (size_t i = 0; i < lens[p]; i += 1024) {
                size_t len = lens[p] - i < 1024 ? lens[p] - i : 1024;
                events = rt_listener_push(ears, parts[p] + i, len);
                if (strcmp(events, "[]") != 0) printf("heard: %s\n", events);
                messages += strstr(events, "\"type\":\"message\"") != NULL;
                controls += strstr(events, "\"type\":\"control\"") != NULL;
                rt_free_string(events);
            }
        } else {
            events = rt_listener_flush(ears);
            if (strcmp(events, "[]") != 0) printf("heard: %s\n", events);
            messages += strstr(events, "\"type\":\"message\"") != NULL;
            controls += strstr(events, "\"type\":\"control\"") != NULL;
            rt_free_string(events);
        }
    }
    rt_listener_free(ears);

    RtStation *robot = rt_station_new(fs, "flash");
    int started = rt_station_send(robot, 0.0, "battery low");
    int busy = rt_station_send(robot, 0.1, "again");
    char *out;
    size_t sound_len = 0;
    while ((out = rt_station_poll(robot)) != NULL) {
        printf("station: %s\n", out);
        if (strcmp(out, "{\"type\":\"play\"}") == 0) rt_station_sound(robot, &sound_len);
        rt_free_string(out);
    }
    rt_station_free(robot);
    rt_free_samples(msg, n);
    rt_free_samples(ack, m);

    int ok = messages == 1 && controls == 1 && started == 0 && busy == 1 && sound_len > 0;
    printf("%s: %d message, %d control, send=%d then %d, sound %zu samples\n", ok ? "PASS" : "FAIL", messages,
           controls, started, busy, sound_len);
    return ok ? 0 : 1;
}
