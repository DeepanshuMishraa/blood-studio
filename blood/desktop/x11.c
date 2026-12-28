#include "native.h"

#include <stdlib.h>
#include <xcb/randr.h>
#include <xcb/xcb.h>

typedef struct {
    xcb_connection_t *connection;
    xcb_screen_t *screen;
} Session;

static int connect_screen(Session *session) {
    int index = 0;
    xcb_connection_t *c = xcb_connect(NULL, &index);
    if (!xcb_connection_has_error(c)) {
        xcb_screen_iterator_t it = xcb_setup_roots_iterator(xcb_get_setup(c));
        while (it.rem && index-- > 0) xcb_screen_next(&it);
        if (it.rem) {
            *session = (Session){c, it.data};
            return 1;
        }
    }
    xcb_disconnect(c);
    return 0;
}

uint64_t cue_desktop_displays(CueDisplay *out, size_t capacity) {
    Session s;
    if (!connect_screen(&s)) return 0;
    xcb_connection_t *c = s.connection;
    xcb_screen_t *screen = s.screen;
    size_t count = 0;
    const xcb_query_extension_reply_t *ext = xcb_get_extension_data(c, &xcb_randr_id);
    xcb_randr_get_monitors_reply_t *reply = NULL;
    if (ext && ext->present) {
        reply = xcb_randr_get_monitors_reply(c, xcb_randr_get_monitors(c, screen->root, 1), NULL);
    }
    if (reply) {
        xcb_randr_monitor_info_iterator_t it = xcb_randr_get_monitors_monitors_iterator(reply);
        for (; it.rem && count < capacity; xcb_randr_monitor_info_next(&it)) {
            const xcb_randr_monitor_info_t *m = it.data;
            CueDisplay d = {m->name, m->width, m->height, m->x, m->y, 1.0f};
            cue_add_display(out, capacity, &count, d, m->primary);
        }
        free(reply);
    } else if (!xcb_connection_has_error(c)) {
        CueDisplay d = {screen->root, screen->width_in_pixels, screen->height_in_pixels, 0, 0, 1.0f};
        cue_add_display(out, capacity, &count, d, 1);
    }
    xcb_disconnect(c);
    return count;
}

int32_t cue_desktop_window(uint64_t id, CueDisplay *out) {
    Session s;
    if (!id || id > UINT32_MAX || !connect_screen(&s)) return 0;
    xcb_connection_t *c = s.connection;
    xcb_window_t w = (xcb_window_t)id;
    xcb_get_window_attributes_cookie_t attributes = xcb_get_window_attributes(c, w);
    xcb_get_geometry_cookie_t geometry = xcb_get_geometry(c, w);
    xcb_translate_coordinates_cookie_t origin = xcb_translate_coordinates(c, w, s.screen->root, 0, 0);
    xcb_get_window_attributes_reply_t *a = xcb_get_window_attributes_reply(c, attributes, NULL);
    xcb_get_geometry_reply_t *g = xcb_get_geometry_reply(c, geometry, NULL);
    xcb_translate_coordinates_reply_t *p = xcb_translate_coordinates_reply(c, origin, NULL);
    int ok = a && a->map_state == XCB_MAP_STATE_VIEWABLE && a->_class == XCB_WINDOW_CLASS_INPUT_OUTPUT
        && g && g->width && g->height && p && p->same_screen;
    if (ok) *out = (CueDisplay){w, g->width, g->height, p->dst_x, p->dst_y, 1.0f};
    free(a);
    free(g);
    free(p);
    xcb_disconnect(c);
    return ok;
}

uint64_t cue_desktop_open(void) {
    Session *s = malloc(sizeof(*s));
    if (!s || !connect_screen(s)) {
        free(s);
        return 0;
    }
    return (uintptr_t)s;
}

int32_t cue_desktop_read(uint64_t handle, CuePointer *out) {
    Session *s = (Session *)(uintptr_t)handle;
    xcb_connection_t *c = s->connection;
    xcb_query_pointer_reply_t *p = xcb_query_pointer_reply(c, xcb_query_pointer(c, s->screen->root), NULL);
    if (!p) return 0;
    int ok = p->same_screen;
    if (ok) {
        out->x = p->root_x;
        out->y = p->root_y;
        out->buttons = (p->mask & XCB_BUTTON_MASK_1 ? 1u : 0u)
                     | (p->mask & XCB_BUTTON_MASK_3 ? 2u : 0u);
    }
    free(p);
    return ok;
}

void cue_desktop_close(uint64_t handle) {
    Session *s = (Session *)(uintptr_t)handle;
    xcb_disconnect(s->connection);
    free(s);
}
