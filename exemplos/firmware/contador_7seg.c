/*
 * EletroSim - exemplo PIC18F4550: contador num display de 7 segmentos (cátodo comum)
 *   RB7..RB1: segmentos a..g    RB0: ponto decimal
 *   RD0: botão (com pull-up externo) - enquanto pressionado, a contagem para
 * Conta de 0 a 9, um número a cada 500 ms.
 */
#include <xc.h>

#pragma config PLLDIV = 5, CPUDIV = OSC1_PLL2, USBDIV = 2, FOSC = HSPLL_HS
#pragma config WDT = OFF, PBADEN = OFF, LVP = OFF, MCLRE = ON
#pragma config PWRT = ON, BOR = OFF, VREGEN = OFF

#define _XTAL_FREQ 48000000

/* bit 7 = a ... bit 1 = g, bit 0 = ponto */
static const unsigned char digitos[10] = {
    0xFC, 0x60, 0xDA, 0xF2, 0x66, 0xB6, 0xBE, 0xE0, 0xFE, 0xF6
};

void main(void) {
    ADCON1 = 0x0F;                 /* tudo digital */
    TRISB = 0x00;
    TRISDbits.TRISD0 = 1;
    unsigned char n = 0;
    while (1) {
        LATB = digitos[n] | (n & 1);   /* ponto aceso nos ímpares */
        __delay_ms(500);
        if (PORTDbits.RD0)
            n = (unsigned char)((n + 1) % 10);
    }
}
