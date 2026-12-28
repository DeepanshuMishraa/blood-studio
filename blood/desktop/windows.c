#include "native.h"

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dwmapi.h>
#include <shellscalingapi.h>

typedef struct {
    CueDisplay *out;
    size_t capacity, count;
} Monitors;

static float monitor_scale(HMONITOR monitor) {
    UINT x = 0, y = 0;
    if (!monitor || FAILED(GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &x, &y))) return 0;
    return x / 96.0f;
}

static CueDisplay bounds(uint32_t id, RECT r, float scale) {
    return (CueDisplay){id, r.right - r.left, r.bottom - r.top, r.left, r.top, scale};
}

static BOOL CALLBACK add_monitor(HMONITOR monitor, HDC dc, LPRECT rect, LPARAM data) {
    (void)dc;
    (void)rect;
    Monitors *list = (Monitors *)data;
    MONITORINFO info = {.cbSize = sizeof(info)};
    float scale = monitor_scale(monitor);
    if (scale > 0 && GetMonitorInfoW(monitor, &info)) {
        CueDisplay d = bounds(HandleToULong(monitor), info.rcMonitor, scale);
        cue_add_display(list->out, list->capacity, &list->count, d, info.dwFlags & MONITORINFOF_PRIMARY);
    }
    return TRUE;
}

uint64_t cue_desktop_displays(CueDisplay *out, size_t capacity) {
    DPI_AWARENESS_CONTEXT previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (!previous) return 0;
    Monitors list = {out, capacity, 0};
    BOOL ok = EnumDisplayMonitors(NULL, NULL, add_monitor, (LPARAM)&list);
    SetThreadDpiAwarenessContext(previous);
    return ok ? list.count : 0;
}

int32_t cue_desktop_window(uint64_t id, CueDisplay *out) {
    HWND window = (HWND)(uintptr_t)id;
    if (!window || !IsWindowVisible(window) || IsIconic(window)) return 0;
    DPI_AWARENESS_CONTEXT previous = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    if (!previous) return 0;
    RECT r;
    float scale = monitor_scale(MonitorFromWindow(window, MONITOR_DEFAULTTONULL));
    int ok = scale > 0 && (SUCCEEDED(DwmGetWindowAttribute(window, DWMWA_EXTENDED_FRAME_BOUNDS, &r, sizeof(r)))
        || GetWindowRect(window, &r)) && r.right > r.left && r.bottom > r.top;
    if (ok) *out = bounds(HandleToULong(window), r, scale);
    SetThreadDpiAwarenessContext(previous);
    return ok;
}

uint64_t cue_desktop_open(void) {
    return (uintptr_t)OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS);
}

int32_t cue_desktop_read(uint64_t handle, CuePointer *out) {
    POINT p;
    if (!handle || !GetPhysicalCursorPos(&p)) return 0;
    out->x = p.x;
    out->y = p.y;
    out->buttons = (GetAsyncKeyState(VK_LBUTTON) & 0x8000 ? 1u : 0u)
                 | (GetAsyncKeyState(VK_RBUTTON) & 0x8000 ? 2u : 0u);
    return 1;
}

void cue_desktop_close(uint64_t handle) {
    CloseDesktop((HDESK)(uintptr_t)handle);
}

int32_t cue_desktop_stdin_ready(int32_t timeout_ms) {
    (void)timeout_ms;
    HANDLE input = GetStdHandle(STD_INPUT_HANDLE);
    DWORD bytes = 0;
    return !PeekNamedPipe(input, NULL, 0, NULL, &bytes, NULL) || bytes != 0;
}
