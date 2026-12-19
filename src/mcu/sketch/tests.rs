use crate::mcu::arduino::Arduino;
use crate::mcu::pic18::PinOut;

fn run(core: &str, src: &str, seconds: f64) -> (Arduino, String) {
    let mut a = Arduino::new(core).unwrap();
    if let Err(e) = a.load_source(src) {
        panic!("{e}");
    }
    let steps = (seconds / 1e-3) as usize;
    let mut out = Vec::new();
    for _ in 0..steps {
        a.run_time(1e-3);
        out.extend(std::mem::take(&mut a.board.uart_out));
    }
    (a, String::from_utf8_lossy(&out).to_string())
}

#[test]
fn pisca_led_e_serial() {
    let src = r#"
const int LED = LED_BUILTIN;
int n = 0;
void setup() {
  pinMode(LED, OUTPUT);
  Serial.begin(9600);
  Serial.println("Ola");
}
void loop() {
  digitalWrite(LED, HIGH);
  delay(100);
  digitalWrite(LED, LOW);
  delay(100);
  n++;
  Serial.print("n=");
  Serial.println(n);
}
"#;
    let (a, out) = run("arduino_uno_r4", src, 0.65);
    assert!(out.starts_with("Ola\r\nn=1\r\nn=2\r\nn=3\r\n"), "{out:?}");
    assert!(!out.contains("n=4"), "{out:?}");
    let led = a.board.def.pins.iter().position(|p| p.0 == "D13").unwrap();
    assert_eq!(a.pin_outputs()[led], PinOut::Digital(true));
}

#[test]
fn linguagem_funcoes_vetores_switch_e_texto() {
    let src = r#"
#define N 5
int v[N] = {5, 3, 9, 1, 7};
int m[2][3] = {{1, 2, 3}, {4, 5, 6}};
char nome[] = "abc";
float media(int a[], int n) {
  long s = 0;
  for (int i = 0; i < n; i++) s += a[i];
  return (float)s / n;
}
int fat(int k) { return k <= 1 ? 1 : k * fat(k - 1); }
String dia(int d) {
  switch (d) {
    case 0: return "dom";
    case 1:
    case 2: return "semana";
    default: break;
  }
  return "?";
}
void setup() {
  Serial.begin(115200);
  Serial.println(media(v, N), 1);
  Serial.println(fat(6));
  Serial.println(m[1][2] * 10 + m[0][1]);
  Serial.println(sizeof(v) / sizeof(v[0]));
  Serial.println(dia(0) + "," + dia(2) + "," + dia(5));
  String s = "  Valor: ";
  s.trim();
  s += 42;
  Serial.println(s);
  Serial.println(s.length());
  Serial.println(nome);
  char buf[20];
  sprintf(buf, "%03d|%.2f|%s", 7, 3.14159, "ok");
  Serial.println(buf);
  byte b = 250;
  b += 10;
  Serial.println(b);
  unsigned int u = 0;
  u--;
  Serial.println(u);
  int x = 7 / 2;
  float y = 7 / 2.0;
  Serial.println(x);
  Serial.println(y);
  Serial.println(0x1F, BIN);
  Serial.println(map(512, 0, 1023, 0, 100));
  int cont = 0;
  while (true) { cont++; if (cont >= 3) break; }
  do { cont += 10; } while (cont < 30);
  Serial.println(cont);
  Serial.println('A');
  Serial.println(bitRead(5, 2));
}
void loop() {}
"#;
    let (_, out) = run("arduino_uno_r4", src, 0.01);
    let lines: Vec<&str> = out.split("\r\n").collect();
    let want = [
        "5.0",
        "720",
        "62",
        "5",
        "dom,semana,?",
        "Valor:42",
        "8",
        "abc",
        "007|3.14|ok",
        "4",
        "4294967295",
        "3",
        "3.50",
        "11111",
        "50",
        "33",
        "A",
        "1",
        "",
    ];
    assert_eq!(lines, want, "{out:?}");
}

#[test]
fn analogico_pwm_servo_e_interrupcao() {
    let src = r#"
#include <Servo.h>
Servo s;
volatile int pulsos = 0;
void conta() { pulsos++; }
void setup() {
  Serial.begin(9600);
  s.attach(9);
  s.write(90);
  analogWrite(5, 64);
  attachInterrupt(digitalPinToInterrupt(2), conta, RISING);
  pinMode(2, INPUT);
}
void loop() {
  int v = analogRead(A0);
  Serial.println(v);
  Serial.println(pulsos);
  delay(50);
}
"#;
    let mut a = Arduino::new("arduino_uno_r4").unwrap();
    a.load_source(src).unwrap();
    let mut level = 0.0;
    for k in 0..30 {
        if k % 5 == 0 {
            level = if level > 0.0 { 0.0 } else { 5.0 };
        }
        a.set_inputs(&[("A0", 2.5), ("D2", level)]);
        a.run_time(1e-3);
    }
    let out = String::from_utf8_lossy(&std::mem::take(&mut a.board.uart_out)).to_string();
    let first: Vec<&str> = out.split("\r\n").collect();
    assert_eq!(first[0], "512", "{out:?}");
    // subidas em 10 e 20 ms (a de 0 ms veio antes do attachInterrupt)
    a.run_time(0.03);
    let out = String::from_utf8_lossy(&std::mem::take(&mut a.board.uart_out)).to_string();
    assert_eq!(out, "512\r\n2\r\n");
    let k9 = a.board.def.pins.iter().position(|p| p.0 == "D9").unwrap();
    assert_eq!(a.board.pins[k9].servo_us.map(|u| u.round()), Some(1472.0));
    let k5 = a.board.def.pins.iter().position(|p| p.0 == "D5").unwrap();
    let (d, period) = a.board.pins[k5].pwm.unwrap();
    assert!((d - 64.0 / 255.0).abs() < 1e-9 && (1.0 / period - 490.0).abs() < 1e-6);
}

#[test]
fn esp32_ledc_adc_12_bits_e_printf() {
    let src = r#"
void setup() {
  Serial.begin(115200);
  ledcSetup(0, 5000, 8);
  ledcAttachPin(18, 0);
  ledcWrite(0, 128);
  int v = analogRead(34);
  Serial.printf("ADC=%d\n", v);
  dacWrite(25, 255);
}
void loop() { delay(1000); }
"#;
    let mut a = Arduino::new("esp32_devkit").unwrap();
    a.load_source(src).unwrap();
    a.set_inputs(&[("GPIO34", 1.65)]);
    a.run_time(0.01);
    let out = String::from_utf8_lossy(&a.board.uart_out).to_string();
    assert_eq!(out, "ADC=2048\n");
    let o = a.pin_outputs();
    let k18 = a
        .board
        .def
        .pins
        .iter()
        .position(|p| p.0 == "GPIO18")
        .unwrap();
    assert!(matches!(o[k18], PinOut::Digital(_)) || matches!(o[k18], PinOut::Analog(_)));
    let k25 = a
        .board
        .def
        .pins
        .iter()
        .position(|p| p.0 == "GPIO25")
        .unwrap();
    assert_eq!(o[k25], PinOut::Analog(1.0));
}

#[test]
fn erros_com_linha() {
    let mut a = Arduino::new("arduino_uno_r4").unwrap();
    let e = a
        .load_source("void setup() {\n  x = 3;\n}\nvoid loop() {}\n")
        .unwrap_err();
    assert!(e.contains("linha 2") && e.contains("'x'"), "{e}");
    let e = a
        .load_source("#include <WiFi.h>\nvoid setup(){}\nvoid loop(){}")
        .unwrap_err();
    assert!(e.contains("WiFi"), "{e}");
    let e = a.load_source("void setup(){}\n").unwrap_err();
    assert!(e.contains("loop"), "{e}");
}

#[test]
fn erro_em_execucao_vai_para_a_serial() {
    let (a, out) = run(
        "arduino_uno_r4",
        "int v[3];\nvoid setup(){ v[5] = 1; }\nvoid loop(){}",
        0.01,
    );
    assert!(a.error.is_some());
    assert!(
        out.contains("linha 2") && out.contains("fora do vetor"),
        "{out}"
    );
}

/// Exemplos clássicos da IDE do Arduino (escritos no mesmo estilo) precisam compilar e rodar.
#[test]
fn exemplos_classicos_do_arduino_rodam() {
    let sketches = [
        r#"
const int buttonPin = 2;
const int ledPin = 13;
int ledState = HIGH;
int buttonState;
int lastButtonState = LOW;
unsigned long lastDebounceTime = 0;
unsigned long debounceDelay = 50;
void setup() {
  pinMode(buttonPin, INPUT);
  pinMode(ledPin, OUTPUT);
  digitalWrite(ledPin, ledState);
}
void loop() {
  int reading = digitalRead(buttonPin);
  if (reading != lastButtonState) {
    lastDebounceTime = millis();
  }
  if ((millis() - lastDebounceTime) > debounceDelay) {
    if (reading != buttonState) {
      buttonState = reading;
      if (buttonState == HIGH) {
        ledState = !ledState;
      }
    }
  }
  digitalWrite(ledPin, ledState);
  lastButtonState = reading;
}
"#,
        r#"
int led = 9;
int brightness = 0;
int fadeAmount = 5;
void setup() {
  pinMode(led, OUTPUT);
}
void loop() {
  analogWrite(led, brightness);
  brightness = brightness + fadeAmount;
  if (brightness <= 0 || brightness >= 255) {
    fadeAmount = -fadeAmount;
  }
  delay(30);
}
"#,
        r#"
void setup() {
  Serial.begin(9600);
  while (!Serial) {
    ;
  }
}
void loop() {
  int sensorValue = analogRead(A0);
  float voltage = sensorValue * (5.0 / 1023.0);
  Serial.println(voltage);
  delay(1);
}
"#,
        r#"
#include <Servo.h>
Servo myservo;
int pos = 0;
void setup() {
  myservo.attach(9);
}
void loop() {
  for (pos = 0; pos <= 180; pos += 1) {
    myservo.write(pos);
    delay(15);
  }
  for (pos = 180; pos >= 0; pos -= 1) {
    myservo.write(pos);
    delay(15);
  }
}
"#,
        r#"
#include <LiquidCrystal.h>
const int rs = 12, en = 11, d4 = 5, d5 = 4, d6 = 3, d7 = 2;
LiquidCrystal lcd(rs, en, d4, d5, d6, d7);
byte smiley[8] = {
  B00000,
  B10001,
  B00000,
  B00000,
  B10001,
  B01110,
  B00000,
};
void setup() {
  lcd.createChar(0, smiley);
  lcd.begin(16, 2);
  lcd.print("hello, world!");
}
void loop() {
  lcd.setCursor(0, 1);
  lcd.print(millis() / 1000);
  lcd.write(byte(0));
}
"#,
        r#"
const int ledPin = LED_BUILTIN;
int ledState = LOW;
unsigned long previousMillis = 0;
const long interval = 1000;
int thisPin;
int ledPins[] = {2, 7, 4, 6, 5, 3};
int pinCount = 6;
void setup() {
  pinMode(ledPin, OUTPUT);
  for (int thisPin = 0; thisPin < pinCount; thisPin++) {
    pinMode(ledPins[thisPin], OUTPUT);
  }
  Serial.begin(9600);
}
void loop() {
  unsigned long currentMillis = millis();
  if (currentMillis - previousMillis >= interval) {
    previousMillis = currentMillis;
    if (ledState == LOW) {
      ledState = HIGH;
    } else {
      ledState = LOW;
    }
    digitalWrite(ledPin, ledState);
  }
  if (Serial.available() > 0) {
    int inByte = Serial.read();
    switch (inByte) {
      case 'a':
        digitalWrite(2, HIGH);
        break;
      case 'b':
        digitalWrite(3, HIGH);
        break;
      default:
        for (int thisPin = 2; thisPin < 7; thisPin++) {
          digitalWrite(thisPin, LOW);
        }
    }
  }
}
"#,
        r#"
#define NOTE_C4 262
#define NOTE_G3 196
int melody[] = {NOTE_C4, NOTE_G3, NOTE_G3, 220, NOTE_G3, 0, 247, NOTE_C4};
int noteDurations[] = {4, 8, 8, 4, 4, 4, 4, 4};
void setup() {
  for (int thisNote = 0; thisNote < 8; thisNote++) {
    int noteDuration = 1000 / noteDurations[thisNote];
    tone(8, melody[thisNote], noteDuration);
    int pauseBetweenNotes = noteDuration * 1.30;
    delay(pauseBetweenNotes);
    noTone(8);
  }
}
void loop() {
}
"#,
    ];
    for (k, src) in sketches.iter().enumerate() {
        let mut a = Arduino::new("arduino_uno_r4").unwrap();
        a.load_source(src)
            .unwrap_or_else(|e| panic!("sketch {k}: {e}"));
        a.board.uart_in.extend(b"ab");
        for _ in 0..200 {
            a.run_time(5e-3);
        }
        assert!(a.error.is_none(), "sketch {k}: {:?}", a.error);
    }
}

#[test]
fn matriz_de_led_do_uno_r4_wifi() {
    let src = r#"
#include "Arduino_LED_Matrix.h"
ArduinoLEDMatrix matrix;
const uint32_t coracao[] = {0x3184a444, 0x44042081, 0x100a0040};
uint8_t quadro[8][12] = {0};
void setup() {
  matrix.begin();
  matrix.loadFrame(coracao);
  delay(100);
  quadro[0][0] = 1;
  quadro[7][11] = 1;
  matrix.renderBitmap(quadro, 8, 12);
}
void loop() {}
"#;
    let (a, _) = run("arduino_uno_r4", src, 0.05);
    assert_eq!(a.led_matrix(), Some([0x3184a444, 0x44042081, 0x100a0040]));
    let (a, _) = run("arduino_uno_r4", src, 0.2);
    assert_eq!(a.led_matrix(), Some([0x8000_0000, 0, 1]));
}
