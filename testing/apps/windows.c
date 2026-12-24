/* SPDX-License-Identifier: MIT */
/* A Windows program that does what tends to go wrong elsewhere: a menu bar and
 * menus, dialogs that belong to a window, a title bar of its own, a window made
 * of pixels with alpha, and a game that switches the screen to 320 by 240, as
 * RPG Maker and others of its time do.
 *
 * It draws only plain colors, and writes to a file what Windows tells it. */
#ifndef UNICODE
#define UNICODE
#endif
#include <windows.h>
#include <windowsx.h>
#include <stdarg.h>
#include <stdio.h>

static FILE *out;
static HINSTANCE instance;
static HWND window, custom, game, splash;

static void say( const char *format, ... )
{
    va_list args;

    va_start( args, format );
    vfprintf( out, format, args );
    va_end( args );
    fputc( '\n', out );
    fflush( out );
}

static void fill( HDC dc, int left, int top, int right, int bottom, COLORREF color )
{
    HBRUSH brush = CreateSolidBrush( color );
    RECT r = { left, top, right, bottom };

    FillRect( dc, &r, brush );
    DeleteObject( brush );
}

enum { ITEM_RED = 1, ITEM_GREEN, ITEM_DIALOG, ITEM_EXIT };

static COLORREF color = RGB( 90, 120, 200 );

static void choose( UINT item )
{
    switch (item)
    {
    case ITEM_RED: color = RGB( 200, 60, 60 ); break;
    case ITEM_GREEN: color = RGB( 60, 160, 80 ); break;
    case ITEM_DIALOG: say( "dialog said %d", MessageBox( window, L"Is it modal?", L"Question", MB_YESNO )); return;
    case ITEM_EXIT: DestroyWindow( window ); return;
    default: return;
    }
    say( "chose %u", item );
    InvalidateRect( window, NULL, TRUE );
}

/* Layered, and with alpha in every pixel. */
static void show_splash(void)
{
    BITMAPINFO info = { { sizeof(info.bmiHeader), 120, -80, 1, 32, BI_RGB } };
    BLENDFUNCTION blend = { AC_SRC_OVER, 0, 255, AC_SRC_ALPHA };
    HDC dc = CreateCompatibleDC( 0 );
    POINT at = { 0, 0 }, to = { 480, 40 };
    SIZE size = { 120, 80 };
    DWORD *bits;
    HBITMAP bitmap = CreateDIBSection( dc, &info, DIB_RGB_COLORS, (void **)&bits, 0, 0 );
    int x, y;

    for (y = 0; y < 80; y++)
        for (x = 0; x < 120; x++)
        {
            DWORD alpha = x * 255 / 119;
            bits[y * 120 + x] = alpha << 24 | alpha << 16 | (alpha / 2) << 8;
        }
    SelectObject( dc, bitmap );
    splash = CreateWindowEx( WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, L"Plain", L"Splash", WS_POPUP, 0, 0,
                             10, 10, window, 0, instance, NULL );
    say( "splash %d", UpdateLayeredWindow( splash, 0, &to, &size, dc, &at, 0, &blend, ULW_ALPHA ));
    ShowWindow( splash, SW_SHOWNOACTIVATE );
    DeleteDC( dc );
    DeleteObject( bitmap );
}

static void start_game(void)
{
    DEVMODE mode = { .dmSize = sizeof(mode) };

    mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL;
    mode.dmPelsWidth = 320;
    mode.dmPelsHeight = 240;
    mode.dmBitsPerPel = 16;
    game = CreateWindowEx( WS_EX_TOPMOST, L"Game", L"Game", WS_POPUP, 0, 0, 100, 100, 0, 0, instance, NULL );
    say( "mode %ld", ChangeDisplaySettings( &mode, CDS_FULLSCREEN ));
    say( "screen %d %d", GetSystemMetrics( SM_CXSCREEN ), GetSystemMetrics( SM_CYSCREEN ));
    SetWindowPos( game, HWND_TOPMOST, 0, 0, 320, 240, SWP_SHOWWINDOW );
    SetForegroundWindow( game );
}

static LRESULT CALLBACK game_proc( HWND hwnd, UINT msg, WPARAM wp, LPARAM lp )
{
    PAINTSTRUCT ps;
    HDC dc;
    int i;

    switch (msg)
    {
    case WM_PAINT:
        dc = BeginPaint( hwnd, &ps );
        fill( dc, 0, 0, 320, 240, RGB( 20, 20, 60 ));
        for (i = 0; i < 16; i++) fill( dc, i * 20, i * 15, i * 20 + 20, i * 15 + 15, RGB( 255 - i * 15, i * 15, 80 ));
        EndPaint( hwnd, &ps );
        return 0;
    case WM_SETCURSOR:
        SetCursor( NULL );
        return TRUE;
    case WM_ACTIVATE:
        say( "game active %d", LOWORD( wp ));
        break;
    case WM_LBUTTONDOWN:
        say( "game clicked %d %d", GET_X_LPARAM( lp ), GET_Y_LPARAM( lp ));
        return 0;
    case WM_KEYDOWN:
        if (wp == VK_ESCAPE) DestroyWindow( hwnd );
        return 0;
    case WM_DESTROY:
        ChangeDisplaySettings( NULL, 0 );
        say( "screen %d %d", GetSystemMetrics( SM_CXSCREEN ), GetSystemMetrics( SM_CYSCREEN ));
        return 0;
    }
    return DefWindowProc( hwnd, msg, wp, lp );
}

/* As browsers and many others do it: the frame is gone, and the top 30 pixels
 * say that they are the title bar. */
static LRESULT CALLBACK custom_proc( HWND hwnd, UINT msg, WPARAM wp, LPARAM lp )
{
    PAINTSTRUCT ps;
    RECT r;
    POINT p;
    HDC dc;

    switch (msg)
    {
    case WM_NCCALCSIZE:
        if (wp) return 0;
        break;
    case WM_NCHITTEST:
        p.x = GET_X_LPARAM( lp );
        p.y = GET_Y_LPARAM( lp );
        ScreenToClient( hwnd, &p );
        GetClientRect( hwnd, &r );
        if (p.x > r.right - 10 && p.y > r.bottom - 10) return HTBOTTOMRIGHT;
        if (p.y < 30) return p.x > r.right - 30 ? HTCLOSE : HTCAPTION;
        return HTCLIENT;
    case WM_NCLBUTTONDOWN:
        if (wp == HTCLOSE)
        {
            say( "custom closed itself" );
            DestroyWindow( hwnd );
            return 0;
        }
        break;
    case WM_ENTERSIZEMOVE:
        say( "custom drag" );
        break;
    case WM_EXITSIZEMOVE:
        GetWindowRect( hwnd, &r );
        say( "custom dropped %ld %ld %ld %ld", r.left, r.top, r.right, r.bottom );
        break;
    case WM_SIZE:
        InvalidateRect( hwnd, NULL, TRUE );
        break;
    case WM_PAINT:
        dc = BeginPaint( hwnd, &ps );
        GetClientRect( hwnd, &r );
        fill( dc, 0, 0, r.right, 30, RGB( 40, 40, 40 ));
        fill( dc, r.right - 30, 0, r.right, 30, RGB( 200, 60, 60 ));
        fill( dc, 0, 30, r.right, r.bottom, RGB( 240, 220, 160 ));
        EndPaint( hwnd, &ps );
        return 0;
    }
    return DefWindowProc( hwnd, msg, wp, lp );
}

static LRESULT CALLBACK window_proc( HWND hwnd, UINT msg, WPARAM wp, LPARAM lp )
{
    TRACKMOUSEEVENT track = { sizeof(track), TME_LEAVE, hwnd };
    PAINTSTRUCT ps;
    HMENU menu;
    HDC dc;
    RECT r;
    POINT p;

    switch (msg)
    {
    case WM_PAINT:
        dc = BeginPaint( hwnd, &ps );
        GetClientRect( hwnd, &r );
        fill( dc, 0, 0, r.right, r.bottom, RGB( 230, 230, 235 ));
        fill( dc, 10, 10, r.right - 10, r.bottom - 10, color );
        EndPaint( hwnd, &ps );
        return 0;
    case WM_ERASEBKGND:
        return 1;
    case WM_SIZE:
        InvalidateRect( hwnd, NULL, TRUE );
        say( "size %d", (int)wp );
        return 0;
    case WM_ACTIVATE:
        say( "active %d", LOWORD( wp ));
        break;
    case WM_MOUSEMOVE:
        TrackMouseEvent( &track );
        break;
    case WM_MOUSELEAVE:
        say( "leave" );
        break;
    case WM_MOUSEWHEEL:
        say( "wheel %d", GET_WHEEL_DELTA_WPARAM( wp ));
        break;
    case WM_COMMAND:
        choose( LOWORD( wp ));
        return 0;
    case WM_RBUTTONUP:
        menu = CreatePopupMenu();
        AppendMenu( menu, MF_STRING, ITEM_RED, L"Red" );
        AppendMenu( menu, MF_STRING, ITEM_GREEN, L"Green" );
        GetCursorPos( &p );
        choose( TrackPopupMenu( menu, TPM_RETURNCMD, p.x, p.y, 0, hwnd, NULL ));
        DestroyMenu( menu );
        return 0;
    case WM_LBUTTONDOWN:
        say( "clicked" );
        return 0;
    case WM_INITMENUPOPUP:
        say( "menu" );
        break;
    case WM_CHAR:
        say( "char %u", (UINT)wp );
        switch (wp)
        {
        case 'd':
            choose( ITEM_DIALOG );
            break;
        case 'c':
            custom = CreateWindow( L"Custom", L"Custom", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 100, 200, 150, 0, 0,
                                   instance, NULL );
            /* Windows asks for the frame in the old way first, so everybody does this. */
            SetWindowPos( custom, 0, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER );
            break;
        case 'g':
            start_game();
            break;
        case 's':
            show_splash();
            break;
        }
        return 0;
    case WM_DESTROY:
        say( "end" );
        PostQuitMessage( 0 );
        return 0;
    }
    return DefWindowProc( hwnd, msg, wp, lp );
}

static void add_class( const WCHAR *name, WNDPROC proc )
{
    WNDCLASS c = { .lpfnWndProc = proc, .hInstance = instance, .lpszClassName = name };

    c.hCursor = LoadCursor( 0, IDC_ARROW );
    RegisterClass( &c );
}

int WINAPI WinMain( HINSTANCE this_one, HINSTANCE none, LPSTR line, int show )
{
    HMENU bar = CreateMenu(), menu = CreatePopupMenu();
    MSG msg;

    if (!(out = fopen( line, "w" ))) return 1;
    instance = this_one;
    add_class( L"Main", window_proc );
    add_class( L"Custom", custom_proc );
    add_class( L"Game", game_proc );
    add_class( L"Plain", DefWindowProc );
    AppendMenu( menu, MF_STRING, ITEM_RED, L"&Red" );
    AppendMenu( menu, MF_STRING, ITEM_DIALOG, L"&Dialog" );
    AppendMenu( menu, MF_STRING, ITEM_EXIT, L"E&xit" );
    AppendMenu( bar, MF_POPUP, (UINT_PTR)menu, L"&Things" );
    say( "screen %d %d", GetSystemMetrics( SM_CXSCREEN ), GetSystemMetrics( SM_CYSCREEN ));
    window = CreateWindow( L"Main", L"Windows program", WS_OVERLAPPEDWINDOW, 150, 60, 300, 220, 0, bar, instance,
                           NULL );
    ShowWindow( window, SW_SHOWNORMAL );
    while (GetMessage( &msg, 0, 0, 0 ) > 0)
    {
        TranslateMessage( &msg );
        DispatchMessage( &msg );
    }
    return 0;
}
