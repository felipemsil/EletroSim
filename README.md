<p align="center"><img src="assets/logo-512.png" width="120" alt="EletroSim"></p>

# EletroSim

Simulador de circuitos eletrônicos para Windows, de código aberto, escrito em Rust com [egui/eframe](https://github.com/emilk/egui). Você monta o esquema, aperta F5 e o circuito funciona na tela: chaves e botões respondem ao clique, LEDs acendem, os fios mostram a tensão em cores, e um PIC18F4550 roda o seu firmware de verdade.

É a reescrita em Rust da versão original do EletroSim em Python, com o mesmo formato de esquema `.esim`.

**Baixar:** o instalador `EletroSim-setup-x64.exe` fica em [Releases](https://github.com/felipemsil/EletroSim/releases). Depois de instalado, o EletroSim se atualiza sozinho a partir das versões publicadas aqui.

## O que ele faz

- **Simulação interativa em tempo real (F5):** clique nas chaves, segure os botões, gire os potenciômetros (botão direito diminui). Os fios ficam vermelhos com tensão positiva e azuis com negativa.
- **Microcontrolador PIC18F4550** emulado instrução por instrução, com GPIO, Timer0 a Timer3, ADC de 10 bits, PWM (CCP1/CCP2), EUSART, EEPROM e interrupções. Carrega o `.hex` (Intel HEX) do seu compilador, ou um `.c`, que ele compila sozinho com o MPLAB XC8 se estiver instalado.
- **Lógica digital:** portas AND, OR, NAND, NOR, XOR, XNOR, NOT e buffer, latch SR, flip-flops D, JK e T, e contador binário de 4 bits, misturáveis com o resto do circuito.
- **Displays:** LCD 16×2 (HD44780), display de 7 segmentos, LEDs, lâmpada e motor DC.
- **Instrumentos:** voltímetro, amperímetro, ponta de prova, osciloscópio de dois canais e terminal serial.
- **Análises:** ponto de operação (F8), transiente com gráfico e exportação CSV (F9), verificação elétrica (F7) e lista de materiais.
- **Motor de simulação** próprio (análise nodal modificada com Newton-Raphson, integração trapezoidal e estratégias de convergência) para resistores, capacitores, indutores, fontes, diodos, LEDs, transistores BJT e MOSFET, amplificador operacional, relés e chaves.
- **Exportar netlist SPICE** (`.cir`) para conferir em outro simulador.
- **11 exemplos** prontos, do divisor de tensão ao PIC com LCD e ao contador binário, no menu ☰ › Ver exemplos.

## Atalhos principais

| Tecla | O que faz |
| --- | --- |
| Clique na biblioteca, depois no esquema | Coloca a peça (R gira, M espelha, Esc termina) |
| Clique num pino | Começa um fio; cada clique faz um canto; termina noutro pino ou fio |
| Arrastar | Move a seleção; os fios ligados acompanham |
| F5 · Shift+F5 | Simular / pausar · parar |
| F7 · F8 · F9 | Verificação · ponto de operação · transiente |
| Ctrl+Z · Ctrl+Y | Desfazer · refazer |
| Roda · botão do meio | Zoom no cursor · arrastar a vista |

Valores aceitam prefixos de engenharia: `4k7`, `10u`, `2.2n`, `1M` (mega), `1m` (mili).

## Componentes próprios

Cada peça é um arquivo `.json` com pinos, símbolo, parâmetros e o modelo elétrico (ver as peças em [`biblioteca/`](biblioteca)). Para criar as suas, coloque os arquivos em `%USERPROFILE%\.eletrosim\components` (menu **☰ › Abrir pasta de componentes**) e use **☰ › Recarregar biblioteca**. Pastas extras podem entrar pela variável `ELETROSIM_LIBRARY_PATH`.

`eletrosim lib validar arquivo.json` confere uma peça nova antes de usar.

**Peças feitas por um agente de IA:** mande o datasheet ao seu agente junto com [`docs/FORMATO_COMPONENTE.md`](docs/FORMATO_COMPONENTE.md) e importe o `.json` que ele devolver em **☰ › Importar componente…**. O EletroSim roda as bancadas de teste da peça e mostra o resultado antes de adicioná-la. Exemplo pronto: [`docs/exemplos/ua741.json`](docs/exemplos/ua741.json), o amplificador operacional UA741.

## Arquivo de esquema `.esim`

É um JSON legível: `settings` (título, descrição, passo), `instances` (cada peça com referência, id da biblioteca, posição, rotação e parâmetros) e `wires` (os pontos de cada fio). As peças entram pelo id da biblioteca, por isso uma peça nova ou importada não muda o formato.

## Linha de comando

```text
eletrosim projeto.esim                      abre o esquema
eletrosim simular projeto.esim [--tran 10m] [--passo 10u] [--uic] [--csv saida.csv]
eletrosim exportar projeto.esim saida.cir   netlist SPICE
eletrosim verificar projeto.esim            verificação elétrica
eletrosim lib listar | mostrar <id> | validar [id|arquivo.json ...] | elementos
```

## Compilar

Precisa do Rust (rustup, 1.85 ou mais novo).

```powershell
cargo run --release
cargo test --release
```

Compilar o `.exe` do Windows a partir do Linux: `rustup target add x86_64-pc-windows-gnu`, instalar `gcc-mingw-w64` e rodar `cargo build --release --target x86_64-pc-windows-gnu`.

## Instalador e atualização automática

`installer/build.sh` gera, a partir do Linux, o `EletroSim.exe` e o instalador `target/instalador/EletroSim-setup-x64.exe` (NSIS: `apt install nsis gcc-mingw-w64`). O instalador:

- instala só para o usuário, sem pedir administrador, em `%LOCALAPPDATA%\Programs\EletroSim`, junto com os exemplos;
- cria atalhos no Menu Iniciar e (opcional) na Área de Trabalho;
- associa os arquivos `.esim` ao EletroSim, com ícone próprio (opcional);
- registra o desinstalador em Configurações › Aplicativos; desinstalar não apaga esquemas, componentes nem registros;
- aceita `/S` (silencioso) e `/RELAUNCH` (abre o app no fim).

A cópia instalada procura versões novas ao abrir, no máximo a cada 6 horas (desliga em **? › Procurar ao abrir**; **? › Procurar atualizações** busca na hora). Ela consulta o GitHub Releases deste repositório e só aceita uma versão que:

- tenha a tag `vX.Y.Z`, maior que a versão do app (`Cargo.toml`);
- não seja rascunho nem pré-lançamento;
- traga o arquivo `EletroSim-setup-x64.exe`, baixado só deste repositório.

O download confere o tamanho e o SHA-256 publicados pelo GitHub. Depois o app fecha (perguntando antes se há alterações não salvas), roda o instalador em silêncio e abre de novo.

Para publicar uma versão nova, basta aumentar `version` no `Cargo.toml` e enviar à `main`. O workflow `.github/workflows/publicar-versao.yml` roda os testes no Windows, monta o `.exe` e o instalador, cria a tag `vX.Y.Z` e publica a versão com o instalador anexado. As cópias instaladas encontram a versão na próxima abertura.

O executável não é assinado, então o Windows SmartScreen pode avisar na primeira vez ("Mais informações › Executar assim mesmo").

## Licença

[MIT](LICENSE). As peças da biblioteca e os exemplos seguem a mesma licença.
