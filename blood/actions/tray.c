#include "native.h"
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <stdlib.h>

typedef struct {
    CueQueue queue;
    HWND window;
    NOTIFYICONDATAW icon;
    HMENU menu;
    UINT restart;
    BOOL visible, registered[CUE_IDS];
} Tray;

static Tray *tray(uint64_t handle) {
    return (Tray *)(uintptr_t)handle;
}

static LRESULT CALLBACK receive(HWND window, UINT msg, WPARAM key, LPARAM data) {
    Tray *t = (Tray *)GetWindowLongPtrW(window, GWLP_USERDATA);
    if (!t) return DefWindowProcW(window, msg, key, data);
    if (msg == WM_HOTKEY && key < CUE_IDS && t->registered[key]) {
        cue_push(&t->queue, (uint32_t)key);
        return 0;
    }
    if (msg == t->icon.uCallbackMessage && (data == WM_LBUTTONUP || data == WM_RBUTTONUP)) {
        POINT p;
        if (t->menu && GetCursorPos(&p)) {
            SetForegroundWindow(window);
            UINT id = TrackPopupMenu(t->menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                                     p.x, p.y, 0, window, NULL);
            cue_push(&t->queue, id);
            PostMessageW(window, WM_NULL, 0, 0);
        }
        return 0;
    }
    if (t->restart && msg == t->restart) {
        t->visible = Shell_NotifyIconW(NIM_ADD, &t->icon);
        return 0;
    }
    return DefWindowProcW(window, msg, key, data);
}

uint64_t cue_actions_open(void) {
    WNDCLASSW wc = {.lpfnWndProc = receive, .hInstance = GetModuleHandleW(NULL), .lpszClassName = L"CueStatusHost"};
    if (!RegisterClassW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return 0;
    Tray *t = calloc(1, sizeof(*t));
    if (!t) return 0;
    t->window = CreateWindowExW(WS_EX_TOOLWINDOW, wc.lpszClassName, L"Cue", WS_POPUP,
                                0, 0, 0, 0, NULL, NULL, wc.hInstance, NULL);
    if (!t->window) { free(t); return 0; }
    t->restart = RegisterWindowMessageW(L"TaskbarCreated");
    t->icon = (NOTIFYICONDATAW){
        .cbSize = sizeof(t->icon), .hWnd = t->window, .uID = 1,
        .uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP, .uCallbackMessage = WM_APP + 1,
        .hIcon = LoadIconW(wc.hInstance, MAKEINTRESOURCEW(1)), .szTip = L"Cue"
    };
    if (!t->icon.hIcon) t->icon.hIcon = LoadIconW(NULL, MAKEINTRESOURCEW(32512));
    SetWindowLongPtrW(t->window, GWLP_USERDATA, (LONG_PTR)t);
    t->visible = Shell_NotifyIconW(NIM_ADD, &t->icon);
    return (uintptr_t)t;
}

void cue_actions_clear(uint64_t handle) {
    Tray *t = tray(handle);
    for (unsigned i = 1; i < CUE_IDS; ++i) {
        if (t->registered[i]) UnregisterHotKey(t->window, i);
        t->registered[i] = FALSE;
    }
}

int32_t cue_actions_bind(uint64_t handle, uint32_t id, uint32_t key, uint32_t mods) {
    Tray *t = tray(handle);
    if (!id || id >= CUE_IDS || t->registered[id]) return 0;
    t->registered[id] = RegisterHotKey(t->window, id, mods | MOD_NOREPEAT, key);
    return t->registered[id];
}

uint32_t cue_actions_poll(uint64_t handle) {
    Tray *t = tray(handle);
    MSG msg;
    while (!t->queue.count && PeekMessageW(&msg, t->window, 0, 0, PM_REMOVE)) {
        if (msg.message == WM_QUIT) { PostQuitMessage((int)msg.wParam); break; }
        DispatchMessageW(&msg);
    }
    return cue_pop(&t->queue);
}

void cue_actions_begin_menu(uint64_t handle) {
    Tray *t = tray(handle);
    if (t->menu) DestroyMenu(t->menu);
    t->menu = CreatePopupMenu();
}

void cue_actions_add(uint64_t handle, uint32_t id, const char *label, const char *key, uint32_t flags, int32_t enabled) {
    (void)key;
    (void)flags;
    HMENU menu = tray(handle)->menu;
    if (!id) { AppendMenuW(menu, MF_SEPARATOR, 0, NULL); return; }
    WCHAR title[128];
    if (MultiByteToWideChar(CP_UTF8, 0, label, -1, title, 128))
        AppendMenuW(menu, MF_STRING | (enabled ? MF_ENABLED : MF_GRAYED), id, title);
}

void cue_actions_publish(uint64_t handle) {
    Tray *t = tray(handle);
    if (!t->visible) t->visible = Shell_NotifyIconW(NIM_ADD, &t->icon);
}

int32_t cue_actions_visible(uint64_t handle) {
    return tray(handle)->visible;
}

void cue_actions_close(uint64_t handle) {
    Tray *t = tray(handle);
    cue_actions_clear(handle);
    Shell_NotifyIconW(NIM_DELETE, &t->icon);
    SetWindowLongPtrW(t->window, GWLP_USERDATA, 0);
    DestroyWindow(t->window);
    if (t->menu) DestroyMenu(t->menu);
    free(t);
}
