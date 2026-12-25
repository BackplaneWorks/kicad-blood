/* The field simulator on a graphics card. OpenCL is looked for when the program runs, as KiCad does,
 * so nothing is needed to build this and machines without it only see an empty list of devices.
 * What is asked of the card and in which order follows KiCad's openems_gpu_backend.cpp.
 *
 * Every run has a queue and kernels of its own; the built program of each device is kept. */
#include <math.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "fdtd_kernels.h"

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#define CL_CALL __stdcall
static SRWLOCK guard = SRWLOCK_INIT;
static void lock(void) { AcquireSRWLockExclusive(&guard); }
static void unlock(void) { ReleaseSRWLockExclusive(&guard); }
static void *library(void) { return (void *)LoadLibraryA("OpenCL.dll"); }
static void *symbol(void *lib, const char *name) { return (void *)GetProcAddress((HMODULE)lib, name); }
#else
#include <dlfcn.h>
#include <pthread.h>
#define CL_CALL
static pthread_mutex_t guard = PTHREAD_MUTEX_INITIALIZER;
static void lock(void) { pthread_mutex_lock(&guard); }
static void unlock(void) { pthread_mutex_unlock(&guard); }
static void *symbol(void *lib, const char *name) { return dlsym(lib, name); }
static void *library(void) {
#ifdef __APPLE__
    return dlopen("/System/Library/Frameworks/OpenCL.framework/OpenCL", RTLD_LAZY);
#else
    void *lib = dlopen("libOpenCL.so.1", RTLD_LAZY);
    return lib ? lib : dlopen("libOpenCL.so", RTLD_LAZY);
#endif
}
#endif

enum {
    GPU_DEVICES = 1 << 2, READ_WRITE = 1 << 0, READ_ONLY = 1 << 2, COPY_HOST = 1 << 5,
    PLATFORM_NAME = 0x0902, UNITS = 0x1002, MEMORY = 0x101F, DEVICE_NAME = 0x102B, VENDOR = 0x102C, DRIVER = 0x102D, BUILD_LOG = 0x1183
};

typedef void *Ref;
#define CALLS(X) \
    X(int32_t, GetPlatformIDs, (uint32_t, Ref *, uint32_t *)) \
    X(int32_t, GetPlatformInfo, (Ref, uint32_t, size_t, void *, size_t *)) \
    X(int32_t, GetDeviceIDs, (Ref, uint64_t, uint32_t, Ref *, uint32_t *)) \
    X(int32_t, GetDeviceInfo, (Ref, uint32_t, size_t, void *, size_t *)) \
    X(Ref, CreateContext, (const intptr_t *, uint32_t, const Ref *, void *, void *, int32_t *)) \
    X(int32_t, ReleaseContext, (Ref)) \
    X(Ref, CreateCommandQueue, (Ref, Ref, uint64_t, int32_t *)) \
    X(int32_t, ReleaseCommandQueue, (Ref)) \
    X(Ref, CreateBuffer, (Ref, uint64_t, size_t, void *, int32_t *)) \
    X(int32_t, ReleaseMemObject, (Ref)) \
    X(Ref, CreateProgramWithSource, (Ref, uint32_t, const char **, const size_t *, int32_t *)) \
    X(int32_t, BuildProgram, (Ref, uint32_t, const Ref *, const char *, void *, void *)) \
    X(int32_t, GetProgramBuildInfo, (Ref, Ref, uint32_t, size_t, void *, size_t *)) \
    X(int32_t, ReleaseProgram, (Ref)) \
    X(Ref, CreateKernel, (Ref, const char *, int32_t *)) \
    X(int32_t, ReleaseKernel, (Ref)) \
    X(int32_t, SetKernelArg, (Ref, uint32_t, size_t, const void *)) \
    X(int32_t, EnqueueNDRangeKernel, (Ref, Ref, uint32_t, const size_t *, const size_t *, const size_t *, uint32_t, const Ref *, Ref *)) \
    X(int32_t, EnqueueReadBuffer, (Ref, Ref, uint32_t, size_t, size_t, void *, uint32_t, const Ref *, Ref *)) \
    X(int32_t, EnqueueFillBuffer, (Ref, Ref, const void *, size_t, size_t, size_t, uint32_t, const Ref *, Ref *)) \
    X(int32_t, Finish, (Ref))

#define FIELD(ret, name, args) ret(CL_CALL *name) args;
static struct { CALLS(FIELD) } cl;

typedef struct {
    Ref platform, id;
    char text[4][256]; /* name, vendor, driver, platform */
    uint64_t memory;
    uint32_t units;
    Ref context, program;
} Device;

static int looked, loaded, count;
static Device *devices;

static void ask(Device *d, int slot, int platform, uint32_t what) {
    size_t n = 0;
    char *to = d->text[slot], *all;
    if ((platform ? cl.GetPlatformInfo(d->platform, what, 0, NULL, &n) : cl.GetDeviceInfo(d->id, what, 0, NULL, &n)) || !n || !(all = calloc(n + 1, 1))) return;
    if (platform) cl.GetPlatformInfo(d->platform, what, n, all, NULL);
    else cl.GetDeviceInfo(d->id, what, n, all, NULL);
    snprintf(to, sizeof d->text[slot], "%s", all);
    free(all);
}

/* Under the lock. The list is made once: cards do not come and go while a program runs. */
static void look(void) {
    if (looked) return;
    looked = 1;
    void *lib = library();
    if (!lib) return;
    loaded = 1;
#define LOAD(ret, name, args) \
    *(void **)&cl.name = symbol(lib, "cl" #name); \
    if (!cl.name) loaded = 0;
    CALLS(LOAD)
    if (!loaded) return;
    uint32_t platforms = 0;
    if (cl.GetPlatformIDs(0, NULL, &platforms) || !platforms) return;
    Ref *all = calloc(platforms, sizeof *all);
    if (!all) return;
    cl.GetPlatformIDs(platforms, all, NULL);
    for (uint32_t p = 0; p < platforms; p++) {
        uint32_t n = 0;
        if (cl.GetDeviceIDs(all[p], GPU_DEVICES, 0, NULL, &n) || !n) continue;
        Ref *ids = calloc(n, sizeof *ids);
        Device *more = realloc(devices, (count + n) * sizeof *devices);
        if (more) devices = more;
        if (ids && more) {
            cl.GetDeviceIDs(all[p], GPU_DEVICES, n, ids, NULL);
            for (uint32_t i = 0; i < n; i++) {
                Device *d = &devices[count++];
                memset(d, 0, sizeof *d);
                d->platform = all[p];
                d->id = ids[i];
                ask(d, 0, 0, DEVICE_NAME);
                ask(d, 1, 0, VENDOR);
                ask(d, 2, 0, DRIVER);
                ask(d, 3, 1, PLATFORM_NAME);
                cl.GetDeviceInfo(d->id, MEMORY, sizeof d->memory, &d->memory, NULL);
                cl.GetDeviceInfo(d->id, UNITS, sizeof d->units, &d->units, NULL);
            }
        }
        free(ids);
    }
    free(all);
}

int64_t kb_cl_count(void) {
    lock();
    look();
    unlock();
    return count;
}

/* A device's name (0), vendor (1), driver (2) or platform (3); gives the length. */
int64_t kb_cl_text(int64_t at, int32_t which, uint8_t *to, size_t room) {
    if (at < 0 || at >= kb_cl_count() || which < 0 || which > 3) return 0;
    size_t n = strlen(devices[at].text[which]);
    if (n > room) n = room;
    memcpy(to, devices[at].text[which], n);
    return (int64_t)n;
}

/* A device's memory in bytes (0) or compute units (1). */
uint64_t kb_cl_number(int64_t at, int32_t which) {
    if (at < 0 || at >= kb_cl_count()) return 0;
    return which ? devices[at].units : devices[at].memory;
}

/* Builds the program for a device the first time it is used. Under the lock. */
static int ready(Device *d, char *why, size_t room) {
    if (d->program) return 1;
    int32_t err = 0;
    const char *text = KERNELS;
    size_t length = sizeof KERNELS - 1;
    Ref context = cl.CreateContext(NULL, 1, &d->id, NULL, NULL, &err);
    if (!context || err) {
        snprintf(why, room, "Failed to create OpenCL context on %s (error %d).", d->text[0], err);
        return 0;
    }
    Ref program = cl.CreateProgramWithSource(context, 1, &text, &length, &err);
    if (!program || err) {
        snprintf(why, room, "Failed to create OpenCL program (error %d).", err);
        cl.ReleaseContext(context);
        return 0;
    }
    if (cl.BuildProgram(program, 1, &d->id, "-cl-mad-enable -cl-no-signed-zeros", NULL, NULL)) {
        size_t n = 0;
        cl.GetProgramBuildInfo(program, d->id, BUILD_LOG, 0, NULL, &n);
        char *log = calloc(n + 1, 1);
        if (log && n) cl.GetProgramBuildInfo(program, d->id, BUILD_LOG, n, log, NULL);
        snprintf(why, room, "OpenCL FDTD kernel compilation failed: %s", log ? log : "");
        free(log);
        cl.ReleaseProgram(program);
        cl.ReleaseContext(context);
        return 0;
    }
    d->context = context;
    d->program = program;
    return 1;
}

enum { H, SAVE, E, APPLY, PORTS, SLICE, ENERGY, KERNEL_COUNT };
static const char *const NAMES[KERNEL_COUNT] = { "fdtd_update_h", "fdtd_mur_save", "fdtd_update_e", "fdtd_mur_apply", "fdtd_apply_ports_and_probe", "fdtd_accumulate_field_slice", "fdtd_reduce_energy" };

enum { GROUPS = 64, LOCAL = 256, MOST = 48 };

typedef struct {
    Ref context, queue, kernel[KERNEL_COUNT], held[MOST];
    int holds, broken, mur;
    int32_t shape[3], ports;
    Ref volts, amps, slice, sums;
    float *wave;
    size_t waves;
} Run;

static Ref keep(Run *r, Ref m, int32_t err) {
    if (!m || err) r->broken = 1;
    if (m) r->held[r->holds++] = m;
    return m;
}

static Ref zeros(Run *r, size_t bytes) {
    int32_t err = 0;
    if (bytes < sizeof(float)) bytes = sizeof(float);
#ifdef __APPLE__
    /* A fill can be reported done there and leave the memory as it was. */
    void *none = calloc(bytes, 1);
    if (!none) { r->broken = 1; return NULL; }
    Ref m = cl.CreateBuffer(r->context, READ_WRITE | COPY_HOST, bytes, none, &err);
    free(none);
#else
    const float zero = 0;
    Ref m = cl.CreateBuffer(r->context, READ_WRITE, bytes, NULL, &err);
    if (m && !err) err = cl.EnqueueFillBuffer(r->queue, m, &zero, sizeof zero, 0, bytes, 0, NULL, NULL);
#endif
    return keep(r, m, err);
}

static Ref fixed(Run *r, const void *from, size_t bytes) {
    int32_t err = 0;
    Ref m = cl.CreateBuffer(r->context, READ_ONLY | COPY_HOST, bytes, (void *)from, &err);
    return keep(r, m, err);
}

/* One direction of coefficients that lie x, y, z for each plane. */
static Ref part(Run *r, const float *all, int c, float *room) {
    size_t plane = (size_t)r->shape[0] * r->shape[1], nz = r->shape[2];
    for (size_t k = 0; k < nz; k++) memcpy(room + k * plane, all + (3 * k + c) * plane, plane * sizeof(float));
    return fixed(r, room, plane * nz * sizeof(float));
}

static void set(Run *r, int kernel, uint32_t *at, size_t n, const void *v) {
    if (cl.SetKernelArg(r->kernel[kernel], (*at)++, n, v)) r->broken = 1;
}
static void set_refs(Run *r, int kernel, uint32_t *at, const Ref *refs, int n) {
    for (int i = 0; i < n; i++) set(r, kernel, at, sizeof(Ref), &refs[i]);
}
static void set_shape(Run *r, int kernel, uint32_t *at) {
    for (int i = 0; i < 3; i++) set(r, kernel, at, sizeof(int32_t), &r->shape[i]);
}

void kb_cl_close(int64_t run) {
    Run *r = (Run *)(intptr_t)run;
    if (!r) return;
    if (r->queue) cl.Finish(r->queue);
    for (int i = 0; i < r->holds; i++) cl.ReleaseMemObject(r->held[i]);
    for (int i = 0; i < KERNEL_COUNT; i++) if (r->kernel[i]) cl.ReleaseKernel(r->kernel[i]);
    if (r->queue) cl.ReleaseCommandQueue(r->queue);
    free(r->wave);
    free(r);
}

/* Puts a grid on a card. `shape` is nx, ny, nz, steps, whether the edges let waves out, the plane to
 * watch and the number of ports; `lines` the inverse cells x y z, the inverse cells between middles x y z
 * and the cell heights; `gaps` eight whole numbers and `loads` four others for each port, together one
 * PortDesc of the kernels. Gives a run, or 0 with the reason in `why`. */
int64_t kb_cl_open(int64_t at, const int32_t *shape, size_t shapes, const float *mur, size_t murs, const float *lines, size_t line_count,
                   const float *ca, size_t cas, const float *cb, size_t cbs, const float *da, size_t das, const float *db, size_t dbs,
                   const int32_t *gaps, size_t gap_count, const float *loads, size_t load_count, const float *wave, size_t waves,
                   uint8_t *said, size_t room) {
    char *why = (char *)said;
    if (!room) return 0;
    why[0] = 0;
    kb_cl_count();
    if (!loaded) {
        snprintf(why, room, "OpenCL runtime library (libOpenCL) is not available on this system.");
        return 0;
    }
    if (!count) {
        snprintf(why, room, "No OpenCL GPU compute devices were detected.");
        return 0;
    }
    if (at < 0 || at >= count) {
        snprintf(why, room, "Requested OpenCL GPU device index %d is unavailable (detected %d GPU device(s)).", (int)at, count);
        return 0;
    }
    size_t nx = shape[0], ny = shape[1], nz = shape[2], cells = nx * ny * nz, bytes = cells * sizeof(float), ports = shape[6];
    if (shapes != 7 || murs != 6 || line_count != 2 * (nx + ny + nz) + nz || cas != 3 * cells || cbs != 3 * cells || das != cells || dbs != cells
        || gap_count != 8 * ports || load_count != 4 * ports || !ports) {
        snprintf(why, room, "The grid does not fit together.");
        return 0;
    }
    Device *d = &devices[at];
    lock();
    int good = ready(d, why, room);
    unlock();
    if (!good) return 0;

    Run *r = calloc(1, sizeof *r);
    float *spare = malloc(bytes);
    int32_t *descs = malloc(ports * 12 * sizeof(int32_t));
    if (!r || !spare || !descs || !(r->wave = malloc((waves + 1) * sizeof(float)))) {
        snprintf(why, room, "Failed to initialize OpenCL buffers on %s.", d->text[0]);
        free(r);
        free(spare);
        free(descs);
        return 0;
    }
    int32_t err = 0;
    memcpy(r->wave, wave, waves * sizeof(float));
    r->waves = waves;
    r->context = d->context;
    memcpy(r->shape, shape, sizeof r->shape);
    r->mur = shape[4];
    r->ports = (int32_t)ports;
    r->queue = cl.CreateCommandQueue(r->context, d->id, 0, &err);
    if (!r->queue || err) {
        snprintf(why, room, "Failed to create OpenCL command queue (error %d).", err);
        r->queue = NULL;
        goto fail;
    }
    for (int i = 0; i < KERNEL_COUNT; i++) {
        r->kernel[i] = cl.CreateKernel(d->program, NAMES[i], &err);
        if (!r->kernel[i]) {
            snprintf(why, room, "Failed to create one or more OpenCL FDTD kernels.");
            goto fail;
        }
    }
    {
        Ref field[6], up[6], rim[12], line[7], down[2];
        for (int i = 0; i < 6; i++) field[i] = zeros(r, bytes);
        for (int c = 0; c < 3; c++) {
            up[2 * c] = part(r, ca, c, spare);
            up[2 * c + 1] = part(r, cb, c, spare);
        }
        down[0] = fixed(r, da, bytes);
        down[1] = fixed(r, db, bytes);
        size_t sizes[7] = { nx, ny, nz, nx, ny, nz, nz };
        for (int i = 0; i < 7; lines += sizes[i++]) line[i] = fixed(r, lines, sizes[i] * sizeof(float));
        size_t faces[3] = { ny * nz, nx * nz, nx * ny };
        for (int i = 0; i < 12; i++) rim[i] = zeros(r, r->mur ? faces[i / 4] * sizeof(float) : 0);
        for (size_t p = 0; p < ports; p++) {
            memcpy(descs + 12 * p, gaps + 8 * p, 8 * sizeof(int32_t));
            memcpy(descs + 12 * p + 8, loads + 4 * p, 4 * sizeof(float));
        }
        Ref desc = fixed(r, descs, ports * 12 * sizeof(int32_t));
        r->volts = zeros(r, (size_t)shape[3] * ports * sizeof(float));
        r->amps = zeros(r, (size_t)shape[3] * ports * sizeof(float));
        r->slice = zeros(r, nx * ny * sizeof(float));
        r->sums = zeros(r, GROUPS * sizeof(float));
        if (r->broken) {
            snprintf(why, room, "Failed to initialize OpenCL buffers on %s.", d->text[0]);
            goto fail;
        }

        uint32_t n = 0;
        set_shape(r, H, &n);
        set_refs(r, H, &n, field, 6);
        for (int c = 0; c < 3; c++) set_refs(r, H, &n, down, 2);
        set_refs(r, H, &n, line, 3);
        if (r->mur) {
            n = 0;
            set_shape(r, SAVE, &n);
            set_refs(r, SAVE, &n, field, 3);
            set_refs(r, SAVE, &n, rim, 12);
            n = 0;
            set_shape(r, APPLY, &n);
            for (int i = 0; i < 6; i++) set(r, APPLY, &n, sizeof(float), &mur[i]);
            set_refs(r, APPLY, &n, field, 3);
            set_refs(r, APPLY, &n, rim, 12);
        }
        n = 0;
        set_shape(r, E, &n);
        set_refs(r, E, &n, field, 6);
        set_refs(r, E, &n, up, 6);
        set_refs(r, E, &n, line + 3, 3);
        n = 0;
        set_shape(r, PORTS, &n);
        set(r, PORTS, &n, sizeof(int32_t), &r->ports);
        n = 6; /* the step and its voltage come with each step */
        set_refs(r, PORTS, &n, field + 2, 1);
        set_refs(r, PORTS, &n, up + 5, 1);
        set_refs(r, PORTS, &n, field + 3, 2);
        set_refs(r, PORTS, &n, line + 3, 2);
        set_refs(r, PORTS, &n, line + 6, 1);
        set_refs(r, PORTS, &n, &desc, 1);
        set_refs(r, PORTS, &n, &r->volts, 1);
        set_refs(r, PORTS, &n, &r->amps, 1);
        n = 0;
        set(r, SLICE, &n, sizeof(int32_t), &r->shape[0]);
        set(r, SLICE, &n, sizeof(int32_t), &r->shape[1]);
        set(r, SLICE, &n, sizeof(int32_t), &shape[5]);
        set_refs(r, SLICE, &n, field, 3);
        set_refs(r, SLICE, &n, &r->slice, 1);
        n = 0;
        int32_t total = (int32_t)cells;
        set(r, ENERGY, &n, sizeof(int32_t), &total);
        set_refs(r, ENERGY, &n, field, 3);
        set_refs(r, ENERGY, &n, &r->sums, 1);
        set(r, ENERGY, &n, LOCAL * sizeof(float), NULL);
        if (r->broken) {
            snprintf(why, room, "Failed to set the arguments of the OpenCL FDTD kernels.");
            goto fail;
        }
    }
    cl.Finish(r->queue);
    free(spare);
    free(descs);
    return (int64_t)(intptr_t)r;
fail:
    free(spare);
    free(descs);
    kb_cl_close((int64_t)(intptr_t)r);
    return 0;
}

static size_t up_to(size_t v, size_t of) { return (v + of - 1) / of * of; }

/* Does `steps` steps from number `from` on, watching the field every eighth step if asked, then adds up
 * the field's energy. Gives 0, or the first error with the step it came at in `where`. */
int32_t kb_cl_steps(int64_t run, int32_t from, int32_t steps, int32_t watch, float *sums, size_t room, int32_t *where, size_t wheres) {
    Run *r = (Run *)(intptr_t)run;
    size_t nx = r->shape[0], ny = r->shape[1], nz = r->shape[2], ports = r->ports;
    const size_t box[3] = { 16, 8, 2 }, tile[2] = { 16, 16 };
    const size_t all[3] = { up_to(nx, box[0]), up_to(ny, box[1]), up_to(nz, box[2]) };
    const size_t flat[2] = { up_to(nx, tile[0]), up_to(ny, tile[1]) };
    const size_t faces[2] = { up_to(nx > ny ? nx : ny, tile[0]), up_to(ny > nz ? ny : nz, tile[1]) };
    if (room < GROUPS || !wheres) return -30;
    for (int32_t step = from; step < from + steps; step++) {
        int32_t bad = cl.EnqueueNDRangeKernel(r->queue, r->kernel[H], 3, NULL, all, box, 0, NULL, NULL);
        if (r->mur) bad |= cl.EnqueueNDRangeKernel(r->queue, r->kernel[SAVE], 2, NULL, faces, tile, 0, NULL, NULL);
        bad |= cl.EnqueueNDRangeKernel(r->queue, r->kernel[E], 3, NULL, all, box, 0, NULL, NULL);
        if (r->mur) bad |= cl.EnqueueNDRangeKernel(r->queue, r->kernel[APPLY], 2, NULL, faces, tile, 0, NULL, NULL);
        float volts = (size_t)step < r->waves ? r->wave[step] : 0.0f;
        cl.SetKernelArg(r->kernel[PORTS], 4, sizeof step, &step);
        cl.SetKernelArg(r->kernel[PORTS], 5, sizeof volts, &volts);
        bad |= cl.EnqueueNDRangeKernel(r->queue, r->kernel[PORTS], 1, NULL, &ports, NULL, 0, NULL, NULL);
        if (watch && step % 8 == 0) bad |= cl.EnqueueNDRangeKernel(r->queue, r->kernel[SLICE], 2, NULL, flat, tile, 0, NULL, NULL);
        if (bad) {
            where[0] = step;
            return bad;
        }
    }
    const size_t many = GROUPS * LOCAL, group = LOCAL;
    where[0] = from + steps - 1;
    int32_t bad = cl.EnqueueNDRangeKernel(r->queue, r->kernel[ENERGY], 1, NULL, &many, &group, 0, NULL, NULL);
    return bad ? bad : cl.EnqueueReadBuffer(r->queue, r->sums, 1, 0, GROUPS * sizeof(float), sums, 0, NULL, NULL);
}

/* Reads the port voltages (0), currents (1) or the strongest field (2) back; gives 0 or an error. */
int32_t kb_cl_read(int64_t run, int32_t which, float *to, size_t n) {
    Run *r = (Run *)(intptr_t)run;
    if (!n) return 0;
    return cl.EnqueueReadBuffer(r->queue, which == 0 ? r->volts : which == 1 ? r->amps : r->slice, 1, 0, n * sizeof(float), to, 0, NULL, NULL);
}
