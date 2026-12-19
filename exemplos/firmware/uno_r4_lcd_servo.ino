// Arduino Uno R4 WiFi no EletroSim (modo Arduino):
// o potenciômetro no A0 posiciona o servo no D9 e aparece no LCD 16x2 e na serial;
// a matriz de LED da placa mostra um coração.
#include <LiquidCrystal.h>
#include <Servo.h>
#include "Arduino_LED_Matrix.h"

LiquidCrystal lcd(12, 11, 5, 4, 3, 2);  // RS, E, D4, D5, D6, D7
Servo servo;
ArduinoLEDMatrix matriz;
const uint32_t coracao[] = {0x3184a444, 0x42081100, 0xa0040000};

const int POT = A0;
unsigned long ultimo = 0;
bool led = false;

void setup() {
  Serial.begin(9600);
  pinMode(LED_BUILTIN, OUTPUT);
  servo.attach(9);
  matriz.begin();
  matriz.loadFrame(coracao);
  lcd.begin(16, 2);
  lcd.print("EletroSim R4");
  Serial.println("Uno R4 pronto");
}

void loop() {
  int leitura = analogRead(POT);              // 0 a 1023
  int angulo = map(leitura, 0, 1023, 0, 180);
  servo.write(angulo);

  lcd.setCursor(0, 1);
  lcd.print("Servo: ");
  lcd.print(angulo);
  lcd.print(" graus  ");

  // pisca o LED L a cada meio segundo, sem travar o loop
  if (millis() - ultimo >= 500) {
    ultimo = millis();
    led = !led;
    digitalWrite(LED_BUILTIN, led);
    Serial.print("A0 = ");
    Serial.print(leitura);
    Serial.print("  servo = ");
    Serial.println(angulo);
  }
  delay(20);
}
