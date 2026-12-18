/*
 * EletroSim - exemplo PIC18F4550: pisca-LED e botão
 *   RD0: LED pisca a cada 500 ms
 *   RD2: LED aceso enquanto o botão em RB0 estiver pressionado (pull-up interno do PORTB)
 * Compilar: MPLAB XC8  (xc8-cc -mcpu=18F4550 pisca_led.c)
 */
#include <xc.h>

#pragma config PLLDIV = 5, CPUDIV = OSC1_PLL2, USBDIV = 2, FOSC = HSPLL_HS
#pragma config WDT = OFF, PBADEN = OFF, LVP = OFF, MCLRE = ON
#pragma config PWRT = ON, BOR = OFF, VREGEN = OFF

#define _XTAL_FREQ 48000000

void main(void) {
    ADCON1 = 0x0F;             /* todos os pinos digitais */
    TRISD = 0x00;              /* PORTD: saídas */
    LATD = 0x00;
    TRISBbits.TRISB0 = 1;      /* RB0: entrada do botão */
    INTCON2bits.RBPU = 0;      /* liga os pull-ups do PORTB */

    unsigned char ticks = 0;
    while (1) {
        LATDbits.LATD2 = !PORTBbits.RB0;   /* botão ligado ao GND: pressionado = 0 */
        __delay_ms(10);
        if (++ticks >= 50) {               /* 50 x 10 ms = 500 ms */
            ticks = 0;
            LATDbits.LATD0 = !LATDbits.LATD0;
        }
    }
}
