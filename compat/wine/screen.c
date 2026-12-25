/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* The screen, and the sizes it can pretend to have. */
#include "unix.h"

WINE_DEFAULT_DEBUG_CHANNEL(bw);

/* What programs may ask for, as far as it fits. */
static const SIZE sizes[] =
{
    { 320, 200 }, { 320, 240 }, { 400, 300 }, { 512, 384 }, { 640, 400 }, { 640, 480 }, { 800, 600 },
    { 1024, 768 }, { 1152, 864 }, { 1280, 720 }, { 1280, 800 }, { 1280, 960 }, { 1280, 1024 },
    { 1366, 768 }, { 1440, 900 }, { 1600, 900 }, { 1600, 1200 }, { 1680, 1050 }, { 1920, 1080 },
    { 1920, 1200 }, { 2560, 1440 }, { 3840, 2160 },
};

static const WCHAR session_low[] = { 'B','l','a','c','k','W','i','n','d','L','o','w',0 };
static const WCHAR session_high[] = { 'B','l','a','c','k','W','i','n','d','H','i','g','h',0 };

static pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
static SIZE current, real;
static RECT work;
/* The monitors besides that one. */
static struct bw32_monitor others[15];
static unsigned int other_count;
static BOOL new_others;
/* What Wine knows is old. */
static BOOL outdated = TRUE;
/* Only in the process that has the desktop's window, which is an explorer.exe. */
static HWND desktop;
static BOOL is_explorer;

/* Every process joins the session that explorer.exe has started. In that one the
 * driver is loaded before there is a desktop, and in all others because of it. */
UINT64 session_of_desktop(void)
{
    HWND hwnd = window( NtUserGetThreadInfo()->top_window );

    if ((is_explorer = !hwnd)) return 0;
    return HandleToULong( NtUserGetProp( hwnd, session_low )) |
           (UINT64)HandleToULong( NtUserGetProp( hwnd, session_high )) << 32;
}

void on_screen( const struct bw32_notice *notice )
{
    pthread_mutex_lock( &mutex );
    current.cx = notice->x;
    current.cy = notice->y;
    real.cx = notice->real_width;
    real.cy = notice->real_height;
    SetRect( &work, notice->rect.left, notice->rect.top, notice->rect.right, notice->rect.bottom );
    if (other_count != notice->number || memcmp( others, notice->others, sizeof(others) )) new_others = TRUE;
    other_count = notice->number;
    memcpy( others, notice->others, sizeof(others) );
    pthread_mutex_unlock( &mutex );
    if (desktop) NtUserPostMessage( desktop, WM_BW_SCREEN, 0, 0 );
}

static void resize_desktop(void)
{
    RECT r = NtUserGetVirtualScreenRect();

    NtUserSetWindowPos( NtUserGetDesktopWindow(), 0, r.left, r.top, r.right - r.left, r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_DEFERERASE );
}

/* Only explorer.exe does this. The others then read it from the registry. */
void screen_changed(void)
{
    MONITORINFO info = { .cbSize = sizeof(info) };
    BOOL new_size, new_work;
    UINT32 paths, modes;
    SIZE size;

    NtUserGetMonitorInfo( NtUserMonitorFromWindow( 0, MONITOR_DEFAULTTOPRIMARY ), &info );
    pthread_mutex_lock( &mutex );
    size = current;
    new_size = new_others || info.rcMonitor.right != size.cx || info.rcMonitor.bottom != size.cy;
    new_others = FALSE;
    new_work = !EqualRect( &info.rcWork, &work );
    if (new_size || new_work) outdated = TRUE;
    pthread_mutex_unlock( &mutex );
    if (!new_size && !new_work) return;

    /* This asks for the devices again. */
    NtUserGetDisplayConfigBufferSizes( QDC_ONLY_ACTIVE_PATHS, &paths, &modes );
    if (!new_size) return;
    resize_desktop();
    NtUserPostMessage( HWND_BROADCAST, WM_DISPLAYCHANGE, 32, MAKELPARAM( size.cx, size.cy ));
}

/* Every thread is told once which one it is. Nobody else connects before the
 * first of explorer.exe answers messages, which is long after this. */
void BW_SetDesktopWindow( HWND hwnd )
{
    UINT64 session = bw32_session( layer );

    if (!is_explorer || desktop) return;
    NtUserSetProp( hwnd, session_low, ULongToHandle( (UINT)session ));
    NtUserSetProp( hwnd, session_high, ULongToHandle( (UINT)(session >> 32) ));
    desktop = hwnd;
}

LRESULT BW_DesktopWindowProc( HWND hwnd, UINT msg, WPARAM wp, LPARAM lp )
{
    if (msg == WM_DISPLAYCHANGE) resize_desktop();
    return NtUserMessageCall( hwnd, msg, wp, lp, 0, NtUserDefWindowProc, FALSE );
}

static void add_modes( const struct gdi_device_manager *manager, void *param, SIZE size, POINT at, BOOL is_current )
{
    DEVMODEW mode = { .dmSize = sizeof(mode) };

    mode.dmFields = DM_DISPLAYORIENTATION | DM_BITSPERPEL | DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFLAGS |
                    DM_DISPLAYFREQUENCY;
    mode.dmPelsWidth = size.cx;
    mode.dmPelsHeight = size.cy;
    mode.dmDisplayFrequency = 60;
    mode.dmPosition.x = at.x;
    mode.dmPosition.y = at.y;
    /* The layer always gets 32 bits. Fewer are there for old programs that insist. */
    for (mode.dmBitsPerPel = 8; mode.dmBitsPerPel <= 32; mode.dmBitsPerPel *= 2)
    {
        BOOL this_one = is_current && mode.dmBitsPerPel == 32;

        if (this_one) mode.dmFields |= DM_POSITION;
        manager->add_mode( &mode, this_one, param );
    }
}

BOOL BW_UpdateDisplayDevices( const struct gdi_device_manager *manager, BOOL force, void *param )
{
    static const WCHAR name[] = { 'B','l','a','c','k','W','i','n','d',0 };
    struct gdi_gpu gpu = { 0 };
    struct gdi_adapter adapter = { 0 };
    struct gdi_monitor monitor = { 0 };
    struct bw32_monitor more[ARRAY_SIZE(others)];
    static const POINT origin;
    unsigned int count;
    SIZE now, most;
    BOOL has_current = FALSE;
    unsigned int i;

    pthread_mutex_lock( &mutex );
    if (!force && !outdated)
    {
        pthread_mutex_unlock( &mutex );
        return TRUE;
    }
    outdated = FALSE;
    now = current;
    most = real;
    monitor.rc_work = work;
    count = other_count;
    memcpy( more, others, sizeof(more) );
    pthread_mutex_unlock( &mutex );

    memcpy( gpu.name, name, sizeof(name) );
    manager->add_gpu( &gpu, param );
    adapter.state_flags = DISPLAY_DEVICE_ATTACHED_TO_DESKTOP | DISPLAY_DEVICE_PRIMARY_DEVICE;
    manager->add_adapter( &adapter, param );
    SetRect( &monitor.rc_monitor, 0, 0, now.cx, now.cy );
    monitor.state_flags = DISPLAY_DEVICE_ATTACHED | DISPLAY_DEVICE_ACTIVE;
    manager->add_monitor( &monitor, param );

    for (i = 0; i < ARRAY_SIZE(sizes); i++)
    {
        BOOL is_current = sizes[i].cx == now.cx && sizes[i].cy == now.cy;

        if (sizes[i].cx > most.cx || sizes[i].cy > most.cy) continue;
        if (sizes[i].cx == most.cx && sizes[i].cy == most.cy) continue;
        has_current |= is_current;
        add_modes( manager, param, sizes[i], origin, is_current );
    }
    if (!has_current && (now.cx != most.cx || now.cy != most.cy)) add_modes( manager, param, now, origin, TRUE );
    add_modes( manager, param, most, origin, now.cx == most.cx && now.cy == most.cy );

    /* The size of these stays as it is. */
    for (i = 0; i < count; i++)
    {
        const struct bw32_rect *area = &more[i].area, *free = &more[i].work;
        SIZE size = { area->right - area->left, area->bottom - area->top };
        POINT at = { area->left, area->top };

        adapter.id = i + 1;
        adapter.state_flags = DISPLAY_DEVICE_ATTACHED_TO_DESKTOP;
        manager->add_adapter( &adapter, param );
        SetRect( &monitor.rc_monitor, area->left, area->top, area->right, area->bottom );
        SetRect( &monitor.rc_work, free->left, free->top, free->right, free->bottom );
        manager->add_monitor( &monitor, param );
        add_modes( manager, param, size, at, TRUE );
    }
    return TRUE;
}

LONG BW_ChangeDisplaySettings( LPDEVMODEW displays, LPCWSTR primary, HWND hwnd, DWORD flags, LPVOID lparam )
{
    UINT width, height;
    BOOL is_real;

    /* When it starts, it asks for what was last stored, whichever screen that was on. */
    if (is_explorer) return DISP_CHANGE_SUCCESSFUL;
    /* Only the main one can change, which is at 0, 0, and all of them stay on. */
    while (displays->dmSize && (displays->dmPosition.x || displays->dmPosition.y || !displays->dmPelsWidth))
        displays = (DEVMODEW *)((char *)(displays + 1) + displays->dmDriverExtra);
    width = displays->dmPelsWidth;
    height = displays->dmPelsHeight;
    if (!displays->dmSize || !width || !height) return DISP_CHANGE_SUCCESSFUL;

    TRACE( "%ux%u\n", width, height );
    pthread_mutex_lock( &mutex );
    is_real = width == real.cx && height == real.cy;
    /* Wine asks for the devices right after this. */
    if (current.cx != width || current.cy != height)
    {
        current.cx = width;
        current.cy = height;
        SetRect( &work, 0, 0, width, height );
        /* Then it is the only one. The others are back when the layer says so. */
        other_count = 0;
    }
    pthread_mutex_unlock( &mutex );
    bw32_mode( layer, is_real ? 0 : width, is_real ? 0 : height );
    return DISP_CHANGE_SUCCESSFUL;
}
