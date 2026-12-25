#ifndef _DEFAULT_SOURCE
#define _DEFAULT_SOURCE
#endif

#include "sf_window.h"

#include <errno.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

#ifdef __linux__

#include <X11/Xlib.h>
#include <X11/Xutil.h>
#include <X11/cursorfont.h>
#include <X11/extensions/XShm.h>
#include <X11/keysym.h>
#include <fcntl.h>
#include <sys/ipc.h>
#include <sys/shm.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>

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

    int shm_supported;
    int shm_attached;
    XShmSegmentInfo shm_info;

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

    Cursor cursors[6];
    int active_cursor;
} SfWindow;

static int g_shm_error_flag = 0;

static int shm_temp_error_handler(Display *dpy, XErrorEvent *ev) {
    (void)dpy;
    (void)ev;
    g_shm_error_flag = 1;
    return 0;
}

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
    if (win->shm_attached) {
        if (win->display != NULL) {
            XShmDetach(win->display, &win->shm_info);
            XSync(win->display, False);
        }
        win->shm_attached = 0;
    }
    if (win->image != NULL) {
        win->image->data = NULL;
        XDestroyImage(win->image);
        win->image = NULL;
    }
    if (win->shm_info.shmaddr != NULL && win->shm_info.shmaddr != (char *)-1) {
        shmdt(win->shm_info.shmaddr);
        win->shm_info.shmaddr = NULL;
        win->pixel_buf = NULL;
    }
    if (win->shm_info.shmid >= 0) {
        shmctl(win->shm_info.shmid, IPC_RMID, NULL);
        win->shm_info.shmid = -1;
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

    if (win->shm_supported) {
        memset(&win->shm_info, 0, sizeof(win->shm_info));
        win->shm_info.shmid = -1;
        XImage *shm_img = XShmCreateImage(
            win->display,
            win->visual,
            (unsigned int)win->depth,
            ZPixmap,
            NULL,
            &win->shm_info,
            w,
            h
        );
        if (shm_img != NULL) {
            size_t alloc_bytes = (size_t)shm_img->bytes_per_line * (size_t)shm_img->height;
            if (alloc_bytes < total_bytes) {
                alloc_bytes = total_bytes;
            }
            int shmid = shmget(IPC_PRIVATE, alloc_bytes, IPC_CREAT | 0600);
            if (shmid >= 0) {
                void *addr = shmat(shmid, NULL, 0);
                if (addr != (void *)-1) {
                    win->shm_info.shmid = shmid;
                    win->shm_info.shmaddr = (char *)addr;
                    win->shm_info.readOnly = False;
                    shm_img->data = (char *)addr;

                    g_shm_error_flag = 0;
                    int (*prev_handler)(Display *, XErrorEvent *) =
                        XSetErrorHandler(shm_temp_error_handler);
                    Status ok = XShmAttach(win->display, &win->shm_info);
                    XSync(win->display, False);
                    XSetErrorHandler(prev_handler);

                    if (ok && !g_shm_error_flag) {
                        // Mark for auto-removal once detached or process exits.
                        shmctl(shmid, IPC_RMID, NULL);
                        win->shm_info.shmid = -1;
                        win->shm_attached = 1;
                        win->image = shm_img;
                        win->pixel_buf = (uint8_t *)addr;
                        win->buf_w = w;
                        win->buf_h = h;
                        return 1;
                    }
                    shmdt(addr);
                }
                shmctl(shmid, IPC_RMID, NULL);
            }
            shm_img->data = NULL;
            XDestroyImage(shm_img);
        }
        // Disable MIT-SHM on this window after attach failure and fall back cleanly.
        win->shm_supported = 0;
        memset(&win->shm_info, 0, sizeof(win->shm_info));
        win->shm_info.shmid = -1;
    }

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

static void put_cached_image(SfWindow *win, uint32_t w, uint32_t h) {
    if (win->image == NULL || win->display == NULL || win->closed) {
        return;
    }
    if (win->shm_attached) {
        XShmPutImage(
            win->display,
            win->window,
            win->gc,
            win->image,
            0, 0,
            0, 0,
            w, h,
            False
        );
    } else {
        XPutImage(
            win->display,
            win->window,
            win->gc,
            win->image,
            0, 0,
            0, 0,
            w, h
        );
    }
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

    // Dark #080807 background prevents white flash on window open.
    unsigned long bg = 0x00080807UL;
    XSetWindowAttributes attrs;
    memset(&attrs, 0, sizeof(attrs));
    attrs.background_pixel = bg;
    attrs.border_pixel = bg;
    attrs.event_mask = KeyPressMask
        | KeyReleaseMask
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
    win->shm_info.shmid = -1;
    win->shm_supported = XShmQueryExtension(dpy) ? 1 : 0;
    win->active_cursor = -1;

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

    XClassHint *class_hint = XAllocClassHint();
    if (class_hint != NULL) {
        char res_name[] = "screenfast";
        char res_class[] = "dev.gotors.screenfast";
        class_hint->res_name = res_name;
        class_hint->res_class = res_class;
        XSetClassHint(dpy, window, class_hint);
        XFree(class_hint);
    }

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

    int stride = win->image->bytes_per_line;
    size_t src_row = (size_t)w * 4u;
    if (win->is_bgra_fast && (size_t)stride == src_row) {
        size_t count = (size_t)w * (size_t)h;
        uint8_t *dst = win->pixel_buf;
        for (size_t i = 0; i < count; i++) {
            size_t o = i * 4u;
            dst[o + 0] = rgba[o + 2];
            dst[o + 1] = rgba[o + 1];
            dst[o + 2] = rgba[o + 0];
            dst[o + 3] = 0xffu;
        }
    } else if (win->is_bgra_fast) {
        for (uint32_t y = 0; y < h; y++) {
            const uint8_t *srow = rgba + (size_t)y * src_row;
            uint8_t *drow = win->pixel_buf + (size_t)y * (size_t)stride;
            for (uint32_t x = 0; x < w; x++) {
                size_t o = (size_t)x * 4u;
                drow[o + 0] = srow[o + 2];
                drow[o + 1] = srow[o + 1];
                drow[o + 2] = srow[o + 0];
                drow[o + 3] = 0xffu;
            }
        }
    } else {
        int rs = win->r_shift;
        int gs = win->g_shift;
        int bs = win->b_shift;
        for (uint32_t y = 0; y < h; y++) {
            const uint8_t *srow = rgba + (size_t)y * src_row;
            uint32_t *drow = (uint32_t *)(win->pixel_buf + (size_t)y * (size_t)stride);
            for (uint32_t x = 0; x < w; x++) {
                size_t o = (size_t)x * 4u;
                drow[x] = ((uint32_t)srow[o + 0] << rs)
                    | ((uint32_t)srow[o + 1] << gs)
                    | ((uint32_t)srow[o + 2] << bs);
            }
        }
    }

    put_cached_image(win, w, h);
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

static int32_t x_buttons_to_mask(unsigned int state) {
    int32_t mask = 0;
    if ((state & Button1Mask) != 0U) {
        mask |= 1;
    }
    if ((state & Button2Mask) != 0U) {
        mask |= 2;
    }
    if ((state & Button3Mask) != 0U) {
        mask |= 4;
    }
    return mask;
}

static int32_t x_key_to_unicode(XKeyEvent *kev, KeySym ks) {
    char buf[8];
    KeySym sym = NoSymbol;
    int len = XLookupString(kev, buf, (int)sizeof(buf) - 1, &sym, NULL);
    if (len == 1) {
        unsigned char ch = (unsigned char)buf[0];
        if (ch >= 0x20u && ch != 0x7fu) {
            return (int32_t)ch;
        }
    }
    if (sym >= 0x01000000UL && sym <= 0x0110ffffUL) {
        return (int32_t)(sym - 0x01000000UL);
    }
    if (ks >= 0x01000000UL && ks <= 0x0110ffffUL) {
        return (int32_t)(ks - 0x01000000UL);
    }
    if (ks >= 0x00a0UL && ks <= 0x00ffUL) {
        return (int32_t)ks;
    }
    return 0;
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
                    put_cached_image(win, win->buf_w, win->buf_h);
                    XFlush(win->display);
                }
                break;

            default:
                break;
        }
    }

    return SF_WIN_EV_NONE;
}

int32_t sf_win_poll_event_ex(
    uint64_t handle,
    int32_t *out_type,
    int32_t *out_a,
    int32_t *out_b,
    int32_t *out_c,
    int32_t *out_d
) {
    if (out_type != NULL) *out_type = SF_WIN_EV_EX_NONE;
    if (out_a != NULL) *out_a = 0;
    if (out_b != NULL) *out_b = 0;
    if (out_c != NULL) *out_c = 0;
    if (out_d != NULL) *out_d = 0;
    if (handle == 0) {
        return SF_WIN_EV_EX_NONE;
    }
    SfWindow *win = (SfWindow *)(uintptr_t)handle;
    if (win->closed || win->display == NULL) {
        return SF_WIN_EV_EX_NONE;
    }

    while (XPending(win->display) > 0) {
        XEvent ev;
        XNextEvent(win->display, &ev);
        switch (ev.type) {
            case ClientMessage:
                if ((Atom)ev.xclient.data.l[0] == win->wm_delete) {
                    win->closed = 1;
                    if (out_type != NULL) *out_type = SF_WIN_EV_EX_CLOSE;
                    return SF_WIN_EV_EX_CLOSE;
                }
                break;

            case ConfigureNotify: {
                uint32_t nw = (uint32_t)(ev.xconfigure.width > 0 ? ev.xconfigure.width : 1);
                uint32_t nh = (uint32_t)(ev.xconfigure.height > 0 ? ev.xconfigure.height : 1);
                if (nw != win->win_w || nh != win->win_h) {
                    win->win_w = nw;
                    win->win_h = nh;
                    if (out_type != NULL) *out_type = SF_WIN_EV_EX_RESIZE;
                    if (out_a != NULL) *out_a = (int32_t)nw;
                    if (out_b != NULL) *out_b = (int32_t)nh;
                    return SF_WIN_EV_EX_RESIZE;
                }
                break;
            }

            case ButtonPress: {
                unsigned int btn = ev.xbutton.button;
                if (btn == 4 || btn == 5 || btn == 6 || btn == 7) {
                    int32_t dx = (btn == 6) ? -1 : ((btn == 7) ? 1 : 0);
                    int32_t dy = (btn == 4) ? 1 : ((btn == 5) ? -1 : 0);
                    if (out_type != NULL) *out_type = SF_WIN_EV_EX_SCROLL;
                    if (out_a != NULL) *out_a = ev.xbutton.x;
                    if (out_b != NULL) *out_b = ev.xbutton.y;
                    if (out_c != NULL) *out_c = dx;
                    if (out_d != NULL) *out_d = dy;
                    return SF_WIN_EV_EX_SCROLL;
                }
                if (out_type != NULL) *out_type = SF_WIN_EV_EX_MOUSE_DOWN;
                if (out_a != NULL) *out_a = ev.xbutton.x;
                if (out_b != NULL) *out_b = ev.xbutton.y;
                if (out_c != NULL) *out_c = (int32_t)btn;
                if (out_d != NULL) *out_d = x_mods_to_sf(ev.xbutton.state);
                return SF_WIN_EV_EX_MOUSE_DOWN;
            }

            case ButtonRelease: {
                unsigned int btn = ev.xbutton.button;
                if (btn == 4 || btn == 5 || btn == 6 || btn == 7) {
                    break;
                }
                if (out_type != NULL) *out_type = SF_WIN_EV_EX_MOUSE_UP;
                if (out_a != NULL) *out_a = ev.xbutton.x;
                if (out_b != NULL) *out_b = ev.xbutton.y;
                if (out_c != NULL) *out_c = (int32_t)btn;
                if (out_d != NULL) *out_d = x_mods_to_sf(ev.xbutton.state);
                return SF_WIN_EV_EX_MOUSE_UP;
            }

            case MotionNotify:
                if (out_type != NULL) *out_type = SF_WIN_EV_EX_MOUSE_MOVE;
                if (out_a != NULL) *out_a = ev.xmotion.x;
                if (out_b != NULL) *out_b = ev.xmotion.y;
                if (out_c != NULL) *out_c = x_buttons_to_mask(ev.xmotion.state);
                if (out_d != NULL) *out_d = x_mods_to_sf(ev.xmotion.state);
                return SF_WIN_EV_EX_MOUSE_MOVE;

            case KeyPress: {
                KeySym ks = XLookupKeysym(&ev.xkey, 0);
                int32_t mods = x_mods_to_sf(ev.xkey.state);
                int32_t uni = x_key_to_unicode(&ev.xkey, ks);
                if (out_type != NULL) *out_type = SF_WIN_EV_EX_KEY_DOWN;
                if (out_a != NULL) *out_a = (int32_t)(ks & 0xffffffffUL);
                if (out_b != NULL) *out_b = mods;
                if (out_c != NULL) *out_c = uni;
                return SF_WIN_EV_EX_KEY_DOWN;
            }

            case KeyRelease: {
                KeySym ks = XLookupKeysym(&ev.xkey, 0);
                int32_t mods = x_mods_to_sf(ev.xkey.state);
                if (out_type != NULL) *out_type = SF_WIN_EV_EX_KEY_UP;
                if (out_a != NULL) *out_a = (int32_t)(ks & 0xffffffffUL);
                if (out_b != NULL) *out_b = mods;
                return SF_WIN_EV_EX_KEY_UP;
            }

            case Expose:
                if (win->image != NULL && ev.xexpose.count == 0) {
                    put_cached_image(win, win->buf_w, win->buf_h);
                    XFlush(win->display);
                }
                break;

            default:
                break;
        }
    }

    return SF_WIN_EV_EX_NONE;
}

void sf_win_set_cursor(uint64_t handle, int32_t kind) {
    if (handle == 0) {
        return;
    }
    SfWindow *win = (SfWindow *)(uintptr_t)handle;
    if (win->closed || win->display == NULL) {
        return;
    }
    if (kind < 0 || kind >= 6) {
        kind = SF_WIN_CURSOR_DEFAULT;
    }
    if (win->active_cursor == kind) {
        return;
    }
    static const unsigned int shapes[6] = {
        XC_left_ptr,
        XC_hand2,
        XC_sb_h_double_arrow,
        XC_sb_v_double_arrow,
        XC_fleur,
        XC_xterm,
    };
    if (win->cursors[kind] == 0) {
        win->cursors[kind] = XCreateFontCursor(win->display, shapes[kind]);
    }
    if (win->cursors[kind] != 0) {
        XDefineCursor(win->display, win->window, win->cursors[kind]);
        XFlush(win->display);
        win->active_cursor = kind;
    }
}

double sf_win_now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec * 1e-6;
}

void sf_win_sleep_ms(uint32_t ms) {
    struct timespec req;
    req.tv_sec = (time_t)(ms / 1000u);
    req.tv_nsec = (long)((ms % 1000u) * 1000000u);
    struct timespec rem;
    while (nanosleep(&req, &rem) == -1 && errno == EINTR) {
        req = rem;
    }
}

int32_t sf_win_file_dialog(
    int32_t mode,
    const char *title,
    const char *default_name,
    uint8_t *out_path,
    size_t max_len
) {
    if (out_path != NULL && max_len > 0) {
        out_path[0] = 0;
    }
    if (out_path == NULL || max_len < 2) {
        return 0;
    }

    int pipe_fd[2];
    if (pipe(pipe_fd) != 0) {
        return 0;
    }

    pid_t pid = fork();
    if (pid < 0) {
        close(pipe_fd[0]);
        close(pipe_fd[1]);
        return 0;
    }

    if (pid == 0) {
        close(pipe_fd[0]);
        dup2(pipe_fd[1], STDOUT_FILENO);
        close(pipe_fd[1]);
        int devnull = open("/dev/null", O_WRONLY);
        if (devnull >= 0) {
            dup2(devnull, STDERR_FILENO);
            close(devnull);
        }

        const char *argv[12];
        int argc = 0;
        argv[argc++] = "zenity";
        argv[argc++] = "--file-selection";
        if (title != NULL && title[0] != '\0') {
            argv[argc++] = "--title";
            argv[argc++] = title;
        }
        if (mode == SF_WIN_DLG_SAVE_EXPORT) {
            argv[argc++] = "--save";
            argv[argc++] = "--confirm-overwrite";
        } else if (mode == SF_WIN_DLG_SELECT_FOLDER) {
            argv[argc++] = "--directory";
        }
        if (default_name != NULL && default_name[0] != '\0') {
            argv[argc++] = "--filename";
            argv[argc++] = default_name;
        }
        argv[argc] = NULL;
        execvp("zenity", (char *const *)argv);
        _exit(127);
    }

    close(pipe_fd[1]);
    size_t total = 0;
    while (total + 1 < max_len) {
        ssize_t n = read(pipe_fd[0], out_path + total, max_len - 1 - total);
        if (n > 0) {
            total += (size_t)n;
        } else if (n == -1 && errno == EINTR) {
            continue;
        } else {
            break;
        }
    }
    close(pipe_fd[0]);

    int status = 0;
    while (waitpid(pid, &status, 0) == -1 && errno == EINTR) {
    }
    if (!WIFEXITED(status) || WEXITSTATUS(status) != 0) {
        out_path[0] = 0;
        return 0;
    }

    while (total > 0 && (out_path[total - 1] == '\n' || out_path[total - 1] == '\r')) {
        total--;
    }
    out_path[total] = 0;
    return (int32_t)total;
}

int32_t sf_win_open_path(const char *path) {
    if (path == NULL || path[0] == '\0') {
        return 0;
    }
    pid_t pid = fork();
    if (pid < 0) {
        return 0;
    }
    if (pid == 0) {
        setsid();
        pid_t grand = fork();
        if (grand == 0) {
            int devnull = open("/dev/null", O_RDWR);
            if (devnull >= 0) {
                dup2(devnull, STDIN_FILENO);
                dup2(devnull, STDOUT_FILENO);
                dup2(devnull, STDERR_FILENO);
                close(devnull);
            }
            char *const argv[] = { (char *)"xdg-open", (char *)path, NULL };
            execvp("xdg-open", argv);
            _exit(127);
        }
        _exit(grand < 0 ? 1 : 0);
    }
    int status = 0;
    while (waitpid(pid, &status, 0) == -1 && errno == EINTR) {
    }
    return (WIFEXITED(status) && WEXITSTATUS(status) == 0) ? 1 : 0;
}

void sf_win_close(uint64_t handle) {
    if (handle == 0) {
        return;
    }
    SfWindow *win = (SfWindow *)(uintptr_t)handle;
    free_image_cache(win);
    if (win->display != NULL) {
        for (int i = 0; i < 6; i++) {
            if (win->cursors[i] != 0) {
                XFreeCursor(win->display, win->cursors[i]);
                win->cursors[i] = 0;
            }
        }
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

int32_t sf_win_poll_event_ex(
    uint64_t handle,
    int32_t *out_type,
    int32_t *out_a,
    int32_t *out_b,
    int32_t *out_c,
    int32_t *out_d
) {
    (void)handle;
    if (out_type != NULL) *out_type = SF_WIN_EV_EX_NONE;
    if (out_a != NULL) *out_a = 0;
    if (out_b != NULL) *out_b = 0;
    if (out_c != NULL) *out_c = 0;
    if (out_d != NULL) *out_d = 0;
    return SF_WIN_EV_EX_NONE;
}

void sf_win_set_cursor(uint64_t handle, int32_t kind) {
    (void)handle;
    (void)kind;
}

double sf_win_now_ms(void) {
    struct timespec ts;
    timespec_get(&ts, TIME_UTC);
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec * 1e-6;
}

void sf_win_sleep_ms(uint32_t ms) {
    (void)ms;
}

int32_t sf_win_file_dialog(
    int32_t mode,
    const char *title,
    const char *default_name,
    uint8_t *out_path,
    size_t max_len
) {
    (void)mode;
    (void)title;
    (void)default_name;
    if (out_path != NULL && max_len > 0) {
        out_path[0] = 0;
    }
    return 0;
}

int32_t sf_win_open_path(const char *path) {
    (void)path;
    return 0;
}

void sf_win_close(uint64_t handle) {
    (void)handle;
}

#endif
