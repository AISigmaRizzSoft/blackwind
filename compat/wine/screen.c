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

#if BW_NEW_WINE
/* Whether this is "explorer.exe /desktop...". */
static BOOL makes_desktop(void)
{
    static const WCHAR explorer[] = { 'e','x','p','l','o','r','e','r','.','e','x','e' };
    static const WCHAR option[] = { '/','d','e','s','k','t','o','p' };
    const RTL_USER_PROCESS_PARAMETERS *params = NtCurrentTeb()->Peb->ProcessParameters;
    const WCHAR *path = params->ImagePathName.Buffer, *line = params->CommandLine.Buffer;
    UINT len = params->ImagePathName.Length / sizeof(WCHAR), i;

    if (len < ARRAY_SIZE(explorer) ||
        ntdll_wcsnicmp( path + len - ARRAY_SIZE(explorer), explorer, ARRAY_SIZE(explorer) )) return FALSE;
    len = params->CommandLine.Length / sizeof(WCHAR);
    for (i = 0; i + ARRAY_SIZE(option) <= len; i++)
        if (!ntdll_wcsnicmp( line + i, option, ARRAY_SIZE(option) )) return TRUE;
    return FALSE;
}
#endif

/* Every process joins the session that explorer.exe has started. In that one the
 * driver is loaded before there is a desktop, and in all others because of it. */
UINT64 session_of_desktop(void)
{
#if BW_NEW_WINE
    /* Asking for the desktop's window before there is one starts another
     * explorer.exe, so the one that is about to make it has to be known. */
    HWND hwnd = makes_desktop() ? 0 : NtUserGetDesktopWindow();
#else
    HWND hwnd = window( NtUserGetThreadInfo()->top_window );
#endif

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
#if BW_NEW_WINE
    RECT r = NtUserGetVirtualScreenRect( MDT_DEFAULT );
#else
    RECT r = NtUserGetVirtualScreenRect();
#endif

    NtUserSetWindowPos( NtUserGetDesktopWindow(), 0, r.left, r.top, r.right - r.left, r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_DEFERERASE );
}

/* Only explorer.exe does this. The others then read it from the registry. */
void screen_changed(void)
{
    MONITORINFO info = { .cbSize = sizeof(info) };
    BOOL new_size, new_work;
#if !BW_NEW_WINE
    UINT32 paths, modes;
#endif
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
#if BW_NEW_WINE
    NtUserCallNoParam( NtUserCallNoParam_DisplayModeChanged );
#else
    NtUserGetDisplayConfigBufferSizes( QDC_ONLY_ACTIVE_PATHS, &paths, &modes );
#endif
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

static void set_mode( DEVMODEW *mode, SIZE size, POINT at, UINT bits, BOOL is_current )
{
    memset( mode, 0, sizeof(*mode) );
    mode->dmSize = sizeof(*mode);
    mode->dmFields = DM_DISPLAYORIENTATION | DM_BITSPERPEL | DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFLAGS |
                     DM_DISPLAYFREQUENCY;
    if (is_current) mode->dmFields |= DM_POSITION;
    mode->dmBitsPerPel = bits;
    mode->dmPelsWidth = size.cx;
    mode->dmPelsHeight = size.cy;
    mode->dmDisplayFrequency = 60;
    mode->dmPosition.x = at.x;
    mode->dmPosition.y = at.y;
}

/* The sizes a screen has, and which of them it is at. */
struct modes
{
    DEVMODEW all[(ARRAY_SIZE(sizes) + 2) * 3], current;
    UINT count;
};

/* The layer always gets 32 bits. Fewer are there for old programs that insist. */
static void list_size( struct modes *modes, SIZE size, POINT at, BOOL is_current )
{
    UINT bits;

    for (bits = 8; bits <= 32; bits *= 2) set_mode( &modes->all[modes->count++], size, at, bits, FALSE );
    if (is_current) set_mode( &modes->current, size, at, 32, TRUE );
}

static void add_gpu( const struct gdi_device_manager *manager, void *param )
{
#if BW_NEW_WINE
    static const struct pci_id pci_id;

    manager->add_gpu( "BlackWind", &pci_id, NULL, param );
#else
    static const WCHAR name[] = { 'B','l','a','c','k','W','i','n','d',0 };
    struct gdi_gpu gpu = { 0 };

    memcpy( gpu.name, name, sizeof(name) );
    manager->add_gpu( &gpu, param );
#endif
}

/* A screen: what shows it, the monitor, and its sizes. */
static void add_screen( const struct gdi_device_manager *manager, void *param, UINT number, const RECT *area,
                        const RECT *free, const struct modes *modes )
{
    UINT state = DISPLAY_DEVICE_ATTACHED_TO_DESKTOP | (number ? 0 : DISPLAY_DEVICE_PRIMARY_DEVICE);
    struct gdi_monitor monitor = { .rc_monitor = *area, .rc_work = *free };
#if BW_NEW_WINE
    char name[32];

    snprintf( name, sizeof(name), "BlackWind%u", number );
    manager->add_source( name, state, USER_DEFAULT_SCREEN_DPI, param );
    manager->add_monitor( &monitor, param );
    manager->add_modes( &modes->current, modes->count, modes->all, param );
#else
    struct gdi_adapter adapter = { .id = number, .state_flags = state };
    UINT i;

    monitor.state_flags = DISPLAY_DEVICE_ATTACHED | DISPLAY_DEVICE_ACTIVE;
    manager->add_adapter( &adapter, param );
    manager->add_monitor( &monitor, param );
    for (i = 0; i < modes->count; i++)
    {
        const DEVMODEW *mode = &modes->all[i];
        BOOL is_current = mode->dmBitsPerPel == 32 && mode->dmPelsWidth == modes->current.dmPelsWidth &&
                          mode->dmPelsHeight == modes->current.dmPelsHeight;

        manager->add_mode( is_current ? &modes->current : mode, is_current, param );
    }
#endif
}

static void add_screens( const struct gdi_device_manager *manager, void *param )
{
    struct bw32_monitor more[ARRAY_SIZE(others)];
    static const POINT origin;
    struct modes modes = { .count = 0 };
    unsigned int count;
    SIZE now, most;
    RECT area, free;
    BOOL has_current = FALSE;
    unsigned int i;

    pthread_mutex_lock( &mutex );
    outdated = FALSE;
    now = current;
    most = real;
    free = work;
    count = other_count;
    memcpy( more, others, sizeof(more) );
    pthread_mutex_unlock( &mutex );

    add_gpu( manager, param );

    for (i = 0; i < ARRAY_SIZE(sizes); i++)
    {
        BOOL is_current = sizes[i].cx == now.cx && sizes[i].cy == now.cy;

        if (sizes[i].cx > most.cx || sizes[i].cy > most.cy) continue;
        if (sizes[i].cx == most.cx && sizes[i].cy == most.cy) continue;
        has_current |= is_current;
        list_size( &modes, sizes[i], origin, is_current );
    }
    if (!has_current && (now.cx != most.cx || now.cy != most.cy)) list_size( &modes, now, origin, TRUE );
    list_size( &modes, most, origin, now.cx == most.cx && now.cy == most.cy );
    SetRect( &area, 0, 0, now.cx, now.cy );
    add_screen( manager, param, 0, &area, &free, &modes );

    /* The size of these stays as it is. */
    for (i = 0; i < count; i++)
    {
        const struct bw32_rect *a = &more[i].area, *w = &more[i].work;
        SIZE size = { a->right - a->left, a->bottom - a->top };
        POINT at = { a->left, a->top };

        modes.count = 0;
        list_size( &modes, size, at, TRUE );
        SetRect( &area, a->left, a->top, a->right, a->bottom );
        SetRect( &free, w->left, w->top, w->right, w->bottom );
        add_screen( manager, param, i + 1, &area, &free, &modes );
    }
}

#if BW_NEW_WINE
/* Wine only asks when it wants all of it. */
UINT BW_UpdateDisplayDevices( const struct gdi_device_manager *manager, void *param )
{
    add_screens( manager, param );
    return STATUS_SUCCESS;
}
#else
BOOL BW_UpdateDisplayDevices( const struct gdi_device_manager *manager, BOOL force, void *param )
{
    BOOL needed;

    pthread_mutex_lock( &mutex );
    needed = force || outdated;
    pthread_mutex_unlock( &mutex );
    if (needed) add_screens( manager, param );
    return TRUE;
}
#endif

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
