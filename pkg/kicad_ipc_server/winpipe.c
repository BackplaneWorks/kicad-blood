/* Cross-platform Windows Named Pipe transport for kicad-blood-ipc.
 * On _WIN32: native overlapped CreateNamedPipeA / ConnectNamedPipe / PeekNamedPipe /
 * ReadFile / WriteFile / OpenProcess (for --parent-pid).
 * On POSIX (Linux/macOS): trivial stubs (main.blood uses std.sys.Unix / std.sys.Net).
 */
#include <stdint.h>
#include <stddef.h>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    char pipe_name[512];
    HANDLE pending;
    OVERLAPPED ov;
    int connecting;
} WinPipeListener;

static int format_pipe_name(const char *raw, size_t len, char *out, size_t out_cap) {
    if (!raw || len == 0 || out_cap < 16) return 0;
    /* Strip optional ipc:// prefix */
    if (len >= 6 && memcmp(raw, "ipc://", 6) == 0) {
        raw += 6;
        len -= 6;
    }
    /* Normalize leading \\.\pipe\ or //./pipe/ */
    int has_prefix = 0;
    if (len >= 9 &&
        (memcmp(raw, "\\\\.\\pipe\\", 9) == 0 || memcmp(raw, "//./pipe/", 9) == 0)) {
        has_prefix = 1;
    }
    size_t pos = 0;
    if (!has_prefix) {
        const char *pfx = "\\\\.\\pipe\\";
        memcpy(out, pfx, 9);
        pos = 9;
        while (len > 0 && (*raw == '/' || *raw == '\\')) {
            raw++;
            len--;
        }
    }
    for (size_t i = 0; i < len && pos + 1 < out_cap; i++) {
        char c = raw[i];
        out[pos++] = (c == '/') ? '\\' : c;
    }
    out[pos] = '\0';
    return pos > 9 ? 1 : 0;
}

static HANDLE create_pipe_instance(const char *name) {
    return CreateNamedPipeA(
        name,
        PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
        PIPE_UNLIMITED_INSTANCES,
        262144,
        262144,
        0,
        NULL
    );
}

static int arm_listener(WinPipeListener *l) {
    l->pending = create_pipe_instance(l->pipe_name);
    if (l->pending == INVALID_HANDLE_VALUE) return 0;
    memset(&l->ov, 0, sizeof(l->ov));
    l->ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    if (!l->ov.hEvent) {
        CloseHandle(l->pending);
        l->pending = INVALID_HANDLE_VALUE;
        return 0;
    }
    BOOL ok = ConnectNamedPipe(l->pending, &l->ov);
    if (ok) {
        SetEvent(l->ov.hEvent);
        l->connecting = 1;
        return 1;
    }
    DWORD err = GetLastError();
    if (err == ERROR_IO_PENDING) {
        l->connecting = 1;
        return 1;
    }
    if (err == ERROR_PIPE_CONNECTED) {
        SetEvent(l->ov.hEvent);
        l->connecting = 1;
        return 1;
    }
    CloseHandle(l->ov.hEvent);
    CloseHandle(l->pending);
    l->pending = INVALID_HANDLE_VALUE;
    l->ov.hEvent = NULL;
    return 0;
}

int64_t kb_winpipe_listen(const uint8_t *name, size_t len) {
    WinPipeListener *l = (WinPipeListener *)calloc(1, sizeof(WinPipeListener));
    if (!l) return 0;
    l->pending = INVALID_HANDLE_VALUE;
    if (!format_pipe_name((const char *)name, len, l->pipe_name, sizeof(l->pipe_name))) {
        free(l);
        return 0;
    }
    if (!arm_listener(l)) {
        free(l);
        return 0;
    }
    return (int64_t)(uintptr_t)l;
}

/* Returns client HANDLE (>0) when connected, 0 when none ready, -1 on error. */
int64_t kb_winpipe_accept(int64_t listener_raw) {
    WinPipeListener *l = (WinPipeListener *)(uintptr_t)listener_raw;
    if (!l || l->pending == INVALID_HANDLE_VALUE) return -1;
    DWORD dummy = 0;
    if (!GetOverlappedResult(l->pending, &l->ov, &dummy, FALSE)) {
        DWORD err = GetLastError();
        if (err == ERROR_IO_INCOMPLETE || err == ERROR_IO_PENDING) return 0;
        /* Reset broken pending instance */
        CloseHandle(l->ov.hEvent);
        CloseHandle(l->pending);
        l->pending = INVALID_HANDLE_VALUE;
        l->ov.hEvent = NULL;
        return arm_listener(l) ? 0 : -1;
    }
    HANDLE client = l->pending;
    CloseHandle(l->ov.hEvent);
    l->pending = INVALID_HANDLE_VALUE;
    l->ov.hEvent = NULL;
    /* Immediately arm next instance for concurrent clients */
    arm_listener(l);
    return (int64_t)(uintptr_t)client;
}

/* Returns >0 bytes read, 0 if no bytes available (non-blocking), -1 on disconnect/error. */
int64_t kb_winpipe_recv(int64_t client_raw, uint8_t *buf, size_t cap) {
    HANDLE h = (HANDLE)(uintptr_t)client_raw;
    if (!h || h == INVALID_HANDLE_VALUE || !buf || cap == 0) return -1;
    DWORD avail = 0;
    if (!PeekNamedPipe(h, NULL, 0, NULL, &avail, NULL)) {
        return -1;
    }
    if (avail == 0) return 0;
    DWORD to_read = (avail < (DWORD)cap) ? avail : (DWORD)cap;
    OVERLAPPED ov;
    memset(&ov, 0, sizeof(ov));
    ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    if (!ov.hEvent) return -1;
    DWORD got = 0;
    BOOL ok = ReadFile(h, buf, to_read, &got, &ov);
    if (!ok) {
        DWORD err = GetLastError();
        if (err == ERROR_IO_PENDING) {
            ok = GetOverlappedResult(h, &ov, &got, TRUE);
        }
    }
    CloseHandle(ov.hEvent);
    if (!ok || got == 0) return -1;
    return (int64_t)got;
}

/* Returns >=0 bytes written, -1 on disconnect/error. */
int64_t kb_winpipe_send(int64_t client_raw, const uint8_t *buf, size_t len) {
    HANDLE h = (HANDLE)(uintptr_t)client_raw;
    if (!h || h == INVALID_HANDLE_VALUE) return -1;
    if (len == 0) return 0;
    OVERLAPPED ov;
    memset(&ov, 0, sizeof(ov));
    ov.hEvent = CreateEventA(NULL, TRUE, FALSE, NULL);
    if (!ov.hEvent) return -1;
    DWORD sent = 0;
    BOOL ok = WriteFile(h, buf, (DWORD)len, &sent, &ov);
    if (!ok) {
        DWORD err = GetLastError();
        if (err == ERROR_IO_PENDING) {
            ok = GetOverlappedResult(h, &ov, &sent, TRUE);
        }
    }
    CloseHandle(ov.hEvent);
    return ok ? (int64_t)sent : -1;
}

void kb_winpipe_close_client(int64_t client_raw) {
    HANDLE h = (HANDLE)(uintptr_t)client_raw;
    if (h && h != INVALID_HANDLE_VALUE) {
        FlushFileBuffers(h);
        DisconnectNamedPipe(h);
        CloseHandle(h);
    }
}

void kb_winpipe_close_listener(int64_t listener_raw) {
    WinPipeListener *l = (WinPipeListener *)(uintptr_t)listener_raw;
    if (!l) return;
    if (l->pending != INVALID_HANDLE_VALUE) {
        CancelIo(l->pending);
        CloseHandle(l->pending);
    }
    if (l->ov.hEvent) CloseHandle(l->ov.hEvent);
    free(l);
}

void kb_winpipe_sleep_ms(uint32_t ms) {
    Sleep(ms);
}

int32_t kb_winpipe_pid_alive(uint64_t pid) {
    if (pid == 0) return 1;
    HANDLE h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, (DWORD)pid);
    if (!h) {
        DWORD err = GetLastError();
        return (err == ERROR_ACCESS_DENIED) ? 1 : 0;
    }
    DWORD code = 0;
    BOOL ok = GetExitCodeProcess(h, &code);
    CloseHandle(h);
    return (ok && code == STILL_ACTIVE) ? 1 : 0;
}

#else

int64_t kb_winpipe_listen(const uint8_t *name, size_t len) { (void)name; (void)len; return 0; }
int64_t kb_winpipe_accept(int64_t listener_raw) { (void)listener_raw; return -1; }
int64_t kb_winpipe_recv(int64_t client_raw, uint8_t *buf, size_t cap) { (void)client_raw; (void)buf; (void)cap; return -1; }
int64_t kb_winpipe_send(int64_t client_raw, const uint8_t *buf, size_t len) { (void)client_raw; (void)buf; (void)len; return -1; }
void kb_winpipe_close_client(int64_t client_raw) { (void)client_raw; }
void kb_winpipe_close_listener(int64_t listener_raw) { (void)listener_raw; }
void kb_winpipe_sleep_ms(uint32_t ms) { (void)ms; }
int32_t kb_winpipe_pid_alive(uint64_t pid) { (void)pid; return 1; }

#endif
