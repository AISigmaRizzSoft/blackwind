/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Windows: what they are like, and what is in them. */
#include "unix.h"

/* The window's pixels. Wine 9.0 lets the driver make and keep them. A newer
 * Wine keeps them itself, larger than the window, and hands them over to be
 * copied here. */
struct surface
{
#if BW_NEW_WINE
    LONG ref;
#else
    struct window_surface header;
#endif
    HWND hwnd;
    pthread_mutex_t mutex;
    /* The layer knows the window, and this is what it has. */
    BOOL current;
    /* Nothing of it was shown so far. */
    BOOL fresh;
    int width, height;
    RECT bounds;
#if !BW_NEW_WINE
    BITMAPINFO info;
#endif
    UINT *bits;
};

#if BW_NEW_WINE
/* What Wine knows of a window's pixels. */
struct wine_surface
{
    struct window_surface header;
    /* The window has said how it is layered with its pixels. */
    BOOL own_pixels;
};
#endif

struct window
{
    struct list entry;
    HWND hwnd;
    RECT window, client;
    struct surface *surface;
    /* The layer knows it. */
    BOOL told;
    /* It has said how it is layered, by attributes or with its pixels. */
    BOOL layered, own_pixels, has_alpha;
    BYTE alpha;
    INT64 key;
    /* The last notice, and which one its program has seen. */
    struct bw32_notice wanted;
    BOOL is_wanted;
    UINT seen;
};

static struct list windows = LIST_INIT( windows );
/* Taken before that of a surface, and never the other way round. */
static pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
/* The one with the keyboard, if it belongs to this process. */
static HWND volatile focused;
/* Set while a thread only does what the layer already knows. */
static __thread BOOL quiet;

static struct window *find( HWND hwnd )
{
    struct window *w;

    LIST_FOR_EACH_ENTRY( w, &windows, struct window, entry ) if (w->hwnd == hwnd) return w;
    return NULL;
}

static BOOL is_top_level( HWND hwnd )
{
    HWND parent = NtUserGetAncestor( hwnd, GA_PARENT );
    return parent && parent == NtUserGetDesktopWindow();
}

/***********************************************************************
 *           Pixels
 */

static void reset_bounds( struct surface *s )
{
    SetRect( &s->bounds, INT_MAX, INT_MAX, INT_MIN, INT_MIN );
}

static void add_bounds( struct surface *s, const RECT *r )
{
    s->bounds.left = min( s->bounds.left, r->left );
    s->bounds.top = min( s->bounds.top, r->top );
    s->bounds.right = max( s->bounds.right, r->right );
    s->bounds.bottom = max( s->bounds.bottom, r->bottom );
}

/* Shows what has changed. The caller holds the surface's mutex. */
static void show( struct surface *s )
{
    RECT whole, r;

    SetRect( &whole, 0, 0, s->width, s->height );
    r = s->fresh ? whole : s->bounds;
    /* If the layer is still busy, on_shown comes back here. */
    if (s->current && !is_empty( &s->bounds ) &&
        bw32_show( layer, number( s->hwnd ), s->bits, s->width, s->height, rect_to_layer( &r )) == 1)
    {
        s->fresh = FALSE;
        reset_bounds( s );
    }
}

static struct surface *alloc_surface( HWND hwnd, int width, int height )
{
    pthread_mutexattr_t attr;
    struct surface *s;

    if (width < 1 || height < 1 || width > 32767 || height > 32767) return NULL;
    if (!(s = calloc( 1, sizeof(*s) ))) return NULL;
    if (!(s->bits = calloc( (size_t)width * height, 4 )))
    {
        free( s );
        return NULL;
    }
    pthread_mutexattr_init( &attr );
    pthread_mutexattr_settype( &attr, PTHREAD_MUTEX_RECURSIVE );
    pthread_mutex_init( &s->mutex, &attr );
    pthread_mutexattr_destroy( &attr );

    s->hwnd = hwnd;
    s->width = width;
    s->height = height;
    s->fresh = TRUE;
    reset_bounds( s );
    return s;
}

static void free_surface( struct surface *s )
{
    pthread_mutex_destroy( &s->mutex );
    free( s->bits );
    free( s );
}

#if BW_NEW_WINE

static void add_ref( struct surface *s )
{
    InterlockedIncrement( &s->ref );
}

static void release( struct surface *s )
{
    if (!InterlockedDecrement( &s->ref )) free_surface( s );
}

static struct surface *create_surface( HWND hwnd, int width, int height )
{
    struct surface *s = alloc_surface( hwnd, width, height );

    if (s) s->ref = 1;
    return s;
}

#else

static struct surface *from_header( struct window_surface *header )
{
    return CONTAINING_RECORD( header, struct surface, header );
}

static void add_ref( struct surface *s )
{
    window_surface_add_ref( &s->header );
}

static void release( struct surface *s )
{
    window_surface_release( &s->header );
}

static void surface_lock( struct window_surface *header )
{
    pthread_mutex_lock( &from_header( header )->mutex );
}

static void surface_unlock( struct window_surface *header )
{
    pthread_mutex_unlock( &from_header( header )->mutex );
}

static void *surface_get_info( struct window_surface *header, BITMAPINFO *info )
{
    struct surface *s = from_header( header );

    /* Without colors at the end, there is only the header to copy. */
    memcpy( info, &s->info, sizeof(s->info.bmiHeader) );
    return s->bits;
}

static RECT *surface_get_bounds( struct window_surface *header )
{
    return &from_header( header )->bounds;
}

static void surface_set_region( struct window_surface *header, HRGN region )
{
    /* For windows of OpenGL and the like, which this doesn't have. */
}

static void surface_flush( struct window_surface *header )
{
    struct surface *s = from_header( header );

    pthread_mutex_lock( &s->mutex );
    show( s );
    pthread_mutex_unlock( &s->mutex );
}

static void surface_destroy( struct window_surface *header )
{
    free_surface( from_header( header ));
}

static const struct window_surface_funcs surface_funcs =
{
    surface_lock, surface_unlock, surface_get_info, surface_get_bounds, surface_set_region, surface_flush,
    surface_destroy
};

static struct surface *create_surface( HWND hwnd, int width, int height )
{
    struct surface *s = alloc_surface( hwnd, width, height );

    if (!s) return NULL;
    s->header.funcs = &surface_funcs;
    s->header.ref = 1;
    SetRect( &s->header.rect, 0, 0, width, height );
    s->info.bmiHeader.biSize = sizeof(s->info.bmiHeader);
    s->info.bmiHeader.biWidth = width;
    s->info.bmiHeader.biHeight = -height;
    s->info.bmiHeader.biPlanes = 1;
    s->info.bmiHeader.biBitCount = 32;
    s->info.bmiHeader.biCompression = BI_RGB;
    s->info.bmiHeader.biSizeImage = width * height * 4;
    return s;
}

#endif

static void set_current( struct surface *s, BOOL current )
{
    pthread_mutex_lock( &s->mutex );
    s->current = current;
    pthread_mutex_unlock( &s->mutex );
}

/* Takes over a reference. The caller holds the mutex. */
static void replace_surface( struct window *w, struct surface *s )
{
    struct surface *old = w->surface;

    w->surface = s;
    if (!old) return;
    if (old != s) set_current( old, FALSE );
    release( old );
}

void on_shown( HWND hwnd )
{
    struct surface *s = NULL;
    struct window *w;

    pthread_mutex_lock( &mutex );
    if ((w = find( hwnd )) && (s = w->surface)) add_ref( s );
    pthread_mutex_unlock( &mutex );
    if (!s) return;
    pthread_mutex_lock( &s->mutex );
    show( s );
    pthread_mutex_unlock( &s->mutex );
    release( s );
}

/***********************************************************************
 *           What the layer has to know
 */

/* How thick Wine makes the frame of windows with these styles. */
static void frame_of( DWORD style, DWORD ex_style, UINT *top, UINT *side )
{
    NONCLIENTMETRICSW ncm = { .cbSize = sizeof(ncm) };

    *side = 0;
    NtUserSystemParametersInfo( SPI_GETNONCLIENTMETRICS, 0, &ncm, 0 );
    if ((ex_style & (WS_EX_STATICEDGE | WS_EX_DLGMODALFRAME)) == WS_EX_STATICEDGE) *side = 1;
    else if (ex_style & WS_EX_DLGMODALFRAME || style & (WS_THICKFRAME | WS_DLGFRAME)) *side = 2;
    if (style & WS_THICKFRAME) *side += ncm.iBorderWidth + ncm.iPaddedBorderWidth;
    if (style & (WS_BORDER | WS_DLGFRAME) || ex_style & WS_EX_DLGMODALFRAME) ++*side;
    *top = *side;
    if ((style & WS_CAPTION) == WS_CAPTION)
        *top += 1 + (ex_style & WS_EX_TOOLWINDOW ? ncm.iSmCaptionHeight : ncm.iCaptionHeight);
}

static void tell_title( HWND hwnd, const WCHAR *text )
{
    char title[1024];
    int len = 0, count = 0;

    while (text[count] && count < 300) count++;
    if (count) len = ntdll_wcstoumbs( text, count, title, sizeof(title) - 1, FALSE );
    title[max( len, 0 )] = 0;
    bw32_title( layer, number( hwnd ), title );
}

static void tell_region( HWND hwnd, HRGN region )
{
    RGNDATA *data = NULL;
    DWORD size;

    if (region && (size = NtGdiGetRegionData( region, 0, NULL )) && (data = malloc( size )) &&
        NtGdiGetRegionData( region, size, data ))
    {
        C_ASSERT( sizeof(RECT) == sizeof(struct bw32_rect) );
        bw32_shape( layer, number( hwnd ), (struct bw32_rect *)data->Buffer, data->rdh.nCount );
    }
    else bw32_shape( layer, number( hwnd ), NULL, 0 );
    free( data );
}

/* Which one a window is behind, or the front. */
static UINT place_of( HWND hwnd )
{
    BOOL topmost = !!(NtUserGetWindowLongW( hwnd, GWL_EXSTYLE ) & WS_EX_TOPMOST);
    HWND other = hwnd;

    while ((other = NtUserGetWindowRelative( other, GW_HWNDPREV )))
    {
        DWORD style = NtUserGetWindowLongW( other, GWL_STYLE );

        if (!(style & WS_VISIBLE) || style & WS_MINIMIZE) continue;
        if (!(NtUserGetWindowLongW( other, GWL_EXSTYLE ) & WS_EX_TOPMOST) != !topmost) continue;
        /* The layer keeps those in front by itself. */
        if (NtUserGetWindowRelative( other, GW_OWNER ) == hwnd) continue;
        return number( other );
    }
    return 0;
}

static void forget( HWND hwnd )
{
    struct surface *s = NULL;
    BOOL told = FALSE;
    struct window *w;

    pthread_mutex_lock( &mutex );
    if ((w = find( hwnd )))
    {
        list_remove( &w->entry );
        told = w->told;
        s = w->surface;
        if (s) set_current( s, FALSE );
    }
    if (focused == hwnd) focused = 0;
    pthread_mutex_unlock( &mutex );
    if (told) bw32_destroy( layer, number( hwnd ));
    if (s) release( s );
    free( w );
}

/* Tell the layer all about a window, unless it was never visible. */
static void tell( HWND hwnd )
{
    struct bw32_state state = { .size = sizeof(state) };
    WCHAR title[1024];
    struct window *w;
    BOOL is_new, layered;
    INT64 key;
    HRGN region;
    BYTE alpha;
    BOOL has_alpha;

    state.style = NtUserGetWindowLongW( hwnd, GWL_STYLE );
    state.ex_style = NtUserGetWindowLongW( hwnd, GWL_EXSTYLE );
    state.owner = number( NtUserGetWindowRelative( hwnd, GW_OWNER ));
    frame_of( state.style, state.ex_style, &state.frame_top, &state.frame_side );

    pthread_mutex_lock( &mutex );
    if (!(w = find( hwnd )) || (!w->told && !(state.style & WS_VISIBLE)))
    {
        pthread_mutex_unlock( &mutex );
        return;
    }
    state.window = rect_to_layer( &w->window );
    state.client = rect_to_layer( &w->client );
    state.seen = w->seen;
    is_new = !w->told;
    w->told = TRUE;
    layered = w->layered;
    key = w->key;
    alpha = w->alpha;
    has_alpha = w->has_alpha;
    bw32_window( layer, number( hwnd ), &state );
    pthread_mutex_unlock( &mutex );
    if (!is_new) return;

    title[0] = 0;
    NtUserInternalGetWindowText( hwnd, title, ARRAY_SIZE(title) );
    tell_title( hwnd, title );
    if ((region = NtGdiCreateRectRgn( 0, 0, 0, 0 )))
    {
        if (NtUserGetWindowRgnEx( hwnd, region, 0 ) != ERROR) tell_region( hwnd, region );
        NtGdiDeleteObjectApp( region );
    }
    if (layered) bw32_layered( layer, number( hwnd ), alpha, key, has_alpha );
    /* The program may have to be asked, so that waits until it reads its messages. */
    NtUserPostMessage( hwnd, WM_BW_ICON, 0, 0 );
}

/* The window's own icon comes before that of its class. Without either, the desktop
 * may know a better one than Wine's logo. */
static void tell_icon( HWND hwnd )
{
    static const WPARAM types[] = { ICON_BIG, ICON_SMALL2 };
    static const int offsets[] = { GCLP_HICON, GCLP_HICONSM };
    UINT *pixels = NULL;
    ICONINFO icon;
    SIZE size = { 0, 0 };
    HICON handle;
    UINT i;

    for (i = 0; i < 4 && !pixels; i++)
    {
        if (i < 2) handle = (HICON)NtUserMessageCall( hwnd, WM_GETICON, types[i], 0, 0, NtUserSendMessage, FALSE );
        else handle = (HICON)NtUserGetClassLongPtrW( hwnd, offsets[i - 2] );
        if (!handle || !NtUserGetIconInfo( handle, &icon, NULL, NULL, NULL, 0 )) continue;
        pixels = icon_pixels( &icon, &size );
        if (icon.hbmColor) NtGdiDeleteObjectApp( icon.hbmColor );
        if (icon.hbmMask) NtGdiDeleteObjectApp( icon.hbmMask );
    }
    bw32_icon( layer, number( hwnd ), pixels, size.cx, size.cy );
    free( pixels );
}

/***********************************************************************
 *           What Wine calls
 */

/* Says where a window is now, and shows its pixels. Takes over a reference. */
static void show_window( HWND hwnd, HWND after, UINT flags, struct surface *s, BOOL own_pixels )
{
    tell( hwnd );
    if (NtUserGetWindowLongW( hwnd, GWL_STYLE ) & WS_VISIBLE)
    {
        /* One that appears without being activated says nothing about its place. */
        if ((!(flags & SWP_NOZORDER) || flags & SWP_SHOWWINDOW) && !quiet)
            bw32_stack( layer, number( hwnd ), after == HWND_BOTTOM ? 1 : place_of( hwnd ));
        if (s)
        {
            pthread_mutex_lock( &s->mutex );
            if (!s->current && own_pixels) SetRect( &s->bounds, 0, 0, s->width, s->height );
            s->current = TRUE;
            pthread_mutex_unlock( &s->mutex );
            /* A newer Wine may have handed over pixels before it was visible. */
            if (own_pixels || BW_NEW_WINE)
            {
                pthread_mutex_lock( &s->mutex );
                show( s );
                pthread_mutex_unlock( &s->mutex );
            }
        }
    }
    else if (s) set_current( s, FALSE );
    if (s) release( s );
}

#if BW_NEW_WINE

/* The window's size, cut off where Wine cuts off its pixels. */
static void size_of( const struct window_rects *rects, const struct window_surface *surface, int *width, int *height )
{
    *width = min( rects->visible.right - rects->visible.left, surface->rect.right );
    *height = min( rects->visible.bottom - rects->visible.top, surface->rect.bottom );
}

static BOOL surface_flush( struct window_surface *header, const RECT *rect, const RECT *dirty,
                           const BITMAPINFO *color_info, const void *color_bits, BOOL shape_changed,
                           const BITMAPINFO *shape_info, const void *shape_bits )
{
    struct wine_surface *wine = CONTAINING_RECORD( header, struct wine_surface, header );
    INT64 key = header->color_key == CLR_INVALID ? -1 : header->color_key;
    int stride = color_info->bmiHeader.biWidth, rows = abs( color_info->bmiHeader.biHeight ), y;
    struct surface *s = NULL;
    struct window *w;
    RECT r, whole;

    pthread_mutex_lock( &mutex );
    if ((w = find( header->hwnd )) && (s = w->surface))
    {
        add_ref( s );
        /* Those that bring their pixels say their color key only here. */
        if (wine->own_pixels && w->key != key)
        {
            w->key = key;
            if (w->told) bw32_layered( layer, number( header->hwnd ), w->alpha, key, w->has_alpha );
        }
    }
    pthread_mutex_unlock( &mutex );
    /* Not placed yet: keep it as changed. */
    if (!s) return FALSE;

    pthread_mutex_lock( &s->mutex );
    SetRect( &whole, 0, 0, min( s->width, stride ), min( s->height, rows ));
    r = *dirty;
    OffsetRect( &r, header->rect.left, header->rect.top );
    /* What is new here needs all of it. */
    if (s->fresh) r = whole;
    r.left = max( r.left, whole.left );
    r.top = max( r.top, whole.top );
    r.right = min( r.right, whole.right );
    r.bottom = min( r.bottom, whole.bottom );
    if (!is_empty( &r ))
    {
        for (y = r.top; y < r.bottom; y++)
            memcpy( s->bits + (size_t)y * s->width + r.left, (const UINT *)color_bits + (size_t)y * stride + r.left,
                    (r.right - r.left) * 4 );
        add_bounds( s, &r );
    }
    show( s );
    pthread_mutex_unlock( &s->mutex );
    release( s );
    return TRUE;
}

static void surface_set_clip( struct window_surface *header, const RECT *rects, UINT count )
{
    /* For windows of OpenGL and the like, which this doesn't have. */
}

static void surface_destroy( struct window_surface *header )
{
}

static const struct window_surface_funcs surface_funcs =
{
    sizeof(struct wine_surface), surface_set_clip, surface_flush, surface_destroy
};

BOOL BW_WindowPosChanging( HWND hwnd, UINT flags, BOOL shaped, const struct window_rects *rects )
{
    struct window *w;

    if (!is_top_level( hwnd )) return FALSE;

    pthread_mutex_lock( &mutex );
    if (!(w = find( hwnd )) && (w = calloc( 1, sizeof(*w) )))
    {
        w->hwnd = hwnd;
        w->window = rects->window;
        w->client = rects->client;
        w->key = -1;
        list_add_head( &windows, &w->entry );
    }
    pthread_mutex_unlock( &mutex );
    return w != NULL;
}

/* Wine only asks for those that are visible or bring their pixels. */
BOOL BW_CreateWindowSurface( HWND hwnd, BOOL layered, const RECT *surface_rect, struct window_surface **surface )
{
    char buffer[FIELD_OFFSET( BITMAPINFO, bmiColors[256] )];
    BITMAPINFO *info = (BITMAPINFO *)buffer;
    struct window_surface *previous = *surface, *header;

    if (!is_top_level( hwnd ) || NtUserGetWindowLongW( hwnd, GWL_STYLE ) & WS_MINIMIZE) return TRUE;
    if (previous && previous->funcs == &surface_funcs)
    {
        if (layered) CONTAINING_RECORD( previous, struct wine_surface, header )->own_pixels = TRUE;
        return TRUE;
    }

    memset( buffer, 0, sizeof(buffer) );
    info->bmiHeader.biSize = sizeof(info->bmiHeader);
    info->bmiHeader.biWidth = surface_rect->right;
    info->bmiHeader.biHeight = -surface_rect->bottom;
    info->bmiHeader.biPlanes = 1;
    info->bmiHeader.biBitCount = 32;
    info->bmiHeader.biCompression = BI_RGB;
    info->bmiHeader.biSizeImage = surface_rect->right * surface_rect->bottom * 4;
    if (!(header = window_surface_create( &surface_funcs, hwnd, surface_rect, info, 0 ))) return TRUE;
    CONTAINING_RECORD( header, struct wine_surface, header )->own_pixels = layered;
    if (previous) window_surface_release( previous );
    *surface = header;
    return TRUE;
}

void BW_WindowPosChanged( HWND hwnd, HWND after, HWND owner_hint, UINT flags, const struct window_rects *rects,
                          struct window_surface *surface )
{
    struct surface *s = NULL;
    struct window *w;
    BOOL own_pixels, is_new = FALSE;
    int width, height;

    if (!is_top_level( hwnd )) return;
    if (surface && surface->funcs != &surface_funcs) surface = NULL;

    pthread_mutex_lock( &mutex );
    if (!(w = find( hwnd )))
    {
        pthread_mutex_unlock( &mutex );
        return;
    }
    w->window = rects->window;
    w->client = rects->client;
    own_pixels = w->own_pixels;
    if (surface && !(NtUserGetWindowLongW( hwnd, GWL_STYLE ) & WS_MINIMIZE))
    {
        size_of( rects, surface, &width, &height );
        if ((s = w->surface) && s->width == width && s->height == height) add_ref( s );
        else is_new = (s = create_surface( hwnd, width, height )) != NULL;
    }
    replace_surface( w, s );
    if (s) add_ref( s );
    pthread_mutex_unlock( &mutex );

    show_window( hwnd, after, flags, s, own_pixels );
    /* A new one has nothing yet, and Wine only hands over what gets painted. */
    if (is_new && !own_pixels)
        NtUserRedrawWindow( hwnd, NULL, 0, RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN );
}

#else

BOOL BW_WindowPosChanging( HWND hwnd, HWND after, UINT flags, const RECT *window_rect, const RECT *client_rect,
                           RECT *visible_rect, struct window_surface **surface )
{
    int width = window_rect->right - window_rect->left, height = window_rect->bottom - window_rect->top;
    DWORD style = NtUserGetWindowLongW( hwnd, GWL_STYLE );
    BOOL visible = (style & WS_VISIBLE || flags & SWP_SHOWWINDOW) && !(flags & SWP_HIDEWINDOW);
    struct surface *s = NULL;
    struct window *w;

    if (!is_top_level( hwnd )) return TRUE;

    pthread_mutex_lock( &mutex );
    if (!(w = find( hwnd )) && (w = calloc( 1, sizeof(*w) )))
    {
        w->hwnd = hwnd;
        w->window = *window_rect;
        w->client = *client_rect;
        w->key = -1;
        list_add_head( &windows, &w->entry );
    }
    /* Wine comes with one that shows nothing. */
    if (*surface) window_surface_release( *surface );
    *surface = NULL;
    /* Those that bring their pixels do it only once, and often before they are visible. */
    if (w && (visible || w->own_pixels) && !(style & WS_MINIMIZE))
    {
        if ((s = w->surface) && s->width == width && s->height == height)
            add_ref( s );
        else s = create_surface( hwnd, width, height );
    }
    pthread_mutex_unlock( &mutex );
    if (s) *surface = &s->header;
    return TRUE;
}

void BW_WindowPosChanged( HWND hwnd, HWND after, UINT flags, const RECT *window_rect, const RECT *client_rect,
                          const RECT *visible_rect, const RECT *valid_rects, struct window_surface *surface )
{
    struct surface *s = NULL;
    struct window *w;
    BOOL own_pixels;

    if (!is_top_level( hwnd )) return;

    pthread_mutex_lock( &mutex );
    if (!(w = find( hwnd )))
    {
        pthread_mutex_unlock( &mutex );
        return;
    }
    w->window = *window_rect;
    w->client = *client_rect;
    own_pixels = w->own_pixels;
    if (surface && surface->funcs == &surface_funcs)
    {
        s = from_header( surface );
        add_ref( s );
    }
    replace_surface( w, s );
    if (s) add_ref( s );
    pthread_mutex_unlock( &mutex );

    show_window( hwnd, after, flags, s, own_pixels );
}

#endif

void BW_DestroyWindow( HWND hwnd )
{
    forget( hwnd );
}

void BW_SetParent( HWND hwnd, HWND parent, HWND old )
{
    /* As part of another window it is drawn there. */
    if (parent != NtUserGetDesktopWindow()) forget( hwnd );
}

static BOOL is_told( HWND hwnd )
{
    struct window *w;
    BOOL ret;

    pthread_mutex_lock( &mutex );
    ret = (w = find( hwnd )) && w->told;
    pthread_mutex_unlock( &mutex );
    return ret;
}

void BW_SetWindowStyle( HWND hwnd, INT offset, STYLESTRUCT *style )
{
    if (offset == GWL_EXSTYLE && (style->styleOld ^ style->styleNew) & WS_EX_LAYERED)
    {
        struct window *w;

        /* It has to say again how. */
        pthread_mutex_lock( &mutex );
        if ((w = find( hwnd ))) w->layered = w->own_pixels = w->has_alpha = FALSE;
        pthread_mutex_unlock( &mutex );
    }
    if (is_told( hwnd )) tell( hwnd );
}

void BW_SetWindowText( HWND hwnd, LPCWSTR text )
{
    if (is_told( hwnd )) tell_title( hwnd, text );
}

/* Newer versions of Wine come with the pictures, but also with its logo if there are none. */
#if BW_NEW_WINE
void BW_SetWindowIcons( HWND hwnd, HICON big, const ICONINFO *big_info, HICON small, const ICONINFO *small_info )
#else
void BW_SetWindowIcon( HWND hwnd, UINT type, HICON icon )
#endif
{
    if (is_told( hwnd )) NtUserPostMessage( hwnd, WM_BW_ICON, 0, 0 );
}

void BW_SetWindowRgn( HWND hwnd, HRGN region, BOOL redraw )
{
    if (is_told( hwnd )) tell_region( hwnd, region );
}

static void give_focus( HWND hwnd )
{
    hwnd = NtUserGetAncestor( hwnd, GA_ROOT );
    if (quiet || hwnd == focused || hwnd != NtUserGetForegroundWindow() || !is_told( hwnd )) return;
    /* Wine picks these too when another one closes, which Windows doesn't. Keys arrive in any case. */
    if (NtUserGetWindowLongW( hwnd, GWL_EXSTYLE ) & WS_EX_NOACTIVATE) return;
    bw32_foreground( layer, number( hwnd ));
}

#if BW_NEW_WINE
void BW_ActivateWindow( HWND hwnd, HWND previous )
{
    give_focus( hwnd );
}
#else
void BW_SetFocus( HWND hwnd )
{
    give_focus( hwnd );
}
#endif

/* Keep it for when the window is told, or tell it now. */
static void set_layered( HWND hwnd, BYTE alpha, INT64 key, BOOL own_pixels, BOOL has_alpha )
{
    struct window *w;

    pthread_mutex_lock( &mutex );
    if ((w = find( hwnd )))
    {
        BOOL same = w->layered && w->alpha == alpha && w->key == key && w->has_alpha == has_alpha;

        w->layered = TRUE;
        w->alpha = alpha;
        w->key = key;
        w->own_pixels = own_pixels;
        w->has_alpha = has_alpha;
        if (w->told && !same) bw32_layered( layer, number( hwnd ), alpha, key, has_alpha );
    }
    pthread_mutex_unlock( &mutex );
}

void BW_SetLayeredWindowAttributes( HWND hwnd, COLORREF key, BYTE alpha, DWORD flags )
{
    set_layered( hwnd, flags & LWA_ALPHA ? alpha : 255, flags & LWA_COLORKEY ? color_to_layer( key ) : -1, FALSE,
                 FALSE );
}

#if BW_NEW_WINE
/* Wine puts the pixels where surface_flush gets them. */
void BW_UpdateLayeredWindow( HWND hwnd, BYTE alpha, UINT flags )
{
    struct window *w;
    INT64 key = -1;

    pthread_mutex_lock( &mutex );
    if ((w = find( hwnd ))) key = w->key;
    pthread_mutex_unlock( &mutex );
    set_layered( hwnd, flags & ULW_ALPHA ? alpha : 255, flags & ULW_COLORKEY ? key : -1, TRUE,
                 !!(flags & ULW_ALPHA) );
}
#else
BOOL BW_UpdateLayeredWindow( HWND hwnd, const UPDATELAYEREDWINDOWINFO *info, const RECT *window_rect )
{
    BLENDFUNCTION blend = { AC_SRC_OVER, 0, 255, 0 };
    int width = window_rect->right - window_rect->left, height = window_rect->bottom - window_rect->top;
    HBITMAP dib = 0;
    struct surface *s = NULL;
    struct window *w;
    RECT r, from;
    void *bits;
    BOOL ret = FALSE;
    HDC hdc = 0;

    set_layered( hwnd, 255, info->dwFlags & ULW_COLORKEY ? color_to_layer( info->crKey ) : -1, TRUE,
                 !!(info->dwFlags & ULW_ALPHA) );
    pthread_mutex_lock( &mutex );
    if ((w = find( hwnd )))
    {
        s = w->surface;
        if (!s || s->width != width || s->height != height)
        {
            if ((s = create_surface( hwnd, width, height ))) replace_surface( w, s );
        }
        if (s) add_ref( s );
    }
    pthread_mutex_unlock( &mutex );
    if (!s) return FALSE;
    if (!info->hdcSrc)
    {
        release( s );
        return TRUE;
    }

    /* Copy or blend it onto nothing. */
    SetRect( &r, 0, 0, s->width, s->height );
    if (!(dib = NtGdiCreateDIBSection( info->hdcDst, NULL, 0, &s->info, DIB_RGB_COLORS, 0, 0, 0, &bits ))) goto done;
    if (!(hdc = NtGdiCreateCompatibleDC( 0 ))) goto done;
    NtGdiSelectBitmap( hdc, dib );
    pthread_mutex_lock( &s->mutex );
    if (info->prcDirty)
    {
        r.left = max( r.left, info->prcDirty->left );
        r.top = max( r.top, info->prcDirty->top );
        r.right = min( r.right, info->prcDirty->right );
        r.bottom = min( r.bottom, info->prcDirty->bottom );
        memcpy( bits, s->bits, s->info.bmiHeader.biSizeImage );
        NtGdiPatBlt( hdc, r.left, r.top, r.right - r.left, r.bottom - r.top, BLACKNESS );
    }
    from = r;
    if (info->pptSrc) OffsetRect( &from, info->pptSrc->x, info->pptSrc->y );
    NtGdiTransformPoints( info->hdcSrc, (POINT *)&from, (POINT *)&from, 2, NtGdiDPtoLP );
    if (info->dwFlags & ULW_ALPHA) blend = *info->pblend;
    ret = is_empty( &r ) ||
          NtGdiAlphaBlend( hdc, r.left, r.top, r.right - r.left, r.bottom - r.top, info->hdcSrc, from.left, from.top,
                           from.right - from.left, from.bottom - from.top, *(DWORD *)&blend, 0 );
    if (ret && !is_empty( &r ))
    {
        memcpy( s->bits, bits, s->info.bmiHeader.biSizeImage );
        add_bounds( s, &r );
    }
    if (NtUserGetWindowLongW( hwnd, GWL_STYLE ) & WS_VISIBLE && is_told( hwnd )) s->current = TRUE;
    show( s );
    pthread_mutex_unlock( &s->mutex );
done:
    if (hdc) NtGdiDeleteObjectApp( hdc );
    if (dib) NtGdiDeleteObjectApp( dib );
    release( s );
    return ret;
}
#endif

/* The edges a WMSZ_ value stands for, from left, right, top and bottom of the layer. */
static const BYTE edges[] =
{
    0, BW32_LEFT, BW32_RIGHT, BW32_TOP, BW32_TOP | BW32_LEFT, BW32_TOP | BW32_RIGHT, BW32_BOTTOM,
    BW32_BOTTOM | BW32_LEFT, BW32_BOTTOM | BW32_RIGHT
};

static LRESULT sys_command( HWND hwnd, WPARAM wparam )
{
    UINT how = wparam & 0xf;

    /* Without a number, it is by the keyboard, which Wine does alone. */
    if (!how || !is_told( hwnd )) return -1;
    switch (wparam & 0xfff0)
    {
    case SC_MOVE:
        bw32_drag( layer, number( hwnd ), 0 );
        return 0;
    case SC_SIZE:
        if (how >= ARRAY_SIZE(edges)) return -1;
        bw32_drag( layer, number( hwnd ), edges[how] );
        return 0;
    }
    return -1;
}

#if BW_NEW_WINE
LRESULT BW_SysCommand( HWND hwnd, WPARAM wparam, LPARAM lparam, const POINT *pos )
{
    return sys_command( hwnd, wparam );
}
#else
LRESULT BW_SysCommand( HWND hwnd, WPARAM wparam, LPARAM lparam )
{
    return sys_command( hwnd, wparam );
}
#endif

/***********************************************************************
 *           What the layer wants
 */

void on_configure( const struct bw32_notice *notice )
{
    HWND hwnd = window( notice->window );
    struct window *w;
    BOOL post = FALSE;

    /* Only the last one counts, if its thread is slow. */
    pthread_mutex_lock( &mutex );
    if ((w = find( hwnd )))
    {
        w->wanted = *notice;
        post = !w->is_wanted;
        w->is_wanted = TRUE;
    }
    pthread_mutex_unlock( &mutex );
    if (post) NtUserPostMessage( hwnd, WM_BW_CONFIGURE, 0, 0 );
}

static void configure( HWND hwnd )
{
    UINT flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
    struct bw32_notice wanted;
    struct window *w;
    DWORD style;
    RECT r;
    UINT i;

    pthread_mutex_lock( &mutex );
    if (!(w = find( hwnd )) || !w->is_wanted)
    {
        pthread_mutex_unlock( &mutex );
        return;
    }
    w->is_wanted = FALSE;
    wanted = w->wanted;
    pthread_mutex_unlock( &mutex );

    SetRect( &r, wanted.rect.left, wanted.rect.top, wanted.rect.right, wanted.rect.bottom );
    if (wanted.edges)
    {
        for (i = 1; i < ARRAY_SIZE(edges); i++)
            if (edges[i] == wanted.edges)
                NtUserMessageCall( hwnd, WM_SIZING, i, (LPARAM)&r, 0, NtUserSendMessage, FALSE );
    }
    style = NtUserGetWindowLongW( hwnd, GWL_STYLE );
    if (!(style & WS_MAXIMIZE) != !wanted.on)
    {
        NtUserSetWindowLong( hwnd, GWL_STYLE, style ^ WS_MAXIMIZE, FALSE );
        flags |= SWP_FRAMECHANGED;
    }

    pthread_mutex_lock( &mutex );
    if ((w = find( hwnd ))) w->seen = wanted.number;
    pthread_mutex_unlock( &mutex );
    NtUserSetWindowPos( hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, flags );
    /* Also if nothing has changed: it waits for this. */
    if (is_told( hwnd )) tell( hwnd );
}

void on_focus( const struct bw32_notice *notice )
{
    HWND hwnd = window( notice->window );

    if (notice->on) focused = hwnd;
    else if (focused == hwnd) focused = 0;
    NtUserPostMessage( hwnd, WM_BW_FOCUS, notice->on, 0 );
}

static void focus( HWND hwnd, BOOL on )
{
    quiet = TRUE;
    if (on && focused == hwnd)
    {
        NtUserSetForegroundWindow( hwnd );
        NtUserSetWindowPos( hwnd, HWND_TOP, 0, 0, 0, 0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER );
    }
    /* If it went to another window of the program, that one is told as well. */
    if (!on && !focused && NtUserGetForegroundWindow() == hwnd)
    {
        if (!(NtUserGetWindowLongW( hwnd, GWL_STYLE ) & WS_MINIMIZE))
            NtUserMessageCall( hwnd, WM_CANCELMODE, 0, 0, 0, NtUserSendMessage, FALSE );
        if (!focused && NtUserGetForegroundWindow() == hwnd) NtUserSetForegroundWindow( NtUserGetDesktopWindow() );
    }
    quiet = FALSE;
}

LRESULT BW_WindowMessage( HWND hwnd, UINT msg, WPARAM wp, LPARAM lp )
{
    switch (msg)
    {
    case WM_BW_CONFIGURE:
        configure( hwnd );
        break;
    case WM_BW_FOCUS:
        focus( hwnd, wp );
        break;
    case WM_BW_ICON:
        if (is_told( hwnd )) tell_icon( hwnd );
        break;
    case WM_BW_SCREEN:
        screen_changed();
        break;
    case WM_BW_CLIPBOARD:
    case WM_BW_WANTED:
        return BW_ClipboardWindowProc( hwnd, msg, wp, lp );
    }
    return 0;
}
