/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Pointer and keyboard. */
#include "unix.h"

/* Where the pointer was last. Only the thread that reads notices uses it. */
static POINT last;

static void send_input( HWND hwnd, const INPUT *input )
{
#if BW_NEW_WINE
    NtUserSendHardwareInput( hwnd, 0, input, 0 );
#else
    __wine_send_input( hwnd, input, NULL );
#endif
}

static void send_mouse( HWND hwnd, int x, int y, DWORD flags, DWORD data )
{
    INPUT input = { .type = INPUT_MOUSE };

    input.mi.dx = x;
    input.mi.dy = y;
    input.mi.mouseData = data;
    input.mi.dwFlags = flags;
    send_input( hwnd, &input );
}

static void on_leave( HWND hwnd )
{
    struct { int distance, x, y; } best, sides[4];
    RECT r;
    int i;

    /* Programs that want to know when the pointer leaves are told once it is
     * elsewhere. So it goes just outside the closest edge. */
#if BW_NEW_WINE
    if (!NtUserGetWindowRect( hwnd, &r, NtUserGetDpiForWindow( hwnd ) ) || is_empty( &r )) return;
#else
    if (!NtUserGetWindowRect( hwnd, &r ) || is_empty( &r )) return;
#endif
    sides[0].distance = last.x - r.left;
    sides[0].x = r.left - 1;
    sides[0].y = last.y;
    sides[1].distance = r.right - 1 - last.x;
    sides[1].x = r.right;
    sides[1].y = last.y;
    sides[2].distance = last.y - r.top;
    sides[2].x = last.x;
    sides[2].y = r.top - 1;
    sides[3].distance = r.bottom - 1 - last.y;
    sides[3].x = last.x;
    sides[3].y = r.bottom;
    best = sides[0];
    for (i = 1; i < 4; i++) if (sides[i].distance < best.distance) best = sides[i];
    if (best.distance < 0) return;
    send_mouse( NtUserGetDesktopWindow(), best.x, best.y, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, 0 );
}

void on_input( const struct bw32_notice *notice )
{
    static const struct { DWORD down, up, data; } buttons[] =
    {
        { MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0 },
        { MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0 },
        { MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0 },
        { MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1 },
        { MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2 },
    };
    const DWORD move = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
    HWND hwnd = window( notice->window );
    INPUT input = { .type = INPUT_KEYBOARD };
    UINT i;

    switch (notice->kind)
    {
    case BW32_POINTER_MOVE:
        last.x = notice->x;
        last.y = notice->y;
        send_mouse( hwnd, last.x, last.y, move, 0 );
        break;
    case BW32_POINTER_LEAVE:
        on_leave( hwnd );
        break;
    case BW32_BUTTON:
        if ((i = notice->number - 1) >= ARRAY_SIZE(buttons)) break;
        last.x = notice->x;
        last.y = notice->y;
        send_mouse( hwnd, last.x, last.y, move | (notice->on ? buttons[i].down : buttons[i].up), buttons[i].data );
        break;
    case BW32_WHEEL:
        if (notice->y) send_mouse( hwnd, 0, 0, MOUSEEVENTF_WHEEL, -notice->y );
        if (notice->x) send_mouse( hwnd, 0, 0, MOUSEEVENTF_HWHEEL, notice->x );
        break;
    case BW32_KEY:
        input.ki.wScan = notice->scan & 0xff;
        input.ki.wVk = notice->number;
        if (notice->scan >> 8 == 0xe0) input.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
        if (!notice->on) input.ki.dwFlags |= KEYEVENTF_KEYUP;
        send_input( hwnd, &input );
        break;
    }
}

/* The layer knows what is on the keys. For those that are the same everywhere,
 * such as the arrows, Wine uses its own tables. */

INT BW_ToUnicodeEx( UINT key, UINT scan, const BYTE *state, LPWSTR text, int size, UINT flags, HKL layout )
{
    UINT held = 0;

    if (scan & 0x8000) return -2; /* released */
    if (state[VK_SHIFT] & 0x80) held |= 1;
    if (state[VK_CONTROL] & 0x80) held |= 2;
    if (state[VK_MENU] & 0x80) held |= 4;
    if (state[VK_CAPITAL] & 1) held |= 8;
    return bw32_type( layer, key, held, !!(flags & 4), text, size );
}

UINT BW_MapVirtualKeyEx( UINT code, UINT type, HKL layout )
{
    BOOL by_scan = type == MAPVK_VSC_TO_VK || type == MAPVK_VSC_TO_VK_EX;
    UINT info[4];

    if (!bw32_key_info( layer, by_scan, code, info )) return -1;
    switch (type)
    {
    case MAPVK_VK_TO_VSC:
    case MAPVK_VK_TO_VSC_EX:
        return info[0];
    case MAPVK_VSC_TO_VK:
    case MAPVK_VSC_TO_VK_EX:
        return info[1];
    case MAPVK_VK_TO_CHAR:
        return info[2] | info[3] << 31;
    }
    return -1;
}

SHORT BW_VkKeyScanEx( WCHAR c, HKL layout )
{
    int ret = bw32_key_for( layer, c );
    return ret < 0 ? -256 : ret;
}

INT BW_GetKeyNameText( LONG lparam, LPWSTR text, INT size )
{
    UINT info[4], scan = lparam >> 16 & 0xff;

    if (lparam >> 24 & 1) scan |= 0xe000;
    if (size < 2 || !bw32_key_info( layer, TRUE, scan, info ) || info[2] <= ' ' || info[2] > 0xffff) return -1;
    text[0] = info[2];
    text[1] = 0;
    return 1;
}

static pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
static HCURSOR shown = INVALID_HANDLE_VALUE;

/* IDC_ARROW and the others from user32.dll, or 0. */
static UINT standard_cursor( const UNICODE_STRING *module, const UNICODE_STRING *name )
{
    static const WCHAR user32[] = { 'u','s','e','r','3','2','.','d','l','l' };
    const UINT count = ARRAY_SIZE(user32);
    UINT len = module->Length / sizeof(WCHAR), id;

    if (name->Length || len < count || ntdll_wcsnicmp( module->Buffer + len - count, user32, count )) return 0;
    id = LOWORD( name->Buffer );
    return id >= 32512 && id < 32768 ? id : 0;
}

/* As pixels with alpha that their colors are multiplied with. */
static UINT *cursor_pixels( const ICONINFO *icon, SIZE *size )
{
    char buffer[FIELD_OFFSET( BITMAPINFO, bmiColors[2] )];
    BITMAPINFO *info = (BITMAPINFO *)buffer;
    UINT *pixels = NULL, *mask = NULL;
    BOOL has_alpha = FALSE, ok = FALSE;
    int i, count, rows;
    BITMAP bm;
    HDC hdc;

    if (!NtGdiExtGetObjectW( icon->hbmMask, sizeof(bm), &bm )) return NULL;
    /* Without colors, the mask has two halves. */
    rows = abs( bm.bmHeight );
    size->cx = bm.bmWidth;
    size->cy = icon->hbmColor ? rows : rows / 2;
    if (size->cx < 1 || size->cy < 1 || size->cx > 256 || size->cy > 256) return NULL;
    count = size->cx * size->cy;

    memset( buffer, 0, sizeof(buffer) );
    info->bmiHeader.biSize = sizeof(info->bmiHeader);
    info->bmiHeader.biWidth = size->cx;
    info->bmiHeader.biHeight = -rows;
    info->bmiHeader.biPlanes = 1;
    info->bmiHeader.biBitCount = 32;
    info->bmiHeader.biCompression = BI_RGB;
    info->bmiHeader.biSizeImage = size->cx * rows * 4;

    hdc = NtGdiCreateCompatibleDC( 0 );
    if (!(mask = calloc( size->cx * rows, 4 )) || !(pixels = calloc( count, 4 ))) goto done;
    if (!NtGdiGetDIBitsInternal( hdc, icon->hbmMask, 0, rows, mask, info, DIB_RGB_COLORS, 0, 0 )) goto done;
    if (icon->hbmColor)
    {
        if (!NtGdiGetDIBitsInternal( hdc, icon->hbmColor, 0, rows, pixels, info, DIB_RGB_COLORS, 0, 0 )) goto done;
        for (i = 0; i < count; i++) has_alpha |= pixels[i] >> 24 != 0;
    }
    for (i = 0; i < count; i++)
    {
        UINT and = mask[i] & 0xffffff, a, c;

        if (icon->hbmColor && has_alpha)
        {
            c = pixels[i];
            a = c >> 24;
            pixels[i] = a << 24 | (c >> 16 & 0xff) * a / 255 << 16 | (c >> 8 & 0xff) * a / 255 << 8 |
                        (c & 0xff) * a / 255;
            continue;
        }
        c = (icon->hbmColor ? pixels[i] : mask[i + count]) & 0xffffff;
        /* Inverting what is below isn't possible, so that becomes black. */
        if (!and) pixels[i] = 0xff000000 | c;
        else pixels[i] = c ? 0xff000000 : 0;
    }
    ok = TRUE;
done:
    if (hdc) NtGdiDeleteObjectApp( hdc );
    free( mask );
    if (ok) return pixels;
    free( pixels );
    return NULL;
}

void BW_SetCursor( HWND hwnd, HCURSOR cursor )
{
    WCHAR module_text[MAX_PATH], name_text[MAX_PATH];
    UNICODE_STRING module = { 0, sizeof(module_text), module_text };
    UNICODE_STRING name = { 0, sizeof(name_text), name_text };
    ICONINFO icon;
    UINT id, *pixels;
    SIZE size;
    BOOL same;

    pthread_mutex_lock( &mutex );
    same = shown == cursor;
    shown = cursor;
    pthread_mutex_unlock( &mutex );
    if (same) return;

    if (!cursor)
    {
        bw32_pointer( layer, 0 );
        return;
    }
    if (!NtUserGetIconInfo( cursor, &icon, &module, &name, NULL, 0 )) return;
    if ((id = standard_cursor( &module, &name ))) bw32_pointer( layer, id );
    else if ((pixels = cursor_pixels( &icon, &size )))
    {
        bw32_pointer_image( layer, pixels, size.cx, size.cy, min( icon.xHotspot, size.cx - 1 ),
                            min( icon.yHotspot, size.cy - 1 ));
        free( pixels );
    }
    if (icon.hbmColor) NtGdiDeleteObjectApp( icon.hbmColor );
    if (icon.hbmMask) NtGdiDeleteObjectApp( icon.hbmMask );
}

void BW_DestroyCursorIcon( HCURSOR cursor )
{
    /* The next one may get the same handle. */
    pthread_mutex_lock( &mutex );
    if (shown == cursor) shown = INVALID_HANDLE_VALUE;
    pthread_mutex_unlock( &mutex );
}
