/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* The clipboard. Wine has one of its own, which a window of explorer.exe keeps
 * the same as the desktop's. */
#include "unix.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <unistd.h>

/* How long the other side may do nothing. */
#define PATIENCE 3000
#define MOST (256u << 20)

static HWND keeper;
static pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
/* From elsewhere, a line for each. Whoever takes it frees it. */
static char *formats;

/* Handles to things of GDI mean nothing to others, and Wine can always make
 * something else out of them. */
static BOOL can_leave( UINT id )
{
    switch (id)
    {
    case CF_BITMAP:
    case CF_METAFILEPICT:
    case CF_PALETTE:
    case CF_ENHMETAFILE:
        return FALSE;
    }
    return id < CF_OWNERDISPLAY || (id >= 0xc000 && id <= 0xffff);
}

static BOOL name_of( UINT id, char *to, int size )
{
    WCHAR name[256];
    int len;

    if (id < 0xc000)
    {
        snprintf( to, size, "#%u", id );
        return TRUE;
    }
    if ((len = NtUserGetClipboardFormatName( id, name, ARRAY_SIZE(name) )) <= 0) return FALSE;
    len = ntdll_wcstoumbs( name, len, to, size - 1, FALSE );
    if (len <= 0) return FALSE;
    to[len] = 0;
    /* Lists have one per line. */
    return !strchr( to, '\n' );
}

static UINT by_name( const char *name )
{
    WCHAR wide[256];
    RTL_ATOM atom;
    int len;

    if (name[0] == '#') return strtoul( name + 1, NULL, 10 );
    if ((len = ntdll_umbstowcs( name, strlen( name ), wide, ARRAY_SIZE(wide) )) <= 0) return 0;
    return NtAddAtom( wide, len * sizeof(WCHAR), &atom ) ? 0 : atom;
}

/* Something was copied by a Windows program. */
static void copied(void)
{
    char list[4096], name[512];
    UINT ids[256], count = 0, i;
    size_t used = 0;

    /* That's what came from the desktop. */
    if (NtUserGetClipboardOwner() == keeper) return;
    if (!NtUserGetUpdatedClipboardFormats( ids, ARRAY_SIZE(ids), &count )) return;
    list[0] = 0;
    for (i = 0; i < count; i++)
    {
        size_t len;

        if (!can_leave( ids[i] ) || !name_of( ids[i], name, sizeof(name) )) continue;
        len = strlen( name );
        if (used + len + 2 > sizeof(list)) break;
        memcpy( list + used, name, len );
        used += len;
        list[used++] = '\n';
        list[used] = 0;
    }
    bw32_copied( layer, list );
}

/* Something was copied elsewhere. Wine asks for it once somebody wants it. */
static void offer(void)
{
    struct set_clipboard_params later = { 0 };
    char *list, *name, *rest;
    UINT id;

    pthread_mutex_lock( &mutex );
    list = formats;
    formats = NULL;
    pthread_mutex_unlock( &mutex );
    if (!list) return;
    if (NtUserOpenClipboard( keeper, 0 ))
    {
        NtUserEmptyClipboard();
        for (name = strtok_r( list, "\n", &rest ); name; name = strtok_r( NULL, "\n", &rest ))
            if ((id = by_name( name )) && can_leave( id )) NtUserSetClipboardData( id, 0, &later );
        NtUserCloseClipboard();
    }
    free( list );
}

static void *read_all( int fd, size_t *size )
{
    struct pollfd wait = { .fd = fd, .events = POLLIN };
    size_t space = 65536;
    char *data = malloc( space ), *more;
    ssize_t got;

    *size = 0;
    while (data)
    {
        if (poll( &wait, 1, PATIENCE ) <= 0) break;
        got = read( fd, data + *size, space - *size );
        if (!got) return data;
        if (got < 0)
        {
            if (errno == EINTR || errno == EAGAIN) continue;
            break;
        }
        if ((*size += got) < space) continue;
        if (space >= MOST || !(more = realloc( data, space *= 2 ))) break;
        data = more;
    }
    free( data );
    return NULL;
}

static void render( UINT id )
{
    struct set_clipboard_params params = { 0 };
    char name[512];
    size_t size;
    int fds[2];

    if (!name_of( id, name, sizeof(name) ) || pipe2( fds, O_CLOEXEC )) return;
    bw32_paste( layer, name, fds[1] );
    params.data = read_all( fds[0], &size );
    params.size = size;
    close( fds[0] );
    if (size) NtUserSetClipboardData( id, 0, &params );
    free( params.data );
}

struct sent
{
    int fd;
    size_t size;
    char data[];
};

/* A thread that knows nothing of Wine, since nobody has to read this soon. */
static void *write_all( void *arg )
{
    struct sent *s = arg;
    struct pollfd wait = { .fd = s->fd, .events = POLLOUT };
    size_t done = 0;
    ssize_t put;
    sigset_t set;

    sigfillset( &set );
    pthread_sigmask( SIG_BLOCK, &set, NULL );
    fcntl( s->fd, F_SETFL, O_NONBLOCK );
    while (done < s->size)
    {
        if (poll( &wait, 1, PATIENCE ) <= 0) break;
        put = write( s->fd, s->data + done, s->size - done );
        if (put > 0) done += put;
        else if (put < 0 && errno != EINTR && errno != EAGAIN) break;
    }
    close( s->fd );
    free( s );
    return NULL;
}

/* Somebody else wants what a Windows program has copied. */
static void give( const char *name, int fd )
{
    struct get_clipboard_params params = { .data_only = TRUE, .size = 65536 };
    struct sent *s = NULL;
    pthread_t thread;
    UINT id = by_name( name );

    if (id && NtUserOpenClipboard( keeper, 0 ))
    {
        for (;;)
        {
            free( s );
            if (!(s = malloc( sizeof(*s) + params.size ))) break;
            params.data = s->data;
            params.data_size = 0;
            if (NtUserGetClipboardData( id, &params ))
            {
                s->size = params.size;
                break;
            }
            if (params.data_size > params.size && params.data_size <= MOST)
            {
                params.size = params.data_size;
                continue;
            }
            free( s );
            s = NULL;
            break;
        }
        NtUserCloseClipboard();
    }
    if (s)
    {
        s->fd = fd;
        if (!pthread_create( &thread, NULL, write_all, s ))
        {
            pthread_detach( thread );
            return;
        }
        free( s );
    }
    close( fd );
}

void on_clipboard( const struct bw32_notice *notice )
{
    char *text = strdup( notice->text );

    if (notice->kind == BW32_CLIPBOARD)
    {
        pthread_mutex_lock( &mutex );
        free( formats );
        formats = text;
        pthread_mutex_unlock( &mutex );
        NtUserPostMessage( keeper, WM_BW_CLIPBOARD, 0, 0 );
    }
    else if (!text || !NtUserPostMessage( keeper, WM_BW_WANTED, notice->fd, (LPARAM)text ))
    {
        free( text );
        close( notice->fd );
    }
}

LRESULT BW_ClipboardWindowProc( HWND hwnd, UINT msg, WPARAM wp, LPARAM lp )
{
    switch (msg)
    {
    case WM_NCCREATE:
        keeper = hwnd;
        NtUserAddClipboardFormatListener( hwnd );
        bw32_keep_clipboard( layer );
        return TRUE;
    case WM_CLIPBOARDUPDATE:
        copied();
        break;
    case WM_RENDERFORMAT:
        render( wp );
        break;
    case WM_BW_CLIPBOARD:
        offer();
        break;
    case WM_BW_WANTED:
        give( (char *)lp, wp );
        free( (char *)lp );
        break;
    case WM_DESTROYCLIPBOARD:
        break;
    }
    return 0;
}
