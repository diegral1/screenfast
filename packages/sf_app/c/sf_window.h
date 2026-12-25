#ifndef SF_WINDOW_H
#define SF_WINDOW_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Event types returned by sf_win_poll_event
enum {
    SF_WIN_EV_NONE   = 0,
    SF_WIN_EV_CLOSE  = 1,
    SF_WIN_EV_RESIZE = 2, // a = width, b = height
    SF_WIN_EV_CLICK  = 3, // a = x, b = y, c = button
    SF_WIN_EV_MOVE   = 4, // a = x, b = y
    SF_WIN_EV_KEY    = 5, // a = keysym, b = mods (1=Shift, 2=Ctrl, 4=Alt)
};

// Probes whether a native display server is reachable. Returns 1 if available, 0 otherwise.
int32_t sf_win_probe_display(void);

// Opens a native window with the requested title and size. Returns opaque handle, or 0 on error.
uint64_t sf_win_open(const char *title, uint32_t w, uint32_t h);

// Presents tightly packed RGBA8 pixels (w * h * 4 bytes) using a cached XImage buffer.
// Returns 1 on success, 0 on failure.
int32_t sf_win_present_rgba(uint64_t handle, const uint8_t *rgba, uint32_t w, uint32_t h);

// Pumps one pending window event without blocking. Returns the event type (0 = none).
int32_t sf_win_poll_event(
    uint64_t handle,
    int32_t *out_type,
    int32_t *out_a,
    int32_t *out_b,
    int32_t *out_c
);

// Closes the window and releases all associated resources.
void sf_win_close(uint64_t handle);

#ifdef __cplusplus
}
#endif

#endif // SF_WINDOW_H
