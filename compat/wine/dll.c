/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* The part of the driver that Windows programs see. */
#include <stdarg.h>

#include "ntstatus.h"
#define WIN32_NO_STATUS
#include "windef.h"
#include "winbase.h"
#include "winternl.h"
#include "wine/unixlib.h"

/* In the order of __wine_unix_call_funcs. */
enum { INIT, READ_NOTICES };

static DWORD WINAPI read_notices( void *arg )
{
    WINE_UNIX_CALL( READ_NOTICES, NULL );
    /* The layer is gone, and with it all windows. */
    TerminateProcess( GetCurrentProcess(), 1 );
    return 0;
}

BOOL WINAPI DllMain( HINSTANCE instance, DWORD reason, void *reserved )
{
    HANDLE thread;

    if (reason != DLL_PROCESS_ATTACH) return TRUE;
    DisableThreadLibraryCalls( instance );
    if (__wine_init_unix_call() || WINE_UNIX_CALL( INIT, NULL )) return FALSE;
    if (!(thread = CreateThread( NULL, 0, read_notices, NULL, 0, NULL ))) return FALSE;
    CloseHandle( thread );
    return TRUE;
}
