#ifndef SF_WINDOW_H
#define SF_WINDOW_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Event types returned by sf_win_poll_event (legacy 4-output API, preserved for compatibility)
enum {
    SF_WIN_EV_NONE   = 0,
    SF_WIN_EV_CLOSE  = 1,
    SF_WIN_EV_RESIZE = 2, // a = width, b = height
    SF_WIN_EV_CLICK  = 3, // a = x, b = y, c = button
    SF_WIN_EV_MOVE   = 4, // a = x, b = y
    SF_WIN_EV_KEY    = 5, // a = keysym, b = mods (1=Shift, 2=Ctrl, 4=Alt)
};

// Extended event types returned by sf_win_poll_event_ex
enum {
    SF_WIN_EV_EX_NONE       = 0,
    SF_WIN_EV_EX_CLOSE      = 1,
    SF_WIN_EV_EX_RESIZE     = 2, // a = width, b = height
    SF_WIN_EV_EX_MOUSE_DOWN = 3, // a = x, b = y, c = button, d = mods
    SF_WIN_EV_EX_MOUSE_UP   = 4, // a = x, b = y, c = button, d = mods
    SF_WIN_EV_EX_MOUSE_MOVE = 5, // a = x, b = y, c = btn_mask, d = mods
    SF_WIN_EV_EX_SCROLL     = 6, // a = x, b = y, c = dx, d = dy
    SF_WIN_EV_EX_KEY_DOWN   = 7, // a = keysym, b = mods, c = unicode_char, d = 0
    SF_WIN_EV_EX_KEY_UP     = 8, // a = keysym, b = mods, c = 0, d = 0
};

// Cursor kinds for sf_win_set_cursor
enum {
    SF_WIN_CURSOR_DEFAULT   = 0,
    SF_WIN_CURSOR_POINTER   = 1,
    SF_WIN_CURSOR_EW_RESIZE = 2,
    SF_WIN_CURSOR_NS_RESIZE = 3,
    SF_WIN_CURSOR_MOVE      = 4,
    SF_WIN_CURSOR_TEXT      = 5,
};

// File dialog modes for sf_win_file_dialog
enum {
    SF_WIN_DLG_OPEN_MEDIA    = 0,
    SF_WIN_DLG_SAVE_EXPORT   = 1,
    SF_WIN_DLG_SELECT_FOLDER = 2,
};

// Probes whether a native display server is reachable. Returns 1 if available, 0 otherwise.
int32_t sf_win_probe_display(void);

// Opens a native window with the requested title and size. Returns opaque handle, or 0 on error.
uint64_t sf_win_open(const char *title, uint32_t w, uint32_t h);

// Presents tightly packed RGBA8 pixels (w * h * 4 bytes) using MIT-SHM when available,
// falling back automatically to XCreateImage/XPutImage. Returns 1 on success, 0 on failure.
int32_t sf_win_present_rgba(uint64_t handle, const uint8_t *rgba, uint32_t w, uint32_t h);

// Pumps one pending window event without blocking (legacy API). Returns event type (0 = none).
int32_t sf_win_poll_event(
    uint64_t handle,
    int32_t *out_type,
    int32_t *out_a,
    int32_t *out_b,
    int32_t *out_c
);

// Pumps one pending extended window event without blocking. Returns SF_WIN_EV_EX_* (0 = none).
int32_t sf_win_poll_event_ex(
    uint64_t handle,
    int32_t *out_type,
    int32_t *out_a,
    int32_t *out_b,
    int32_t *out_c,
    int32_t *out_d
);

// Sets the active cursor shape on the window.
void sf_win_set_cursor(uint64_t handle, int32_t kind);

// Returns monotonic clock time in milliseconds.
double sf_win_now_ms(void);

// Sleeps for the specified duration in milliseconds.
void sf_win_sleep_ms(uint32_t ms);

// Opens a native file dialog via zenity. Writes UTF-8 path (NUL-terminated if max_len > 0)
// into out_path and returns byte length, or 0 if cancelled / unavailable.
int32_t sf_win_file_dialog(
    int32_t mode,
    const char *title,
    const char *default_name,
    uint8_t *out_path,
    size_t max_len
);

// Opens a path or URL with the desktop default handler (xdg-open, detached).
// Returns 1 on dispatch success, 0 on failure.
int32_t sf_win_open_path(const char *path);

// Closes the window and releases all associated resources.
void sf_win_close(uint64_t handle);

#ifdef __cplusplus
}
#endif

#endif // SF_WINDOW_H
