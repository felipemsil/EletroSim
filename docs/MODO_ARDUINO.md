# Modo Arduino (Uno R4 WiFi e ESP32)

No Arduino Uno R4 e no ESP32 DevKit o EletroSim não emula o chip: ele roda o próprio sketch
`.ino` num interpretador do C/C++ do Arduino, com cada função do Arduino ligada aos pinos da
placa no circuito. Não precisa de compilador nem da IDE do Arduino instalada: escolha o `.ino`
no parâmetro **Sketch** da placa (ou mande pela ponte com `eletrosim carregar sketch.ino`) e
aperte F5. Quando o arquivo muda, a simulação reinicia sozinha com o código novo.

Erros aparecem com o número da linha, tanto os de compilação (no aviso do microcontrolador)
quanto os da execução, como um índice fora do vetor (no terminal serial).

## O que funciona

**Linguagem:** `int`, `long`, `unsigned`, `byte`, `char`, `bool`, `float`, `double`,
`uint8_t`…`int64_t`, `String`, `const`, `static`, `volatile`; vetores de 1 e 2 dimensões com
`{ … }`, textos em vetores de `char`; funções (com recursão e vetores como parâmetro); `if`,
`while`, `do`, `for`, `switch`, `break`, `continue`, `return`, operador `?:`; `#define` (também
com parâmetros), `#ifdef`, `enum`, `sizeof`, conversões `(int)x` e `int(x)`, constantes `B1010`.

**Pinos e tempo:** `pinMode` (`INPUT`, `OUTPUT`, `INPUT_PULLUP`, `INPUT_PULLDOWN`),
`digitalWrite`, `digitalRead`, `analogRead`, `analogReadResolution`, `analogWrite`,
`analogWriteResolution`, `delay`, `delayMicroseconds`, `millis`, `micros`, `tone`, `noTone`,
`shiftOut`, `attachInterrupt` (`RISING`, `FALLING`, `CHANGE`), `detachInterrupt`,
`interrupts`, `noInterrupts`.

**Serial:** `begin`, `print`, `println` (com `HEX`, `BIN` e casas decimais), `write`,
`printf`, `available`, `read`, `peek`, `parseInt`, `parseFloat`, `readString`,
`readStringUntil`. `Serial`, `Serial1` e `Serial2` vão para o terminal serial do EletroSim.

**Bibliotecas:** `Servo` (e `ESP32Servo`) e `LiquidCrystal` (4 e 8 bits, `createChar`,
cursor, rolagem), ligadas ao servo e ao LCD 16×2 da biblioteca. No Uno R4 WiFi,
`Arduino_LED_Matrix` acende a matriz de 12×8 LEDs da placa: `begin`, `loadFrame` (três `uint32_t`)
e `renderBitmap` (`uint8_t quadro[8][12]`).

**Texto e contas:** `String` (`length`, `charAt`, `substring`, `indexOf`, `toInt`, `toFloat`,
`trim`, `toUpperCase`, `replace`, `+`, `==`…), `sprintf`, `snprintf`, `dtostrf`, `itoa`,
`strlen`, `strcmp`, `strcpy`, `strcat`, `atoi`, `atof`, `map`, `constrain`, `min`, `max`,
`abs`, `pow`, `sqrt`, `sin`/`cos`/`tan`, `random`, `bitRead`, `bitSet`, `bitWrite`…

## Cada placa

| | Arduino Uno R4 | ESP32 DevKit |
|---|---|---|
| Nível lógico | 5 V | 3,3 V |
| ADC | 10 bits (até 14), A0-A5 | 12 bits, GPIO32-39 e os do ADC2 |
| PWM | `analogWrite` a 490 Hz nos pinos ~ | `analogWrite` a 1 kHz e `ledcSetup`/`ledcAttachPin`/`ledcWrite` (também `ledcAttach` do núcleo 3.x) |
| DAC | `analogWrite(A0, …)` | `dacWrite(25 ou 26, …)` |
| LED da placa | `LED_BUILTIN` = 13 | `LED_BUILTIN` = 2 |

## O que ainda não funciona

Ponteiros (`*`, `&`), `struct` e `class` próprias, bibliotecas fora da lista acima (por
exemplo `Wire`, `SPI`, `WiFi`, `Keypad`, `DHT`), `pulseIn` e as tarefas do FreeRTOS do ESP32.
O tempo de cada instrução é uma média, então laços sem `delay` rodam numa velocidade parecida
com a da placa, mas não idêntica.
