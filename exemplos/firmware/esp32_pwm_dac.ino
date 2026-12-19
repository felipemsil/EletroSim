// ESP32 no EletroSim (modo Arduino):
// o LED do GPIO18 acende e apaga devagar com PWM (LEDC), o potenciômetro no GPIO34
// controla a tensão do DAC no GPIO25 e o botão no GPIO4 liga e desliga o LED azul da placa.
const int LED_PWM = 18;
const int POT = 34;
const int BOTAO = 4;

volatile bool apertou = false;
bool azul = false;

void IRAM_ATTR botao() {
  apertou = true;
}

void setup() {
  Serial.begin(115200);
  ledcSetup(0, 1000, 8);         // canal 0, 1 kHz, 8 bits
  ledcAttachPin(LED_PWM, 0);
  pinMode(LED_BUILTIN, OUTPUT);
  pinMode(BOTAO, INPUT_PULLUP);
  attachInterrupt(digitalPinToInterrupt(BOTAO), botao, FALLING);
  Serial.println("ESP32 pronto");
}

void loop() {
  for (int brilho = 0; brilho <= 255; brilho += 5) {
    ledcWrite(0, brilho);
    int pot = analogRead(POT);     // 0 a 4095
    dacWrite(25, pot / 16);        // 0 a 255 → 0 a 3,3 V
    if (apertou) {
      apertou = false;
      azul = !azul;
      digitalWrite(LED_BUILTIN, azul);
      Serial.printf("botao: LED azul %s\n", azul ? "aceso" : "apagado");
    }
    delay(10);
  }
  Serial.printf("pot = %d (%.2f V)\n", analogRead(POT), analogRead(POT) * 3.3 / 4095);
}
