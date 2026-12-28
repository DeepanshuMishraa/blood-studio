#include "native.h"
#include <dlfcn.h>
#include <stdlib.h>
#include <xcb/xcb.h>

typedef void (*Callback)(void);
typedef void (*Position)(void *, int *, int *, int *, void *);

#define TRAY_API(X) \
    X(int, gtk_init_check, (int *, char ***)) \
    X(uint32_t, gtk_get_current_event_time, (void)) \
    X(void *, gtk_status_icon_new_from_icon_name, (const char *)) \
    X(void, gtk_status_icon_set_tooltip_text, (void *, const char *)) \
    X(void, gtk_status_icon_set_visible, (void *, int)) \
    X(int, gtk_status_icon_is_embedded, (void *)) \
    X(void, gtk_status_icon_position_menu, (void *, int *, int *, int *, void *)) \
    X(void *, gtk_menu_new, (void)) \
    X(void *, gtk_menu_item_new_with_label, (const char *)) \
    X(void *, gtk_separator_menu_item_new, (void)) \
    X(void, gtk_menu_shell_append, (void *, void *)) \
    X(void, gtk_menu_popup, (void *, void *, void *, Position, void *, unsigned, uint32_t)) \
    X(void, gtk_widget_set_sensitive, (void *, int)) \
    X(void, gtk_widget_show_all, (void *)) \
    X(void, gtk_widget_destroy, (void *)) \
    X(void *, g_object_ref_sink, (void *)) \
    X(void, g_object_unref, (void *)) \
    X(unsigned long, g_signal_connect_data, (void *, const char *, Callback, void *, void (*)(void *, void *), int)) \
    X(void, g_signal_handler_disconnect, (void *, unsigned long)) \
    X(int, g_main_context_iteration, (void *, int))

#define DECLARE(result, name, args) result (*name) args;
static struct { TRAY_API(DECLARE) } gtk;

static int load_gtk(void) {
    static void *library;
    if (library) return 1;
    void *lib = dlopen("libgtk-3.so.0", RTLD_NOW | RTLD_LOCAL);
    if (!lib) return 0;
#define LOAD(result, name, args) if (!(gtk.name = dlsym(lib, #name))) { dlclose(lib); return 0; }
    TRAY_API(LOAD)
    if (!gtk.gtk_init_check(NULL, NULL)) { dlclose(lib); return 0; }
    library = lib;
    return 1;
}

typedef struct {
    CueQueue *queue;
    uint32_t id;
    xcb_keycode_t code;
    uint16_t mods;
} Binding;

typedef struct {
    xcb_connection_t *connection;
    xcb_window_t root;
    CueQueue queue;
    Binding bindings[CUE_IDS];
    void *icon, *menu;
    unsigned long activate, popup;
} Host;

static Host *host(uint64_t handle) {
    return (Host *)(uintptr_t)handle;
}

static void popup(void *icon, unsigned button, uint32_t time, Host *h) {
    if (h->menu) gtk.gtk_menu_popup(h->menu, NULL, NULL, gtk.gtk_status_icon_position_menu, icon, button, time);
}

static void activate(void *icon, Host *h) {
    popup(icon, 1, gtk.gtk_get_current_event_time(), h);
}

static void pick(void *item, Binding *binding) {
    (void)item;
    cue_push(binding->queue, binding->id);
}

uint64_t cue_actions_open(void) {
    Host *h = calloc(1, sizeof(*h));
    if (!h) return 0;
    int screen = 0;
    h->connection = xcb_connect(NULL, &screen);
    if (xcb_connection_has_error(h->connection)) goto unavailable;
    xcb_screen_iterator_t it = xcb_setup_roots_iterator(xcb_get_setup(h->connection));
    while (it.rem && screen-- > 0) xcb_screen_next(&it);
    if (!it.rem) goto unavailable;
    h->root = it.data->root;
    if (load_gtk()) {
        h->icon = gtk.gtk_status_icon_new_from_icon_name("media-record");
        if (h->icon) {
            gtk.gtk_status_icon_set_tooltip_text(h->icon, "Cue");
            h->activate = gtk.g_signal_connect_data(h->icon, "activate", (Callback)activate, h, NULL, 0);
            h->popup = gtk.g_signal_connect_data(h->icon, "popup-menu", (Callback)popup, h, NULL, 0);
        }
    }
    return (uintptr_t)h;
unavailable:
    xcb_disconnect(h->connection);
    free(h);
    return 0;
}

static xcb_keycode_t keycode(xcb_connection_t *c, uint32_t sym) {
    const xcb_setup_t *setup = xcb_get_setup(c);
    int count = setup->max_keycode - setup->min_keycode + 1;
    xcb_get_keyboard_mapping_cookie_t req = xcb_get_keyboard_mapping(c, setup->min_keycode, count);
    xcb_get_keyboard_mapping_reply_t *map = xcb_get_keyboard_mapping_reply(c, req, NULL);
    if (!map) return 0;
    xcb_keysym_t *symbols = xcb_get_keyboard_mapping_keysyms(map);
    int n = xcb_get_keyboard_mapping_keysyms_length(map);
    xcb_keycode_t code = 0;
    for (int i = 0; i < count && i * map->keysyms_per_keycode < n; ++i) {
        if (symbols[i * map->keysyms_per_keycode] == sym) {
            code = setup->min_keycode + i;
            break;
        }
    }
    free(map);
    return code;
}

static const uint16_t locks[] = {0, XCB_MOD_MASK_LOCK, XCB_MOD_MASK_2, XCB_MOD_MASK_LOCK | XCB_MOD_MASK_2};

int32_t cue_actions_bind(uint64_t handle, uint32_t id, uint32_t key, uint32_t mods) {
    Host *h = host(handle);
    if (!id || id >= CUE_IDS || h->bindings[id].code) return 0;
    xcb_connection_t *c = h->connection;
    xcb_keycode_t code = keycode(c, key);
    if (!code) return 0;
    for (unsigned i = 0; i < 4; ++i) {
        xcb_void_cookie_t request = xcb_grab_key_checked(c, 0, h->root, mods | locks[i], code,
                                                         XCB_GRAB_MODE_ASYNC, XCB_GRAB_MODE_ASYNC);
        xcb_generic_error_t *error = xcb_request_check(c, request);
        if (error || xcb_connection_has_error(c)) {
            free(error);
            while (i) xcb_ungrab_key(c, code, h->root, mods | locks[--i]);
            xcb_flush(c);
            return 0;
        }
    }
    h->bindings[id].code = code;
    h->bindings[id].mods = mods;
    return 1;
}

void cue_actions_clear(uint64_t handle) {
    Host *h = host(handle);
    for (unsigned i = 1; i < CUE_IDS; ++i) {
        Binding *b = &h->bindings[i];
        if (!b->code) continue;
        for (unsigned l = 0; l < 4; ++l) xcb_ungrab_key(h->connection, b->code, h->root, b->mods | locks[l]);
        b->code = 0;
    }
    xcb_flush(h->connection);
}

uint32_t cue_actions_poll(uint64_t handle) {
    Host *h = host(handle);
    if (h->icon) {
        for (unsigned i = 0; i < 16 && gtk.g_main_context_iteration(NULL, 0); ++i) {}
    }
    xcb_generic_event_t *ev;
    while (!h->queue.count && (ev = xcb_poll_for_event(h->connection))) {
        if (ev->response_type == XCB_KEY_PRESS) {
            const xcb_key_press_event_t *k = (const xcb_key_press_event_t *)ev;
            uint16_t mods = k->state & (0xff & ~(XCB_MOD_MASK_LOCK | XCB_MOD_MASK_2));
            for (unsigned i = 1; i < CUE_IDS; ++i) {
                const Binding *b = &h->bindings[i];
                if (b->code && b->code == k->detail && b->mods == mods) { cue_push(&h->queue, i); break; }
            }
        }
        free(ev);
    }
    return cue_pop(&h->queue);
}

static void destroy_menu(Host *h) {
    if (!h->menu) return;
    gtk.gtk_widget_destroy(h->menu);
    gtk.g_object_unref(h->menu);
    h->menu = NULL;
}

void cue_actions_begin_menu(uint64_t handle) {
    Host *h = host(handle);
    if (!h->icon) return;
    destroy_menu(h);
    h->menu = gtk.g_object_ref_sink(gtk.gtk_menu_new());
}

void cue_actions_add(uint64_t handle, uint32_t id, const char *label, const char *key, uint32_t flags, int32_t enabled) {
    (void)key;
    (void)flags;
    Host *h = host(handle);
    if (!h->menu || id >= CUE_IDS) return;
    void *item = id ? gtk.gtk_menu_item_new_with_label(label) : gtk.gtk_separator_menu_item_new();
    if (id) {
        Binding *b = &h->bindings[id];
        b->queue = &h->queue;
        b->id = id;
        gtk.gtk_widget_set_sensitive(item, enabled);
        gtk.g_signal_connect_data(item, "activate", (Callback)pick, b, NULL, 0);
    }
    gtk.gtk_menu_shell_append(h->menu, item);
}

void cue_actions_publish(uint64_t handle) {
    Host *h = host(handle);
    if (h->menu) gtk.gtk_widget_show_all(h->menu);
}

int32_t cue_actions_visible(uint64_t handle) {
    Host *h = host(handle);
    return h->icon && gtk.gtk_status_icon_is_embedded(h->icon);
}

void cue_actions_close(uint64_t handle) {
    Host *h = host(handle);
    if (h->icon) {
        gtk.g_signal_handler_disconnect(h->icon, h->activate);
        gtk.g_signal_handler_disconnect(h->icon, h->popup);
        gtk.gtk_status_icon_set_visible(h->icon, 0);
        gtk.g_object_unref(h->icon);
    }
    destroy_menu(h);
    xcb_disconnect(h->connection);
    free(h);
}
