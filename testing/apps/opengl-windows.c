/* SPDX-License-Identifier: MIT */
/* OpenGL in a window inside of another one, with a third one over a part of it. Wine then has the graphics card draw out
 * of the way, and puts it together by itself. */
#include <windows.h>
#include <GL/gl.h>

static HWND glass;
static HGLRC context;
static int frames;

static LRESULT CALLBACK handle(HWND w, UINT m, WPARAM wp, LPARAM lp)
{
    if (m == WM_DESTROY) PostQuitMessage(0);
    if (m == WM_TIMER) {
        HDC dc = GetDC(glass);
        wglMakeCurrent(dc, context);
        /* Red first, so that it matters which one is shown. */
        if (frames++ < 5) glClearColor(0.8f, 0.1f, 0.1f, 1);
        else glClearColor(0.1f, 0.7f, 0.2f, 1);
        glClear(GL_COLOR_BUFFER_BIT);
        SwapBuffers(dc);
        ReleaseDC(glass, dc);
        return 0;
    }
    return DefWindowProcA(w, m, wp, lp);
}

static void class(const char *name, COLORREF color, UINT style)
{
    WNDCLASSA c = { .lpfnWndProc = handle, .lpszClassName = name, .style = style, .hbrBackground = CreateSolidBrush(color),
                    .hCursor = LoadCursorA(NULL, (const char *)IDC_ARROW) };
    RegisterClassA(&c);
}

int WINAPI WinMain(HINSTANCE instance, HINSTANCE before, LPSTR args, int show)
{
    PIXELFORMATDESCRIPTOR p = { sizeof(p), 1, PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER, PFD_TYPE_RGBA, 24 };
    HWND top;
    HDC dc;
    MSG m;

    class("top", RGB(40, 60, 160), 0);
    class("glass", RGB(0, 0, 0), CS_OWNDC);
    class("over", RGB(230, 200, 40), 0);
    top = CreateWindowA("top", "Glass inside", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_VISIBLE, 100, 100, 400, 300, 0, 0, 0, 0);
    CreateWindowA("over", "", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS, 150, 100, 120, 60, top, 0, 0, 0);
    glass = CreateWindowA("glass", "", WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS, 40, 30, 200, 160, top, 0, 0, 0);
    dc = GetDC(glass);
    if (!SetPixelFormat(dc, ChoosePixelFormat(dc, &p), &p) || !(context = wglCreateContext(dc))) return 1;
    ReleaseDC(glass, dc);
    SetTimer(top, 1, 50, NULL);
    while (GetMessageA(&m, NULL, 0, 0) > 0) DispatchMessageA(&m);
    return 0;
}
