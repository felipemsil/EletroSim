// Firmware de teste do RP2040 para o EletroSim (sem o Pico SDK, registradores do datasheet).
#include <stdint.h>
#define REG(a) (*(volatile uint32_t *)(a))
#define SET(a) REG((a) + 0x2000)
#define CLR(a) REG((a) + 0x3000)
#define RESETS 0x4000c000
#define CLOCKS 0x40008000
#define XOSC 0x40024000
#define PLL_SYS 0x40028000
#define IO_BANK0 0x40014000
#define PADS 0x4001c000
#define UART0 0x40034000
#define ADC 0x4004c000
#define PWM 0x40050000
#define TIMER 0x40054000
#define SIO 0xd0000000
#define NVIC_ISER 0xe000e100
#define PPB_VTOR 0xe000ed08

__attribute__((section(".boot2"), used)) const uint8_t boot2[256] = {0};

extern uint32_t _sidata, _sdata, _edata, _sbss, _ebss, _estack;
int main(void);
void timer_irq(void);
void reset_handler(void) {
    uint32_t *s = &_sidata, *d = &_sdata;
    while (d < &_edata) *d++ = *s++;
    for (d = &_sbss; d < &_ebss;) *d++ = 0;
    main();
    for (;;) __asm volatile("wfi");
}
void default_handler(void) { for (;;); }
__attribute__((section(".vectors"), used)) void (*const vectors[48])(void) = {
    (void (*)(void))&_estack, reset_handler, default_handler, default_handler,
    [16] = timer_irq,
};

uint32_t __aeabi_uidiv(uint32_t a, uint32_t b) { REG(SIO + 0x60) = a; REG(SIO + 0x64) = b; return REG(SIO + 0x70); }
uint64_t __aeabi_uidivmod(uint32_t a, uint32_t b) {
    REG(SIO + 0x60) = a; REG(SIO + 0x64) = b;
    uint32_t r = REG(SIO + 0x74);
    return ((uint64_t)r << 32) | REG(SIO + 0x70);
}
int32_t __aeabi_idiv(int32_t a, int32_t b) { REG(SIO + 0x68) = a; REG(SIO + 0x6c) = b; return REG(SIO + 0x70); }
uint64_t __aeabi_idivmod(int32_t a, int32_t b) {
    REG(SIO + 0x68) = a; REG(SIO + 0x6c) = b;
    uint32_t r = REG(SIO + 0x74);
    return ((uint64_t)r << 32) | REG(SIO + 0x70);
}
static void putc_(char c) { while (REG(UART0 + 0x18) & (1 << 5)); REG(UART0) = c; }
static void puts_(const char *s) { while (*s) putc_(*s++); }
static void putn(int v) {
    char b[12]; int i = 0;
    if (v < 0) { putc_('-'); v = -v; }
    do { b[i++] = '0' + v % 10; v /= 10; } while (v);
    while (i) putc_(b[--i]);
}

static volatile uint32_t ticks;
void timer_irq(void) {
    CLR(TIMER + 0x34); REG(TIMER + 0x34) = 1;          // limpa INTR
    REG(TIMER + 0x10) = REG(TIMER + 0x28) + 250000;      // próximo alarme
    REG(SIO + 0x1c) = 1u << 25;                          // pisca GP25
    ticks++;
}

typedef void *(*lookup_fn)(uint16_t *table, uint32_t code);
static void *rom_data(char a, char b) {
    lookup_fn f = (lookup_fn)(uintptr_t)(*(uint16_t *)0x18);
    return f((uint16_t *)(uintptr_t)(*(uint16_t *)0x16), a | (b << 8));
}

static volatile uint32_t core1_count;
void core1_main(void) {
    REG(IO_BANK0 + 10 * 8 + 4) = 5;
    REG(SIO + 0x24) = 1u << 10;
    for (;;) {
        REG(SIO + 0x1c) = 1u << 10;
        for (volatile int i = 0; i < 100000; i++);
        core1_count++;
    }
}
static uint32_t core1_stack[256];
static void fifo_push(uint32_t v) { while (!(REG(SIO + 0x50) & 2)); REG(SIO + 0x54) = v; __asm volatile("sev"); }
static uint32_t fifo_pop(void) { while (!(REG(SIO + 0x50) & 1)) __asm volatile("wfe"); return REG(SIO + 0x58); }
static void launch_core1(void) {
    uint32_t cmd[6] = {0, 0, 1, (uint32_t)vectors, (uint32_t)&core1_stack[256], (uint32_t)core1_main | 1};
    int seq = 0;
    do {
        uint32_t c = cmd[seq];
        if (!c) { while (REG(SIO + 0x50) & 1) (void)REG(SIO + 0x58); __asm volatile("sev"); }
        fifo_push(c);
        uint32_t r = fifo_pop();
        seq = (c == r) ? seq + 1 : 0;
    } while (seq < 6);
}

int main(void) {
    // relógios: XOSC 12 MHz, PLL 125 MHz
    REG(XOSC + 0x0c) = 47;
    REG(XOSC) = 0xfabaa0;
    while (!(REG(XOSC + 4) & (1u << 31)));
    CLR(RESETS) = 1 << 12;                       // pll_sys
    while (!(REG(RESETS + 8) & (1 << 12)));
    REG(PLL_SYS) = 1;                            // refdiv
    REG(PLL_SYS + 8) = 125;                      // fbdiv: VCO 1500 MHz
    CLR(PLL_SYS + 4) = 0x21;                     // PD, VCOPD
    while (!(REG(PLL_SYS) & (1u << 31)));
    REG(PLL_SYS + 0xc) = (6 << 16) | (2 << 12);
    CLR(PLL_SYS + 4) = 0x08;                     // POSTDIVPD
    REG(CLOCKS + 0x3c) = 0;                      // sys: clk_ref
    while (!(REG(CLOCKS + 0x44) & 1));
    REG(CLOCKS + 0x3c) = (0 << 5) | 1;           // aux = pll_sys, src = aux
    while (!(REG(CLOCKS + 0x44) & 2));
    REG(CLOCKS + 0x48) = (1 << 11);              // clk_peri ligado
    CLR(RESETS) = (1 << 5) | (1 << 8) | (1 << 21) | (1 << 22) | (1 << 0) | (1 << 14);
    while ((REG(RESETS + 8) & 0x604121) != 0x604121);

    // UART0 em GP0/GP1, 115200
    REG(UART0 + 0x24) = 67; REG(UART0 + 0x28) = 52;
    REG(UART0 + 0x2c) = 0x70; REG(UART0 + 0x30) = 0x301;
    REG(IO_BANK0 + 0 * 8 + 4) = 2; REG(IO_BANK0 + 1 * 8 + 4) = 2;
    puts_("RP2040 OK\r\n");

    // divisor de hardware e ponto flutuante da ROM
    REG(SIO + 0x68) = 1000; REG(SIO + 0x6c) = 7;
    int quo = (int)REG(SIO + 0x70), rem = (int)REG(SIO + 0x74);
    puts_("DIV "); putn(quo); puts_(" "); putn(rem); puts_("\r\n");
    uint32_t *sf = rom_data('S', 'F');
    union { float f; uint32_t u; } a = {1.5f}, b = {2.25f}, r;
    union { float f; uint32_t u; } cem = {100.0f};
    uint32_t (*fmul)(uint32_t, uint32_t) = (uint32_t(*)(uint32_t, uint32_t))sf[2];
    r.u = fmul(fmul(a.u, b.u), cem.u);
    int ri = ((int(*)(uint32_t))sf[7])(r.u);
    puts_("FMUL "); putn(ri); puts_("\r\n");

    // GP2..GP9 saída (valor do ADC), GP25 LED
    for (int n = 2; n <= 9; n++) REG(IO_BANK0 + n * 8 + 4) = 5;
    REG(IO_BANK0 + 25 * 8 + 4) = 5;
    REG(SIO + 0x24) = (0xffu << 2) | (1u << 25);

    // PWM: GP16 (fatia 0, canal A) 25 % a 1 kHz; GP17 (canal B) pulso de 1,5 ms a 50 Hz em outra fatia
    REG(IO_BANK0 + 16 * 8 + 4) = 4;
    REG(PWM + 0x04) = 125 << 4;      // div 125 → 1 MHz
    REG(PWM + 0x10) = 999;           // 1 kHz
    REG(PWM + 0x0c) = 250;
    REG(PWM + 0x00) = 1;
    REG(IO_BANK0 + 18 * 8 + 4) = 4;  // GP18 = fatia 1 canal A
    REG(PWM + 0x14 + 0x04) = 125 << 4;
    REG(PWM + 0x14 + 0x10) = 19999;  // 50 Hz
    REG(PWM + 0x14 + 0x0c) = 1500;   // 1,5 ms
    REG(PWM + 0x14 + 0x00) = 1;

    // ADC em GP26
    REG(PADS + 4 + 26 * 4) = 0x80;   // OD, sem IE
    REG(ADC) = 1;

    // alarme 0 a cada 250 ms
    REG(TIMER + 0x38) = 1;
    REG(TIMER + 0x10) = REG(TIMER + 0x28) + 250000;
    REG(PPB_VTOR) = (uint32_t)vectors;
    REG(NVIC_ISER) = 1;

    launch_core1();
    puts_("CORE1\r\n");

    uint32_t last = 0;
    for (;;) {
        REG(ADC) = 1 | 4 | (0 << 12);
        while (!(REG(ADC) & (1 << 8)));
        uint32_t v = REG(ADC + 4) >> 4;
        REG(SIO + 0x10) = (REG(SIO + 0x10) & ~(0xffu << 2)) | (v << 2);
        if (ticks != last && ticks % 4 == 0) {
            last = ticks;
            puts_("T "); putn((int)ticks); puts_(" ADC "); putn((int)v); puts_("\r\n");
        }
        __asm volatile("wfi");
    }
}
