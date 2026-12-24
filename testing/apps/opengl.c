/* SPDX-License-Identifier: MIT */
/* OpenGL in an X11 window, in the ways that apps ask for it. Says what is wrong. */
#include <GL/gl.h>
#include <GL/glx.h>
#include <X11/Xutil.h>
#include <stdio.h>
#include <stdlib.h>

static Display *dpy;

static void need( int ok, const char *what )
{
    if (ok) return;
    fprintf( stderr, "opengl: %s\n", what );
    exit( 1 );
}

static int failed( Display *d, XErrorEvent *e )
{
    char text[200];

    XGetErrorText( d, e->error_code, text, sizeof(text) );
    fprintf( stderr, "opengl: request %d.%d: %s\n", e->request_code, e->minor_code, text );
    exit( 1 );
}

static Window window( Window parent, XVisualInfo *v, int x, int y, int w, int h )
{
    XSetWindowAttributes a = { .colormap = XCreateColormap( dpy, parent, v->visual, AllocNone ) };

    return XCreateWindow( dpy, parent, x, y, w, h, 0, v->depth, InputOutput, v->visual,
                          CWColormap | CWBackPixel | CWBorderPixel, &a );
}

static void triangle( GLXDrawable to, GLXContext context, float r, float g, float b )
{
    need( glXMakeCurrent( dpy, to, context ), "can't draw there" );
    glClearColor( r, g, b, 1 );
    glClear( GL_COLOR_BUFFER_BIT );
    glColor3f( 1, 1, 1 );
    glBegin( GL_TRIANGLES );
    glVertex2f( -0.5f, -0.5f );
    glVertex2f( 0.5f, -0.5f );
    glVertex2f( -0.5f, 0.5f );
    glEnd();
    need( glGetError() == GL_NO_ERROR, "drawing failed" );
}

/* The kind of surface that an app would get, transparent or not. */
static GLXFBConfig config( int depth )
{
    static const int wanted[] = { GLX_DOUBLEBUFFER, True, GLX_RED_SIZE, 8, GLX_ALPHA_SIZE, 8, GLX_DEPTH_SIZE, 24,
                                  GLX_DRAWABLE_TYPE, GLX_WINDOW_BIT | GLX_PIXMAP_BIT | GLX_PBUFFER_BIT, None };
    int i, n;
    GLXFBConfig *all = glXChooseFBConfig( dpy, DefaultScreen( dpy ), wanted, &n );

    need( all && n, "no kind of surface fits" );
    for (i = 0; i < n; i++)
    {
        XVisualInfo *v = glXGetVisualFromFBConfig( dpy, all[i] );

        if (v && v->depth == depth) return all[i];
        /* Nobody should get a transparent window without looking for it. */
        need( i || depth == 32, "the first kind is transparent" );
    }
    need( 0, "no surface of that depth" );
    return NULL;
}

int main( void )
{
    static int old[] = { GLX_RGBA, GLX_DOUBLEBUFFER, GLX_RED_SIZE, 1, GLX_ALPHA_SIZE, 1, GLX_DEPTH_SIZE, 16, None };
    static int single[] = { GLX_RGBA, GLX_RED_SIZE, 8, None };
    static const int version[] = { GLX_CONTEXT_MAJOR_VERSION_ARB, 2, GLX_CONTEXT_MINOR_VERSION_ARB, 1, None };
    static const int size[] = { GLX_PBUFFER_WIDTH, 64, GLX_PBUFFER_HEIGHT, 32, None };
    PFNGLXCREATECONTEXTATTRIBSARBPROC create;
    GLXFBConfig plain, clear;
    GLXContext context, other;
    PFNGLXGETMSCRATEOMLPROC rate;
    int32_t top = 0, bottom = 0;
    XVisualInfo *v;
    Window main, inner, glass, shown;
    GLXPbuffer buffer;
    unsigned int width = 0;
    unsigned char pixel[4];

    need( (dpy = XOpenDisplay( NULL )) != NULL, "no display" );
    XSetErrorHandler( failed );

    /* The oldest way. */
    need( (v = glXChooseVisual( dpy, DefaultScreen( dpy ), single )) != NULL, "no visual without a second buffer" );
    need( (v = glXChooseVisual( dpy, DefaultScreen( dpy ), old )) != NULL, "no visual" );
    need( v->depth == 24, "the visual is transparent" );
    need( (context = glXCreateContext( dpy, v, NULL, True )) != NULL, "no context" );
    need( glXIsDirect( dpy, context ), "the context isn't direct" );
    main = window( DefaultRootWindow( dpy ), v, 0, 0, 320, 160 );
    XStoreName( dpy, main, "OpenGL" );
    XMapWindow( dpy, main );

    /* The newer one, in a window inside a transparent one, as browsers do. */
    plain = config( 24 );
    clear = config( 32 );
    create = (PFNGLXCREATECONTEXTATTRIBSARBPROC)glXGetProcAddressARB( (const GLubyte *)"glXCreateContextAttribsARB" );
    need( create && (other = create( dpy, plain, NULL, True, version )), "no newer context" );
    glass = window( DefaultRootWindow( dpy ), glXGetVisualFromFBConfig( dpy, clear ), 0, 0, 200, 160 );
    XStoreName( dpy, glass, "Glass" );
    inner = window( glass, glXGetVisualFromFBConfig( dpy, plain ), 50, 30, 100, 100 );
    XMapWindow( dpy, inner );
    XMapWindow( dpy, glass );
    shown = glXCreateWindow( dpy, plain, inner, NULL );

    /* And where nobody sees it. */
    buffer = glXCreatePbuffer( dpy, plain, size );
    glXQueryDrawable( dpy, buffer, GLX_WIDTH, &width );
    need( width == 64, "wrong size" );
    triangle( buffer, other, 0, 0.5f, 0 );
    glReadPixels( 1, 1, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, pixel );
    need( pixel[0] == 0 && (pixel[1] == 127 || pixel[1] == 128), "wrong pixels" );
    glXMakeCurrent( dpy, None, NULL );
    glXDestroyPbuffer( dpy, buffer );
    XSync( dpy, False );

    XSelectInput( dpy, main, ExposureMask | KeyPressMask );
    XSelectInput( dpy, glass, ExposureMask | KeyPressMask );
    for (;;)
    {
        XEvent e;

        triangle( main, context, 0, 0, 0.5f );
        glXSwapBuffers( dpy, main );
        /* Chromium asks this for each picture. */
        rate = (PFNGLXGETMSCRATEOMLPROC)glXGetProcAddressARB( (const GLubyte *)"glXGetMscRateOML" );
        need( rate && rate( dpy, main, &top, &bottom ), "no refresh rate" );
        need( bottom > 0 && top == 60 * bottom, "wrong refresh rate" );
        triangle( shown, other, 0.5f, 0, 0 );
        glXSwapBuffers( dpy, shown );
        XNextEvent( dpy, &e );
        if (e.type == KeyPress) break;
    }
    glXMakeCurrent( dpy, None, NULL );
    glXDestroyWindow( dpy, shown );
    glXDestroyContext( dpy, other );
    glXDestroyContext( dpy, context );
    XSync( dpy, False );
    return 0;
}
