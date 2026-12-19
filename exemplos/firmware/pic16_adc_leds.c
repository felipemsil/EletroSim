// PIC16F877A a 4 MHz: lê o potenciômetro em AN0, mostra os 8 bits altos na PORTD,
// pisca o LED em RB0 e manda "PIC16F877A OK" pela serial a 9600 bps.
// O .hex ao lado faz o mesmo (montado à mão, para quem não tem o XC8).
#include <xc.h>
#pragma config FOSC = XT, WDTE = OFF, PWRTE = OFF, BOREN = OFF, LVP = OFF, CPD = OFF, WRT = OFF, CP = OFF
#define _XTAL_FREQ 4000000

static void tx(char c) {
    while (!PIR1bits.TXIF) {}
    TXREG = c;
}

void main(void) {
    TRISD = 0x00;
    TRISBbits.TRISB0 = 0;
    ADCON1 = 0x0E;          // só AN0 analógico, resultado justificado à esquerda
    TXSTA = 0x24;           // TXEN, BRGH
    SPBRG = 25;             // 9600 bps
    RCSTA = 0x90;           // SPEN, CREN
    ADCON0 = 0x41;          // Fosc/8, canal 0, ADON
    for (const char *s = "PIC16F877A OK\r\n"; *s; s++) tx(*s);
    unsigned int n = 0;
    while (1) {
        ADCON0bits.GO_nDONE = 1;
        while (ADCON0bits.GO_nDONE) {}
        PORTD = ADRESH;
        if (++n == 0) PORTBbits.RB0 ^= 1;
    }
}
