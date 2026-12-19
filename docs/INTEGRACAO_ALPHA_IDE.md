# Integração Alpha IDE → EletroSim

Objetivo: programar na Alpha IDE e, com um botão, mandar o firmware compilado para o
EletroSim, que coloca o arquivo no microcontrolador do esquema aberto e começa a simular.

## O que o EletroSim já faz (lado do EletroSim)

1. **Ponte local.** Com o EletroSim aberto, ele escuta em `127.0.0.1:47321` (só a própria
   máquina). Cada conexão manda **uma linha de JSON** e recebe uma linha de resposta.

   | pedido | resposta |
   |---|---|
   | `{"cmd": "carregar", "firmware": "C:\\proj\\build\\main.hex"}` | `{"ok": true, "ref": "U1", "mensagem": "Firmware main.hex recebido em U1; simulação iniciada."}` |
   | `{"cmd": "carregar", "firmware": "...", "ref": "U2", "esquema": "C:\\proj\\placa.esim", "simular": false}` | idem, sem iniciar a simulação |
   | `{"cmd": "status"}` | `{"ok": true, "versao": "0.4.0", "esquema": "...", "simulando": true, "microcontroladores": [{"ref": "U1", "peca": "pic18f4550", "firmware": "..."}]}` |
   | `{"cmd": "parar"}` | `{"ok": true, "mensagem": "Simulação parada."}` |

   Erros voltam como `{"ok": false, "erro": "texto para mostrar ao usuário"}`, por exemplo
   quando o esquema tem dois microcontroladores e o pedido não diz qual (`ref`), quando o
   arquivo não existe ou quando o esquema aberto tem alterações não salvas e o pedido manda
   abrir outro.

2. **Linha de comando** (mais simples para a IDE chamar):

   ```text
   eletrosim carregar build\main.hex [--ref U1] [--esquema placa.esim] [--parado]
   eletrosim status
   ```

   `carregar` usa a ponte; se o EletroSim não estiver aberto, abre (com o esquema, se veio) e
   espera até 25 s por ele. Código de saída 0 = carregou; 1 = erro, com a mensagem na saída de
   erro.

3. **Recarga automática.** Enquanto simula, o EletroSim confere a cada segundo a data do
   arquivo de firmware de cada microcontrolador. Se a IDE recompilar por cima do mesmo
   arquivo, a simulação reinicia sozinha com o firmware novo.

Formatos aceitos hoje:

| Microcontrolador | Arquivo |
|---|---|
| PIC18F4550, PIC16F877A | `.hex` (Intel HEX) ou `.c` (o EletroSim compila com o MPLAB XC8 se estiver instalado) |
| Raspberry Pi Pico (RP2040) | `.uf2` do Pico SDK ou da IDE do Arduino; também `.elf` e `.bin` |
| Arduino Uno R4, ESP32 DevKit | o próprio sketch `.ino`, sem compilar (modo Arduino, ver `docs/MODO_ARDUINO.md`) |

Se o arquivo não combina com o microcontrolador escolhido, a resposta traz `ok: false` e diz o
formato certo. Novos núcleos usam a mesma ponte: só muda o arquivo.

## O que a Alpha IDE precisa fazer (lado da Alpha IDE)

1. Um botão ou atalho **"Simular no EletroSim"** ao lado de "Compilar".
2. Ao clicar: compilar o projeto e, se deu certo, mandar o arquivo gerado:
   - ou rodar `eletrosim carregar <arquivo> [--esquema <esquema do projeto>]` e mostrar a
     saída (sucesso ou erro) na barra de status / painel de logs da IDE;
   - ou abrir um `TcpStream` em `127.0.0.1:47321`, escrever a linha JSON de `carregar` e ler a
     linha de resposta (em Rust: `std::net::TcpStream`, `serde_json`).
3. No projeto `.alf`, guardar opcionalmente o esquema do EletroSim que acompanha o projeto e a
   referência do microcontrolador (ex.: `"eletrosim": {"esquema": "placa.esim", "ref": "U1"}`),
   para mandar `esquema` e `ref` em cada pedido.
4. Achar o `eletrosim.exe`: o instalador grava a pasta em
   `HKCU\Software\EletroSim\InstallDir` (padrão `%LOCALAPPDATA%\Programs\EletroSim`).
5. Opcional: usar `{"cmd": "status"}` para mostrar na IDE se o EletroSim está aberto e qual
   firmware está rodando.

Nada disso precisa de rede: a porta só aceita conexões da própria máquina.
