#include "sf_window.h"

#include <stdlib.h>
#include <string.h>

#ifdef __linux__

#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/keysym.h>

typedef struct SfWindow {
    Display *display;
    int screen;
    Window window;
    GC gc;
    Visual *visual;
    int depth;
    Atom wm_delete;
    Atom wm_name;
    Atom utf8_string;

    XImage *image;
    uint8_t *pixel_buf;
    uint32_t buf_w;
    uint32_t buf_h;
    uint32_t win_w;
    uint32_t win_h;

    int r_shift;
    int g_shift;
    int b_shift;
    int is_bgra_fast;
    int closed;
} SfWindow;

static int mask_shift(unsigned long mask) {
    int shift = 0;
    if (mask == 0) {
        return 0;
    }
    while ((mask & 1UL) == 0UL && shift < 32) {
        mask >>= 1;
        shift++;
    }
    return shift;
}

static void free_image_cache(SfWindow *win) {
    if (win->image != NULL) {
        win->image->data = NULL;
        XDestroyImage(win->image);
        win->image = NULL;
    }
    if (win->pixel_buf != NULL) {
        free(win->pixel_buf);
        win->pixel_buf = NULL;
    }
    win->buf_w = 0;
    win->buf_h = 0;
}

static int ensure_image_cache(SfWindow *win, uint32_t w, uint32_t h) {
    if (win->image != NULL && win->buf_w == w && win->buf_h == h) {
        return 1;
    }
    free_image_cache(win);
    if (w == 0 || h == 0) {
        return 0;
    }
    size_t row_bytes = (size_t)w * 4u;
    if ((size_t)h > SIZE_MAX / row_bytes) {
        return 0;
    }
    size_t total_bytes = row_bytes * (size_t)h;
    uint8_t *buf = (uint8_t *)malloc(total_bytes);
    if (buf == NULL) {
        return 0;
    }
    XImage *img = XCreateImage(
        win->display,
        win->visual,
        (unsigned int)win->depth,
        ZPixmap,
        0,
        (char *)buf,
        w,
        h,
        32,
        (int)row_bytes
    );
    if (img == NULL) {
        free(buf);
        return 0;
    }
    win->pixel_buf = buf;
    win->image = img;
    win->buf_w = w;
    win->buf_h = h;
    return 1;
}

int32_t sf_win_probe_display(void) {
    const char *env = getenv("DISPLAY");
    if (env == NULL || env[0] == '\0') {
        return 0;
    }
    Display *dpy = XOpenDisplay(NULL);
    if (dpy == NULL) {
        return 0;
    }
    XCloseDisplay(dpy);
    return 1;
}

uint64_t sf_win_open(const char *title, uint32_t w, uint32_t h) {
    if (w == 0) {
        w = 1280;
    }
    if (h == 0) {
        h = 800;
    }
    Display *dpy = XOpenDisplay(NULL);
    if (dpy == NULL) {
        return 0;
    }
    int screen = DefaultScreen(dpy);
    Visual *visual = DefaultVisual(dpy, screen);
    int depth = DefaultDepth(dpy, screen);
    Window root = RootWindow(dpy, screen);

    unsigned long bg = 0x000b0d12UL;
    XSetWindowAttributes attrs;
    memset(&attrs, 0, sizeof(attrs));
    attrs.background_pixel = bg;
    attrs.border_pixel = bg;
    attrs.event_mask = KeyPressMask
        | ButtonPressMask
        | ButtonReleaseMask
        | PointerMotionMask
        | StructureNotifyMask
        | ExposureMask;

    Window window = XCreateWindow(
        dpy,
        root,
        0, 0,
        w, h,
        0,
        CopyFromParent,
        InputOutput,
        CopyFromParent,
        CWBackPixel | CWBorderPixel | CWEventMask,
        &attrs
    );
    if (window == 0) {
        XCloseDisplay(dpy);
        return 0;
    }

    SfWindow *win = (SfWindow *)calloc(1, sizeof(SfWindow));
    if (win == NULL) {
        XDestroyWindow(dpy, window);
        XCloseDisplay(dpy);
        return 0;
    }

    win->display = dpy;
    win->screen = screen;
    win->window = window;
    win->visual = visual;
    win->depth = depth;
    win->gc = XCreateGC(dpy, window, 0, NULL);
    win->win_w = w;
    win->win_h = h;
    win->r_shift = mask_shift(visual->red_mask);
    win->g_shift = mask_shift(visual->green_mask);
    win->b_shift = mask_shift(visual->blue_mask);
    win->is_bgra_fast = (win->r_shift == 16 && win->g_shift == 8 && win->b_shift == 0) ? 1 : 0;

    win->wm_delete = XInternAtom(dpy, "WM_DELETE_WINDOW", False);
    win->wm_name = XInternAtom(dpy, "_NET_WM_NAME", False);
    win->utf8_string = XInternAtom(dpy, "UTF8_STRING", False);
    XSetWMProtocols(dpy, window, &win->wm_delete, 1);

    const char *label = (title != NULL && title[0] != '\0') ? title : "ScreenFast";
    XStoreName(dpy, window, label);
    XChangeProperty(
        dpy,
        window,
        win->wm_name,
        win->utf8_string,
        8,
        PropModeReplace,
        (const unsigned char *)label,
        (int)strlen(label)
    );

    if (!ensure_image_cache(win, w, h)) {
        sf_win_close((uint64_t)(uintptr_t)win);
        return 0;
    }

    XMapWindow(dpy, window);
    XFlush(dpy);
    return (uint64_t)(uintptr_t)win;
}

int32_t sf_win_present_rgba(uint64_t handle, const uint8_t *rgba, uint32_t w, uint32_t h) {
    if (handle == 0 || rgba == NULL || w == 0 || h == 0) {
        return 0;
    }
    SfWindow *win = (SfWindow *)(uintptr_t)handle;
    if (win->closed || win->display == NULL) {
        return 0;
    }
    if (!ensure_image_cache(win, w, h)) {
        return 0;
    }

    size_t count = (size_t)w * (size_t)h;
    uint8_t *dst = win->pixel_buf;
    if (win->is_bgra_fast) {
        for (size_t i = 0; i < count; i++) {
            size_t o = i * 4u;
            dst[o + 0] = rgba[o + 2];
            dst[o + 1] = rgba[o + 1];
            dst[o + 2] = rgba[o + 0];
            dst[o + 3] = 0xffu;
        }
    } else {
        uint32_t *dst32 = (uint32_t *)dst;
        int rs = win->r_shift;
        int gs = win->g_shift;
        int bs = win->b_shift;
        for (size_t i = 0; i < count; i++) {
            size_t o = i * 4u;
            dst32[i] = ((uint32_t)rgba[o + 0] << rs)
                | ((uint32_t)rgba[o + 1] << gs)
                | ((uint32_t)rgba[o + 2] << bs);
        }
    }

    XPutImage(
        win->display,
        win->window,
        win->gc,
        win->image,
        0, 0,
        0, 0,
        w, h
    );
    XFlush(win->display);
    return 1;
}

static int32_t x_mods_to_sf(unsigned int state) {
    int32_t mods = 0;
    if ((state & ShiftMask) != 0U) {
        mods |= 1;
    }
    if ((state & ControlMask) != 0U) {
        mods |= 2;
    }
    if ((state & Mod1Mask) != 0U) {
        mods |= 4;
    }
    return mods;
}

int32_t sf_win_poll_event(
    uint64_t handle,
    int32_t *out_type,
    int32_t *out_a,
    int32_t *out_b,
    int32_t *out_c
) {
    if (out_type != NULL) *out_type = SF_WIN_EV_NONE;
    if (out_a != NULL) *out_a = 0;
    if (out_b != NULL) *out_b = 0;
    if (out_c != NULL) *out_c = 0;
    if (handle == 0) {
        return SF_WIN_EV_NONE;
    }
    SfWindow *win = (SfWindow *)(uintptr_t)handle;
    if (win->closed || win->display == NULL) {
        return SF_WIN_EV_NONE;
    }

    while (XPending(win->display) > 0) {
        XEvent ev;
        XNextEvent(win->display, &ev);
        switch (ev.type) {
            case ClientMessage:
                if ((Atom)ev.xclient.data.l[0] == win->wm_delete) {
                    win->closed = 1;
                    if (out_type != NULL) *out_type = SF_WIN_EV_CLOSE;
                    return SF_WIN_EV_CLOSE;
                }
                break;

            case ConfigureNotify: {
                uint32_t nw = (uint32_t)(ev.xconfigure.width > 0 ? ev.xconfigure.width : 1);
                uint32_t nh = (uint32_t)(ev.xconfigure.height > 0 ? ev.xconfigure.height : 1);
                if (nw != win->win_w || nh != win->win_h) {
                    win->win_w = nw;
                    win->win_h = nh;
                    if (out_type != NULL) *out_type = SF_WIN_EV_RESIZE;
                    if (out_a != NULL) *out_a = (int32_t)nw;
                    if (out_b != NULL) *out_b = (int32_t)nh;
                    return SF_WIN_EV_RESIZE;
                }
                break;
            }

            case ButtonPress:
                if (out_type != NULL) *out_type = SF_WIN_EV_CLICK;
                if (out_a != NULL) *out_a = ev.xbutton.x;
                if (out_b != NULL) *out_b = ev.xbutton.y;
                if (out_c != NULL) *out_c = (int32_t)ev.xbutton.button;
                return SF_WIN_EV_CLICK;

            case MotionNotify:
                if (out_type != NULL) *out_type = SF_WIN_EV_MOVE;
                if (out_a != NULL) *out_a = ev.xmotion.x;
                if (out_b != NULL) *out_b = ev.xmotion.y;
                return SF_WIN_EV_MOVE;

            case KeyPress: {
                KeySym ks = XLookupKeysym(&ev.xkey, 0);
                int32_t mods = x_mods_to_sf(ev.xkey.state);
                if (out_type != NULL) *out_type = SF_WIN_EV_KEY;
                if (out_a != NULL) *out_a = (int32_t)(ks & 0xffffffffUL);
                if (out_b != NULL) *out_b = mods;
                return SF_WIN_EV_KEY;
            }

            case Expose:
                if (win->image != NULL && ev.xexpose.count == 0) {
                    XPutImage(
                        win->display,
                        win->window,
                        win->gc,
                        win->image,
                        0, 0,
                        0, 0,
                        win->buf_w, win->buf_h
                    );
                }
                break;

            default:
                break;
        }
    }

    return SF_WIN_EV_NONE;
}

void sf_win_close(uint64_t handle) {
    if (handle == 0) {
        return;
    }
    SfWindow *win = (SfWindow *)(uintptr_t)handle;
    free_image_cache(win);
    if (win->display != NULL) {
        if (win->gc != NULL) {
            XFreeGC(win->display, win->gc);
            win->gc = NULL;
        }
        if (win->window != 0) {
            XDestroyWindow(win->display, win->window);
            win->window = 0;
        }
        XCloseDisplay(win->display);
        win->display = NULL;
    }
    free(win);
}

#else // Non-Linux stub fallback

int32_t sf_win_probe_display(void) {
    return 0;
}

uint64_t sf_win_open(const char *title, uint32_t w, uint32_t h) {
    (void)title;
    (void)w;
    (void)h;
    return 0;
}

int32_t sf_win_present_rgba(uint64_t handle, const uint8_t *rgba, uint32_t w, uint32_t h) {
    (void)handle;
    (void)rgba;
    (void)w;
    (void)h;
    return 0;
}

int32_t sf_win_poll_event(
    uint64_t handle,
    int32_t *out_type,
    int32_t *out_a,
    int32_t *out_b,
    int32_t *out_c
) {
    (void)handle;
    if (out_type != NULL) *out_type = SF_WIN_EV_NONE;
    if (out_a != NULL) *out_a = 0;
    if (out_b != NULL) *out_b = 0;
    if (out_c != NULL) *out_c = 0;
    return SF_WIN_EV_NONE;
}

void sf_win_close(uint64_t handle) {
    (void)handle;
}

#endif
