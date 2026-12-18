/*
 * EletroSim - exemplo PIC18F4550: ADC, PWM e serial
 *   RA0/AN0: tensão do potenciômetro (0 a 5 V)
 *   RC2/CCP1: PWM com o mesmo valor -> brilho do LED
 *   RC6/TX: envia a leitura a 9600 bauds (abre o terminal serial do EletroSim)
 */
#include <xc.h>
#include <stdio.h>

#pragma config PLLDIV = 5, CPUDIV = OSC1_PLL2, USBDIV = 2, FOSC = HSPLL_HS
#pragma config WDT = OFF, PBADEN = OFF, LVP = OFF, MCLRE = ON
#pragma config PWRT = ON, BOR = OFF, VREGEN = OFF

#define _XTAL_FREQ 48000000

void putch(char c) {
    while (!TXSTAbits.TRMT)
        ;
    TXREG = c;
}

void main(void) {
    /* ADC: só AN0 analógico, resultado justificado à direita */
    ADCON1 = 0x0E;
    ADCON2 = 0xBE;
    ADCON0 = 0x01;
    /* PWM em CCP1 (RC2) usando o Timer2 */
    TRISC = 0x80;              /* RC7 (RX) entrada, o resto saída */
    PR2 = 0xFF;
    T2CON = 0x07;              /* Timer2 ligado, prescaler 1:16 */
    CCP1CON = 0x0C;            /* modo PWM */
    CCPR1L = 0;
    /* EUSART 9600 bauds com BRG de 16 bits */
    BAUDCON = 0x08;
    SPBRGH = 1249 >> 8;
    SPBRG = 1249 & 0xFF;
    TXSTA = 0x24;              /* TXEN, BRGH */
    RCSTA = 0x90;              /* SPEN, CREN */

    printf("EletroSim - PIC18F4550 pronto\r\n");
    while (1) {
        ADCON0bits.GO = 1;
        while (ADCON0bits.GO)
            ;
        unsigned int v = ((unsigned int)ADRESH << 8) | ADRESL;
        CCPR1L = (unsigned char)(v >> 2);
        CCP1CONbits.DC1B = v & 3;
        printf("ADC = %4u   %4u mV\r\n", v, (unsigned int)((unsigned long)v * 5000 / 1023));
        __delay_ms(200);
    }
}
