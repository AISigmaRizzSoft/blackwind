/* SPDX-License-Identifier: MIT */
/* Goes to full screen and back with F5 as many RPG Maker games do, without
 * switching the screen: a black window over everything, and before it the game's
 * own window without a frame, as large as its shape allows.
 * F6 to F8 make the window itself cover the screen, in the ways of other games.
 * F9 shows the black window once more, which puts it on top.
 * It has an icon from its class, and another one once it was in full screen. */
#ifndef UNICODE
#define UNICODE
#endif
#include <windows.h>

enum { WIDTH = 320, HEIGHT = 208 };
static HWND game, back;
static BOOL full, covers;

static HICON make_icon( COLORREF color )
{
    enum { SIDE = 32 };
    static BYTE mask[SIDE * SIDE / 8], colors[SIDE * SIDE * 4];
    int i, x, y;

    /* A diamond. */
    for (i = 0; i < SIDE * SIDE; i++)
    {
        x = abs( i % SIDE * 2 + 1 - SIDE );
        y = abs( i / SIDE * 2 + 1 - SIDE );
        if (!i) memset( mask, 0, sizeof(mask) );
        if (x + y > SIDE) mask[i / 8] |= 0x80 >> i % 8;
        colors[i * 4] = x + y > SIDE ? 0 : GetBValue( color );
        colors[i * 4 + 1] = x + y > SIDE ? 0 : GetGValue( color );
        colors[i * 4 + 2] = x + y > SIDE ? 0 : GetRValue( color );
    }
    return CreateIcon( GetModuleHandle( NULL ), SIDE, SIDE, 1, 32, mask, colors );
}

static void resize( void )
{
    int sw = GetSystemMetrics( SM_CXSCREEN ), sh = GetSystemMetrics( SM_CYSCREEN );
    RECT r = { 0, 0, WIDTH, HEIGHT };
    int w, h;

    if (full)
    {
        ShowWindow( back, SW_SHOWMAXIMIZED );
        UpdateWindow( back );
        SetWindowLong( game, GWL_STYLE, WS_VISIBLE | WS_CLIPSIBLINGS );
        SetForegroundWindow( game );
        SendMessage( game, WM_SETICON, ICON_BIG, (LPARAM)make_icon( RGB( 90, 220, 120 )));
        w = min( sw, sh * WIDTH / HEIGHT );
        h = min( sh, sw * HEIGHT / WIDTH );
    }
    else
    {
        ShowWindow( back, SW_HIDE );
        SetWindowLong( game, GWL_STYLE, WS_VISIBLE | WS_CLIPSIBLINGS | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX );
        AdjustWindowRect( &r, WS_CAPTION | WS_SYSMENU, FALSE );
        w = r.right - r.left;
        h = r.bottom - r.top;
    }
    SetWindowPos( game, full ? HWND_TOPMOST : HWND_NOTOPMOST, (sw - w) / 2, (sh - h) / 2, w, h, 0 );
}

static void cover( WPARAM how )
{
    int sw = GetSystemMetrics( SM_CXSCREEN ), sh = GetSystemMetrics( SM_CYSCREEN );
    static RECT old;

    if (covers)
    {
        if (how == VK_F8) ShowWindow( game, SW_RESTORE );
        SetWindowLong( game, GWL_STYLE, WS_VISIBLE | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX );
        SetWindowPos( game, HWND_TOP, old.left, old.top, old.right - old.left, old.bottom - old.top, SWP_FRAMECHANGED );
        covers = FALSE;
        return;
    }
    covers = TRUE;
    GetWindowRect( game, &old );
    SetWindowLong( game, GWL_STYLE, WS_VISIBLE | WS_POPUP );
    switch (how)
    {
    case VK_F6:
        SetWindowPos( game, HWND_TOP, 0, 0, sw, sh, SWP_FRAMECHANGED );
        break;
    case VK_F7: /* First larger, then to its place. */
        SetWindowPos( game, 0, 0, 0, sw, sh, SWP_NOMOVE | SWP_NOZORDER );
        Sleep( 100 );
        SetWindowPos( game, 0, 0, 0, 0, 0, SWP_NOSIZE | SWP_NOZORDER );
        break;
    case VK_F8:
        ShowWindow( game, SW_MAXIMIZE );
        break;
    }
}

static LRESULT CALLBACK proc( HWND hwnd, UINT msg, WPARAM wp, LPARAM lp )
{
    static const COLORREF colors[] = { RGB( 200, 60, 60 ), RGB( 60, 160, 80 ), RGB( 60, 90, 200 ), RGB( 220, 180, 40 ) };
    PAINTSTRUCT ps;
    RECT r;
    int i;

    switch (msg)
    {
    case WM_PAINT:
        BeginPaint( hwnd, &ps );
        GetClientRect( hwnd, &r );
        for (i = 0; i < 4; i++)
        {
            RECT part = { r.right * i / 4, 0, r.right * (i + 1) / 4, r.bottom };
            HBRUSH brush = CreateSolidBrush( colors[i] );
            FillRect( ps.hdc, &part, brush );
            DeleteObject( brush );
        }
        EndPaint( hwnd, &ps );
        return 0;
    case WM_SIZE:
        InvalidateRect( hwnd, NULL, FALSE );
        return 0;
    case WM_KEYDOWN:
        if (wp == VK_ESCAPE) DestroyWindow( hwnd );
        if (wp >= VK_F6 && wp <= VK_F8) cover( wp );
        if (wp == VK_F9)
        {
            ShowWindow( back, SW_HIDE );
            Sleep( 100 );
            SetWindowPos( back, HWND_TOPMOST, 0, 0, 0, 0,
                          SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW );
        }
        if (wp != VK_F5) return 0;
        full = !full;
        resize();
        return 0;
    case WM_DESTROY:
        PostQuitMessage( 0 );
        return 0;
    }
    return DefWindowProc( hwnd, msg, wp, lp );
}

int WINAPI WinMain( HINSTANCE instance, HINSTANCE before, LPSTR command, int show )
{
    WNDCLASS class = { .lpfnWndProc = proc, .hInstance = instance, .lpszClassName = L"Player" };
    WNDCLASS black = { .lpfnWndProc = DefWindowProc, .hInstance = instance, .lpszClassName = L"Black" };
    MSG msg;

    class.hCursor = LoadCursor( NULL, IDC_ARROW );
    class.hIcon = make_icon( RGB( 250, 200, 60 ));
    RegisterClass( &class );
    black.hbrBackground = GetStockObject( BLACK_BRUSH );
    RegisterClass( &black );
    back = CreateWindowEx( WS_EX_NOACTIVATE | WS_EX_TOPMOST, black.lpszClassName, L"", WS_POPUP, 0, 0, 0, 0, 0, 0,
                           instance, NULL );
    game = CreateWindow( class.lpszClassName, L"Adventure", WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX, 0, 0, 100, 100,
                         0, 0, instance, NULL );
    resize();
    while (GetMessage( &msg, NULL, 0, 0 ))
    {
        TranslateMessage( &msg );
        DispatchMessage( &msg );
    }
    return 0;
}
