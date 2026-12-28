#pragma once

#include <stdint.h>

enum { CUE_IDS = 32, CUE_EVENTS = 64 };
typedef struct {
    uint32_t events[CUE_EVENTS], next, count;
} CueQueue;

static inline void cue_push(CueQueue *q, uint32_t id) {
    if (id && id < CUE_IDS && q->count < CUE_EVENTS) {
        q->events[(q->next + q->count++) % CUE_EVENTS] = id;
    }
}

static inline uint32_t cue_pop(CueQueue *q) {
    if (!q->count) return 0;
    uint32_t id = q->events[q->next];
    q->next = (q->next + 1) % CUE_EVENTS;
    --q->count;
    return id;
}

uint64_t cue_actions_open(void);
void cue_actions_close(uint64_t handle);
void cue_actions_clear(uint64_t handle);
int32_t cue_actions_bind(uint64_t handle, uint32_t id, uint32_t key, uint32_t mods);
uint32_t cue_actions_poll(uint64_t handle);
void cue_actions_begin_menu(uint64_t handle);
void cue_actions_add(uint64_t handle, uint32_t id, const char *label, const char *key, uint32_t flags, int32_t enabled);
void cue_actions_publish(uint64_t handle);
int32_t cue_actions_visible(uint64_t handle);
