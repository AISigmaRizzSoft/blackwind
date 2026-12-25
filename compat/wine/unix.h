/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* A graphics driver for Wine that shows windows through bw-win32.
 *
 * Wine already is win32, and so is the layer. So all this does is to pass calls
 * and pixels on. Structure and use of Wine's interfaces follow its own drivers,
 * winex11.drv and winewayland.drv, which are under the same licence. */
#ifndef BW_WINE_UNIX_H
#define BW_WINE_UNIX_H

#include <limits.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>

#include "ntstatus.h"
#define WIN32_NO_STATUS
#include "windef.h"
#include "winbase.h"
#include "wingdi.h"
#include "winuser.h"
#include "ntgdi.h"
#include "wine/debug.h"
#include "wine/gdi_driver.h"
#include "wine/unixlib.h"

#include "bw32.h"

/* Posted to windows, for what has to happen in their own thread. */
enum
{
    WM_BW_CONFIGURE = WM_WINE_FIRST_DRIVER_MSG + 0x100,
    WM_BW_FOCUS,
    /* These go to the clipboard's window. */
    WM_BW_CLIPBOARD,
    WM_BW_WANTED,
    /* And this one to the desktop's. */
    WM_BW_SCREEN,
};

extern const struct bw32_client *layer;

static inline UINT number( HWND hwnd )
{
    return HandleToULong( hwnd );
}

static inline HWND window( UINT number )
{
    return ULongToHandle( number );
}

static inline struct bw32_rect rect_to_layer( const RECT *r )
{
    return (struct bw32_rect){ r->left, r->top, r->right, r->bottom };
}

static inline BOOL is_empty( const RECT *r )
{
    return r->left >= r->right || r->top >= r->bottom;
}

static inline UINT color_to_layer( COLORREF c )
{
    return GetRValue( c ) << 16 | GetGValue( c ) << 8 | GetBValue( c );
}

/* window.c */
BOOL BW_WindowPosChanging( HWND, HWND, UINT, const RECT *, const RECT *, RECT *, struct window_surface ** );
void BW_WindowPosChanged( HWND, HWND, UINT, const RECT *, const RECT *, const RECT *, const RECT *,
                          struct window_surface * );
void BW_DestroyWindow( HWND );
void BW_SetWindowStyle( HWND, INT, STYLESTRUCT * );
void BW_SetWindowText( HWND, LPCWSTR );
void BW_SetWindowRgn( HWND, HRGN, BOOL );
void BW_SetParent( HWND, HWND, HWND );
void BW_SetFocus( HWND );
void BW_SetLayeredWindowAttributes( HWND, COLORREF, BYTE, DWORD );
BOOL BW_UpdateLayeredWindow( HWND, const UPDATELAYEREDWINDOWINFO *, const RECT * );
LRESULT BW_SysCommand( HWND, WPARAM, LPARAM );
LRESULT BW_WindowMessage( HWND, UINT, WPARAM, LPARAM );
void on_configure( const struct bw32_notice * );
void on_focus( const struct bw32_notice * );
void on_shown( HWND );

/* screen.c */
void BW_SetDesktopWindow( HWND );
LRESULT BW_DesktopWindowProc( HWND, UINT, WPARAM, LPARAM );
BOOL BW_UpdateDisplayDevices( const struct gdi_device_manager *, BOOL, void * );
LONG BW_ChangeDisplaySettings( LPDEVMODEW, LPCWSTR, HWND, DWORD, LPVOID );
UINT64 session_of_desktop(void);
void on_screen( const struct bw32_notice * );
void screen_changed(void);

/* input.c */
INT BW_ToUnicodeEx( UINT, UINT, const BYTE *, LPWSTR, int, UINT, HKL );
UINT BW_MapVirtualKeyEx( UINT, UINT, HKL );
SHORT BW_VkKeyScanEx( WCHAR, HKL );
INT BW_GetKeyNameText( LONG, LPWSTR, INT );
void BW_SetCursor( HWND, HCURSOR );
void BW_DestroyCursorIcon( HCURSOR );
void on_input( const struct bw32_notice * );

/* clipboard.c */
LRESULT BW_ClipboardWindowProc( HWND, UINT, WPARAM, LPARAM );
void on_clipboard( const struct bw32_notice * );

#endif
