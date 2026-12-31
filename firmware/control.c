/* Local control for the exact Horco images listed in build.py.
 * USB EP0 is deliberately outside the DAP request queue. Never send resets
 * down SWD or over the radio. ISRs only publish requests to the main loop.
 */
#include <stdint.h>

#define U8(a)  (*(volatile uint8_t *)(a))
#define U32(a) (*(volatile uint32_t *)(a))
#define FN(a, ret, ...) ((ret (*)(__VA_ARGS__))(a))
#define BARRIER() __asm__ volatile("fence rw,rw" ::: "memory")

enum { IDLE, RESTART, HOT, FAILED, BUSY };
enum { REQUEST = 0x3153449d, RESPONSE = 0x3253449d };
typedef struct {
    uint32_t magic;
    uint8_t version, op, mode, rate;
    uint32_t address, token;
} Message;
_Static_assert(sizeof(Message) == 16, "wire format");

typedef struct {
    volatile uint8_t wake, ready, pending, resetting;
    uint32_t since;
    Message command, status, usb;
} State;
_Static_assert(sizeof(State) <= 128, "stack reservation");

#if CHIP == 208
#define S ((State *)0x2000ff80)
#define CONF 0x2000604c
#define RX 0x5748
#define TX 0x58a8
#define REGISTER 0xdaee
#define HS U8(CONF + 20)
#define NOW U32(0x40000c24)
#else
#define S ((State *)0x20007f80)
#define CONF 0x2000010c
#define RX 0x1df0
#define TX 0x1c9c
#define REGISTER 0x6b8
#define NOW U32(0xe000f008)
#endif

static uint32_t elapsed(void) {
#if CHIP == 208
    return NOW - S->since;
#else
    return FN(0x486, uint32_t, uint32_t)(S->since);
#endif
}

static void copy(void *dst, const void *src) {
    // Both USB and SPI receive buffers may be unaligned.
    for (unsigned i = 0; i < sizeof(Message); ++i)
        ((uint8_t *)dst)[i] = ((const uint8_t *)src)[i];
}

static void send(const Message *message) {
    FN(TX, void, const void *, unsigned, unsigned)(message, sizeof(Message), sizeof(Message));
}

static void arm_reset(void) {
    S->since = NOW;
    S->resetting = 1;
    S->wake = 1;
}

static void reset(void) {
    // Same PFIC system reset used by the QingKe SDK, in thread context.
    BARRIER();
    U32(0xe000e048) = 0xbeef0080;
    for (;;) __asm__ volatile("nop");
}

void init(void) {
    for (unsigned i = 0; i < sizeof(State); ++i)
        ((volatile uint8_t *)S)[i] = 0;
#if CHIP == 208
    S->wake = 1;
    FN(0x56f2, void, void)();
#else
    FN(0x25be, void, void)();
#endif
}

static int accept(const Message *m) {
    if (!S->ready || S->pending || S->resetting || m->magic != REQUEST ||
        m->version != VERSION || (m->op != RESTART && m->op != HOT) || !m->token ||
        m->mode < 1 || m->mode > 3 || !m->address)
        return -1;
    if (m->op == HOT && (m->mode != 2 || U8(CONF) != 2 || m->rate != U8(CONF + 1) ||
                         !U32(CONF + 4) || S->status.op == FAILED))
        return -1;
    copy(&S->command, m);
    BARRIER();
    S->pending = 1;
    S->wake = 1;
    return 0;
}

// CherryUSB vendor callback. wIndex selects interface 0 on all hosts.
int control(unsigned bus, const uint8_t *setup, uint8_t **data, uint32_t *len) {
    if (bus || setup[1] != 0xd7 || setup[2] != 0x44 || setup[3] != 0x53 ||
        setup[4] || setup[5] || setup[6] != sizeof(Message) || setup[7])
        return -1;
    if (setup[0] == 0xc1) {
        copy(&S->usb, &S->status);
        if (!S->ready || S->pending)
            S->usb.op = BUSY;
        *data = (uint8_t *)&S->usb;
        *len = sizeof(Message);
        return 0;
    }
    if (setup[0] != 0x41 || !*data)
        return -1;
    Message request;
    copy(&request, *data);
    *len = 0;
    return accept(&request);
}

void register_usb(uint32_t *interface) {
    interface[2] = (uint32_t)control;
    FN(REGISTER, void, void *)(interface);
}

#if CHIP == 208
// Called at both DMA receive alignments, before the DAP forwarding queue.
void spi_in(const uint8_t *p, unsigned len, unsigned used) {
    if (len == sizeof(Message) && used == len && p[0] == 0x9d) {
        Message request;
        copy(&request, p);
        if (request.magic == REQUEST) {
            if (HS) accept(&request);
            return;
        }
    }
    FN(RX, void, const void *, unsigned, unsigned)(p, len, used);
}

static void publish(uint8_t op, uint32_t token) {
    Message *m = &S->status;
    m->magic = RESPONSE;
    m->version = VERSION;
    m->op = op;
    m->mode = U8(CONF);
    m->rate = U8(CONF + 1);
    m->address = U32(CONF + 4);
    m->token = token;
    if (HS) send(m);
}

static void drain_uart(uint32_t fifo) {
    U32(fifo + 12) = U32(fifo + 8);
    U32(fifo + 20) = U32(fifo + 16);
}

// Rebuild the same 32-byte RF_Config block as 0xc142..0xc18c. The two
// address copies are consumed separately by TX/RX and link recovery.
static int retune(uint32_t address) {
    uint32_t params[8] = {
        U8(CONF + 1) | (37u << 8), 240000, address, 0x131452,
        0x593e, 0, 0, 0xfb
    };
    uint32_t irq;
    // Save the QingKe interrupt enable bits while the old RF callback and
    // DMA queues are being retired. Never change clocks or USB endpoints.
    __asm__ volatile("csrrc %0, 0x800, %1\n fence.i" : "=r"(irq) : "r"(0x88) : "memory");
    FN(0x13892, void, void)();
    FN(0xfc2a, void, void *, int, unsigned)((void *)0x20001998, 0, 0x288);
    U8(0x20000100) = 0;
    drain_uart(0x20001980);
    drain_uart(0x20001c20);
    FN(0x56f2, void, void)();
    U32(CONF + 4) = address;
    int ok = FN(0x12c14, int, const void *)(params) == 0 &&
             U32(0x20006288) == address && U32(0x200062b4) == address;
    if (ok) {
        // Mirror the native timeout recovery path (0xcc74..0xcca6).
        FN(0x892e, void, void)();
        U8(0x20001ba6) = 1;
        FN(0x8e6a, void, void)();
        ok = U8(0x20001ba6) == 2;
        U32(0x20001be0) = NOW;
        U32(0x20001be4) = NOW;
    }
    __asm__ volatile("csrs 0x800, %0" :: "r"(irq & 0x88) : "memory");
    return ok;
}

void service(void) {
    if (!S->ready) {
        publish(IDLE, 0);
        BARRIER();
        S->wake = 0;
        S->ready = 1;
        return;
    }
    if (S->resetting) {
        if (elapsed() >= 120000) reset();
        return;
    }
    if (!S->pending) return;
    BARRIER();
    if (S->command.op == HOT && retune(S->command.address)) {
        publish(HOT, S->command.token);
        S->wake = 0;
        BARRIER();
        S->pending = 0;
        return;
    }
    // On a local RF error revert to the normal full boot from verified disk.
    publish(RESTART, S->command.token);
    arm_reset();
    S->pending = 0;
}
#else
// Do not let a DAP/CDC payload impersonate an internal V305 command.
void dap_in(const uint8_t *p, unsigned len, unsigned used) {
    if (S->pending || S->resetting || (used && p[0] == 0x9d)) return;
    FN(TX, void, const void *, unsigned, unsigned)(p, len, used);
}

void bulk_in(unsigned unused, unsigned len, unsigned used) {
    (void)unused;
    dap_in((void *)0x20000488, len, used);
}

void hid_in(unsigned unused, unsigned len, unsigned used) {
    (void)unused;
    dap_in((void *)0x200003c8, len, used);
}

void spi_in(const uint8_t *p, unsigned len, unsigned used) {
    if (len == sizeof(Message) && used == len && p[0] == 0x9d) {
        Message reply;
        copy(&reply, p);
        if (reply.magic == RESPONSE) {
            if (reply.version != VERSION) return;
            if (reply.op == IDLE && !reply.token && !S->pending) {
                if (reply.address != U32(CONF + 4) || reply.mode != U8(CONF) ||
                    reply.rate != U8(CONF + 1)) return;
                copy(&S->status, &reply);
                BARRIER();
                S->ready = 1;
            } else if (S->pending == 2 && reply.token == S->command.token &&
                       reply.op == HOT && S->command.op == HOT &&
                       reply.address == S->command.address && reply.mode == 2 &&
                       reply.rate == S->command.rate) {
                U32(CONF + 4) = reply.address;
                copy(&S->status, &reply);
                BARRIER();
                S->pending = 0;
            } else if (S->pending == 2 && reply.token == S->command.token &&
                       reply.op == RESTART) {
                copy(&S->status, &reply);
                arm_reset();
                S->pending = 0;
            }
            return;
        }
    }
    FN(RX, void, const void *, unsigned, unsigned)(p, len, used);
}

void main305(void) {
    if (S->resetting) {
        // Give the V208 a head start so it is waiting for the startup frame.
        if (elapsed() >= 220000) reset();
    } else if (S->pending == 1) {
        BARRIER();
        S->since = NOW;
        S->pending = 2;
        send(&S->command);
    } else if (S->pending == 2 && elapsed() > 1500000) {
        S->status.op = FAILED;
        S->status.token = S->command.token;
        S->pending = 0;
    }
    FN(0x45f6, void, void)();
}
#endif
