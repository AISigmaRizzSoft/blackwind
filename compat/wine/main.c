/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Connecting to the layer, and handing out what it says. */

#include "unix.h"

#include <poll.h>

WINE_DEFAULT_DEBUG_CHANNEL(bw);

const struct bw32_client *layer;

static const struct user_driver_funcs funcs =
{
    .pToUnicodeEx = BW_ToUnicodeEx,
    .pMapVirtualKeyEx = BW_MapVirtualKeyEx,
    .pVkKeyScanEx = BW_VkKeyScanEx,
    .pGetKeyNameText = BW_GetKeyNameText,
    .pSetCursor = BW_SetCursor,
    .pDestroyCursorIcon = BW_DestroyCursorIcon,
    .pClipboardWindowProc = BW_ClipboardWindowProc,
    .pChangeDisplaySettings = BW_ChangeDisplaySettings,
    .pUpdateDisplayDevices = BW_UpdateDisplayDevices,
    .pDesktopWindowProc = BW_DesktopWindowProc,
    .pDestroyWindow = BW_DestroyWindow,
    .pSetDesktopWindow = BW_SetDesktopWindow,
#if BW_NEW_WINE
    .pActivateWindow = BW_ActivateWindow,
    .pCreateWindowSurface = BW_CreateWindowSurface,
    .pSetWindowIcons = BW_SetWindowIcons,
#else
    .pSetFocus = BW_SetFocus,
    .pSetWindowIcon = BW_SetWindowIcon,
#endif
    .pSetLayeredWindowAttributes = BW_SetLayeredWindowAttributes,
    .pSetParent = BW_SetParent,
    .pSetWindowRgn = BW_SetWindowRgn,
    .pSetWindowStyle = BW_SetWindowStyle,
    .pSetWindowText = BW_SetWindowText,
    .pSysCommand = BW_SysCommand,
    .pUpdateLayeredWindow = BW_UpdateLayeredWindow,
    .pWindowMessage = BW_WindowMessage,
    .pWindowPosChanging = BW_WindowPosChanging,
    .pWindowPosChanged = BW_WindowPosChanged,
};

/* The last part of the program's path. */
static void program_name( char *to, int size )
{
    const UNICODE_STRING *path = &NtCurrentTeb()->Peb->ProcessParameters->ImagePathName;
    const WCHAR *start = path->Buffer, *end = start + path->Length / sizeof(WCHAR), *p;
    int len;

    for (p = start; p < end; p++) if (*p == '\\' || *p == '/') start = p + 1;
    len = ntdll_wcstoumbs( start, end - start, to, size - 1, FALSE );
    to[max( len, 0 )] = 0;
}

static NTSTATUS init( void *arg )
{
    const char *display = getenv( "WIN32_DISPLAY" );
    struct bw32_notice notice = { .size = sizeof(notice) };
    char name[256];

    if (!display) return STATUS_UNSUCCESSFUL;
    program_name( name, sizeof(name) );
    if (!(layer = bw32_connect( BW32_VERSION, display, session_of_desktop(), name )))
    {
        ERR( "bw-win32 doesn't answer at %s\n", debugstr_a(display) );
        return STATUS_UNSUCCESSFUL;
    }
    /* The size of the screen has to be known before anyone asks. */
    do if (bw32_next( layer, &notice, -1 ) < 0) return STATUS_UNSUCCESSFUL;
    while (notice.kind != BW32_SCREEN);
    on_screen( &notice );
    __wine_set_user_driver( &funcs, WINE_GDI_DRIVER_VERSION );
    return STATUS_SUCCESS;
}

static void got( const struct bw32_notice *notice )
{
    HWND hwnd = window( notice->window );

    TRACE( "%u for %p: %d,%d on %u number %#x\n", notice->kind, hwnd, notice->x, notice->y, notice->on, notice->number );
    switch (notice->kind)
    {
    case BW32_SCREEN:
        on_screen( notice );
        break;
    case BW32_FOCUS:
        on_focus( notice );
        break;
    case BW32_POINTER_MOVE:
    case BW32_POINTER_LEAVE:
    case BW32_BUTTON:
    case BW32_WHEEL:
    case BW32_KEY:
        on_input( notice );
        break;
    case BW32_CONFIGURE:
        on_configure( notice );
        break;
    case BW32_DRAGGED:
        NtUserPostMessage( hwnd, notice->on ? WM_ENTERSIZEMOVE : WM_EXITSIZEMOVE, 0, 0 );
        break;
    case BW32_MINIMIZE:
        NtUserPostMessage( hwnd, WM_SYSCOMMAND, notice->on ? SC_MINIMIZE : SC_RESTORE, 0 );
        break;
    case BW32_CLOSE:
        if (!(NtUserGetWindowLongW( hwnd, GWL_STYLE ) & WS_DISABLED) &&
            !(NtUserGetClassLongW( hwnd, GCL_STYLE ) & CS_NOCLOSE))
            NtUserPostMessage( hwnd, WM_SYSCOMMAND, SC_CLOSE, 0 );
        break;
    case BW32_CANCEL:
        NtUserPostMessage( hwnd, WM_CANCELMODE, 0, 0 );
        break;
    case BW32_SHOWN:
        on_shown( hwnd );
        break;
    case BW32_CLIPBOARD:
    case BW32_WANTED:
        on_clipboard( notice );
        break;
    }
}

static NTSTATUS read_notices( void *arg )
{
    struct pollfd wait = { .fd = bw32_fd( layer ), .events = POLLIN };
    struct bw32_notice notice = { .size = sizeof(notice) };
    int ret;

    /* When the program ends, Wine ends this thread wherever it is, which Rust
     * can't stand. So it doesn't wait there. */
    while ((ret = bw32_next( layer, &notice, 0 )) >= 0)
    {
        if (ret) got( &notice );
        else poll( &wait, 1, -1 );
    }
    return STATUS_UNSUCCESSFUL;
}

const unixlib_entry_t __wine_unix_call_funcs[] = { init, read_notices };
#ifdef _WIN64
/* They take nothing, so there is nothing to convert. */
const unixlib_entry_t __wine_unix_call_wow64_funcs[] = { init, read_notices };
#endif
