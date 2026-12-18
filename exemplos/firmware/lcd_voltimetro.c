/*
 * EletroSim - exemplo PIC18F4550: LCD 16x2 (HD44780) em modo de 4 bits
 *   RB4..RB7: D4..D7 do LCD    RB3: E    RB2: RW (sempre 0)    RB1: RS
 *   RA0/AN0:  tensão do potenciômetro, mostrada no LCD com uma barra
 * O caractere 0 da CGRAM é desenhado pelo programa (um raio).
 */
#include <xc.h>

#pragma config PLLDIV = 5, CPUDIV = OSC1_PLL2, USBDIV = 2, FOSC = HSPLL_HS
#pragma config WDT = OFF, PBADEN = OFF, LVP = OFF, MCLRE = ON
#pragma config PWRT = ON, BOR = OFF, VREGEN = OFF

#define _XTAL_FREQ 48000000

#define LCD_RS LATBbits.LATB1
#define LCD_RW LATBbits.LATB2
#define LCD_E  LATBbits.LATB3

static void lcd_nibble(unsigned char n) {
    LATB = (unsigned char)((LATB & 0x0F) | (n << 4));
    LCD_E = 1;
    __delay_us(1);
    LCD_E = 0;
    __delay_us(40);
}

static void lcd_byte(unsigned char rs, unsigned char b) {
    LCD_RS = rs;
    lcd_nibble(b >> 4);
    lcd_nibble(b & 0x0F);
    if (!rs && b < 4)
        __delay_ms(2);             /* limpar / início demoram mais */
}

static void lcd_cmd(unsigned char c) { lcd_byte(0, c); }
static void lcd_char(char c) { lcd_byte(1, (unsigned char)c); }

static void lcd_text(const char *s) {
    while (*s)
        lcd_char(*s++);
}

static void lcd_goto(unsigned char row, unsigned char col) {
    lcd_cmd((unsigned char)(0x80 | (row ? 0x40 : 0x00) | col));
}

static const unsigned char raio[8] = {0x02, 0x04, 0x08, 0x1F, 0x02, 0x04, 0x08, 0x00};

static void lcd_init(void) {
    TRISB = 0x00;
    LATB = 0x00;
    __delay_ms(20);
    LCD_RS = 0;
    LCD_RW = 0;
    lcd_nibble(0x3);               /* sequência de inicialização por instrução */
    __delay_ms(5);
    lcd_nibble(0x3);
    __delay_us(150);
    lcd_nibble(0x3);
    lcd_nibble(0x2);               /* passa para 4 bits */
    lcd_cmd(0x28);                 /* 4 bits, 2 linhas, 5x8 */
    lcd_cmd(0x0C);                 /* display ligado, sem cursor */
    lcd_cmd(0x06);                 /* incrementa, sem deslocar */
    lcd_cmd(0x01);                 /* limpa */
    lcd_cmd(0x40);                 /* CGRAM: caractere 0 */
    for (unsigned char i = 0; i < 8; i++)
        lcd_char((char)raio[i]);
}

void main(void) {
    ADCON1 = 0x0E;                 /* só AN0 analógico */
    ADCON2 = 0xBE;                 /* justificado à direita */
    ADCON0 = 0x01;
    TRISA = 0x01;
    lcd_init();
    lcd_goto(0, 0);
    lcd_char(0);
    lcd_text(" EletroSim LCD");
    while (1) {
        ADCON0bits.GO = 1;
        while (ADCON0bits.GO)
            ;
        unsigned int adc = ((unsigned int)ADRESH << 8) | ADRESL;
        unsigned int mv = (unsigned int)((unsigned long)adc * 5000 / 1023);
        lcd_goto(1, 0);
        lcd_char((char)('0' + mv / 1000));
        lcd_char('.');
        lcd_char((char)('0' + mv / 100 % 10));
        lcd_char((char)('0' + mv / 10 % 10));
        lcd_text("V ");
        unsigned char bar = (unsigned char)((unsigned long)adc * 10 / 1023);
        for (unsigned char i = 0; i < 10; i++)
            lcd_char(i < bar ? (char)0xFF : ' ');
        __delay_ms(100);
    }
}
