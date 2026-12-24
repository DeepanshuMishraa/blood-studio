#pragma once

#include <stddef.h>
#include <stdint.h>

typedef struct {
    uint32_t id;
    float width, height, x, y, scale;
} CueDisplay;

typedef struct {
    int32_t x, y;
    uint32_t buttons;
} CuePointer;

uint64_t cue_desktop_displays(CueDisplay *out, size_t capacity);
int32_t cue_desktop_window(uint64_t id, CueDisplay *out);
uint64_t cue_desktop_open(void);
int32_t cue_desktop_read(uint64_t handle, CuePointer *out);
void cue_desktop_close(uint64_t handle);
int32_t cue_desktop_stdin_ready(int32_t timeout_ms);

static inline void cue_add_display(CueDisplay *out, size_t capacity, size_t *count,
                                   CueDisplay display, int primary) {
    if (display.width <= 0 || display.height <= 0 || *count >= capacity) return;
    if (primary && *count) {
        out[*count] = out[0];
        out[0] = display;
    } else {
        out[*count] = display;
    }
    ++*count;
}
