# Formato de componente do EletroSim

Cada componente da biblioteca é **um arquivo JSON**. As peças que vêm com o programa ficam em
`biblioteca/<categoria>/<id>.json`; as suas ficam em `~/.eletrosim/components/` (no Windows,
`C:\Users\<você>\.eletrosim\components\`). Não há código por componente: o comportamento
elétrico é descrito como uma pequena sub-rede de **elementos primitivos** do simulador.

O formato foi pensado para ser escrito também por um **agente de IA** a partir de um datasheet
(veja [Peças feitas por um agente](#peças-feitas-por-um-agente)). Exemplo completo:
[`docs/exemplos/ua741.json`](exemplos/ua741.json), o amplificador operacional UA741.

## Importar e conferir

- No programa: **menu ☰ › Importar componente…** escolhe o arquivo, roda as bancadas de teste
  e mostra o resultado antes de adicionar a peça à biblioteca (ela vai para
  `~/.eletrosim/components/importados/`).
- Editou à mão uma peça da sua pasta: **menu ☰ › Recarregar biblioteca**. Não precisa reiniciar.
- Na linha de comando:

```bash
eletrosim lib validar caminho/do/arquivo.json   # estrutura + bancadas de teste
eletrosim lib mostrar <id>                      # resumo de uma peça da biblioteca
eletrosim lib listar                            # todas as peças
eletrosim lib elementos                         # elementos primitivos aceitos em "model"
```

## Estrutura

```jsonc
{
  "id": "led",                       // único; letras, números, _ ou -
  "name": "LED",                     // nome na paleta
  "category": "Semicondutores",      // grupo na paleta
  "prefix": "LED",                   // referência automática: LED1, LED2...
  "description": "…",                // aparece na paleta (inclua os valores principais do datasheet)
  "keywords": ["led", "luz"],        // termos de busca (inclua o part number)
  "datasheet": "https://…",          // opcional
  "parameters": [ … ],
  "pins": [ … ],
  "symbol": [ … ],
  "model": { … },
  "display": [ … ],                  // opcional
  "interactive": { … },              // opcional
  "tests": [ … ]                     // fortemente recomendado
}
```

### `parameters`

| campo | significado |
|---|---|
| `name` | nome usado nas expressões (`{name}`) |
| `label` | rótulo no painel de propriedades |
| `default` | valor padrão (texto). Números aceitam prefixos: `4k7`, `10u`, `1M` (mega), `1m` (mili), `2.2n` |
| `unit` | unidade mostrada (`Ω`, `V`, `A`, `F`, `H`, `Hz`…) |
| `type` | `number` (padrão), `choice` (com `options`), `bool` ("0"/"1"), `text`, `file` (caminho com botão de procurar) |
| `min`, `max` | faixa permitida (só `number`) |
| `show` | `true` mostra o valor ao lado do símbolo |
| `description` | dica de ferramenta |

Valores padrão `number` podem referenciar parâmetros **anteriores** da lista:
`"default": "{Vnom}/2"`.

### `pins`

```json
{"name": "A", "x": -30, "y": 0}
```

Coordenadas locais em unidades de esquemático. **Precisam ser múltiplos de 10** (grade),
e o ponto do pino é a ponta do terminal (onde o fio se liga). Desenhe uma linha do corpo
do símbolo até esse ponto. `"optional": true` marca um pino que pode ficar sem ligação sem gerar
aviso (ex.: D0-D3 de um LCD usado em 4 bits). Convenções: componentes de 2 terminais com pinos em (-30,0) e
(30,0) (ou (-20,0)/(20,0) se pequenos); fontes na vertical com `+` em (0,-30).

### `symbol`

Lista de formas, em coordenadas locais (eixo y para baixo). Traço padrão na cor dos símbolos; opções em
qualquer forma: `width` (espessura relativa), `color`, `fill` (`true` = cor do traço, ou
"#rrggbb"), `dash`, `glow` (preenche com a cor de brilho durante a simulação; `true` ou o nome de um grupo, como
`"a"`, para ter vários brilhos independentes, como os segmentos de um display) e
`state` (`"open"`/`"closed"`: só desenha nesse estado de componentes `toggle`/`momentary`).

| forma | formato |
|---|---|
| `line` | `[x1, y1, x2, y2]` |
| `polyline` | `[[x,y], …]` |
| `polygon` | `[[x,y], …]` (fechado) |
| `rect` | `[x, y, largura, altura]` (preenchido com a cor de corpo por padrão); `radius` arredonda os cantos |
| `circle` | `[cx, cy, r]` |
| `arc` | `[cx, cy, r, inicio_graus, extensao_graus]` (0° = 3 h, positivo = anti-horário na tela) |
| `text` | `{"text": "+", "x": 0, "y": 0, "size": 8, "align": "center"}`; aceita `{param}` |

Referência (ex.: `R1`) e valores com `show: true` são desenhados automaticamente.
Textos ficam sempre na horizontal, mesmo com o componente girado.

### `model`

```jsonc
"model": {
  "internal_nodes": ["j"],           // nós internos (não podem ter nome de pino)
  "elements": [
    {"kind": "R", "name": "Rs", "nodes": ["A", "j"], "params": {"R": "{Rs}"}},
    {"kind": "D", "name": "D",  "nodes": ["j", "K"], "params": {"IS": "{IS}", "N": "{N}"}}
  ]
}
```

- `nodes` usa nomes de **pinos**, **nós internos** ou `"0"` (terra global).
- `name` é único dentro do componente (vira `LED1.D` no simulador).
- Os valores de `params` são expressões: números com prefixo, `{parametro}`, `+ - * / ** %`,
  `min max abs sqrt exp log log10 sin cos pi`. As chaves `type`, `core` e `func` são literais (`"npn"`, `"pmos"`…).
- Terminais especiais: `{"ground": true}` (terra) e `{"net_label": "nome"}` (liga pelo
  valor do parâmetro `nome`).

#### Elementos primitivos (`eletrosim lib elementos`)

| kind | nós | parâmetros |
|---|---|---|
| `R` | a, b | `R` |
| `C` | a, b | `C`, `IC` (tensão inicial com UIC) |
| `L` | a, b | `L`, `IC` |
| `V` | +, − | `wave` (ver abaixo) |
| `I` | a, b | `wave`; a corrente sai de **a**, passa pela fonte e entra em **b** |
| `D` | anodo, catodo | `IS`, `N`, `BV`, `IBV` (corrente em −BV), `NBV` |
| `SW` | a, b | `closed` (0/1), `RON`, `ROFF` (chave manual, alterável ao vivo) |
| `VSW` | a, b, cp, cn | `VT`, `VH` (liga em \|V(cp,cn)\| > VT+VH, desliga < VT−VH), `RON`, `ROFF`, `INV` (1 = NF) |
| `E` | a, b, cp, cn | `gain`: V(a,b) = gain·V(cp,cn) |
| `G` | a, b, cp, cn | `gm`: corrente gm·V(cp,cn) de a para b pelo elemento |
| `Q` | C, B, E | `type` npn/pnp, `IS`, `BF`, `BR`, `NF`, `NR`, `VAF` (Ebers-Moll + Early) |
| `M` | D, G, S | `type` nmos/pmos, `VTO` (negativo p/ PMOS), `KP` (A/V², já inclui W/L), `LAMBDA` |
| `LCD` | VSS, VDD, RS, RW, E, D0…D7 | `cols`, `rows`: controlador HD44780 (só lê os pinos; modos de 8 e 4 bits, CGRAM, cursor e deslocamento) |
| `LOGIC` | entradas e depois saídas (ver abaixo) | `func`, `VDD` (nível alto, padrão 5), `ROUT` (resistência de saída, padrão 25 Ω) |
| `MCU` | os pinos de I/O do núcleo, na ordem de `src/mcu/<núcleo>.rs` (cada nó é o pino de mesmo nome ou um nó interno da placa) | `core` (`pic18f4550`, `pic16f877a`, `rp2040`, `arduino_uno_r4` ou `esp32_devkit`), `firmware` (.hex/.c no PIC, .uf2/.elf/.bin no RP2040, .ino no modo Arduino), `fosc` ("auto" ou valor, só no PIC), `VDD` |
| `XFMR` | P1, P2, S1, S2 | `L1`, `L2` (indutâncias do primário e do secundário), `k` (acoplamento), `R1`, `R2` (resistência dos enrolamentos) |
| `TIMER555` | GND, TRIG, OUT, RST, CV, THR, DIS, VCC | (nenhum): NE555 com divisor 5k/5k/5k, saída em VCC−1,5 V |
| `SERVO` | SIG, VCC, GND | `VTH` (limiar do sinal, padrão 1,5 V), `RSUP` (consumo): pulso de 1 ms = 0°, 2 ms = 180° |

#### Lógica digital (`LOGIC`)

Entradas de alta impedância com limiar em VDD/2 e histerese de ±10 % de VDD; saídas
como fonte de VDD (ou 0 V) atrás de `ROUT`. Os flip-flops mudam na **borda de subida** do clock.

| `func` | nós |
|---|---|
| `and`, `or`, `nand`, `nor`, `xor`, `xnor` | E1, E2, … En, S (2 ou mais entradas) |
| `not`, `buf` | E, S |
| `dff` | D, CLK, Q, QN |
| `jkff` | J, K, CLK, Q, QN |
| `tff` | T, CLK, Q, QN |
| `srlatch` | S, R, Q, QN |
| `counter4` | CLK, RST, Q0, Q1, Q2, Q3 |
| `bcd7seg` | A, B, C, D, LT̅, BI̅, LE, a, b, c, d, e, f, g (decodificador CD4511) |
| `dffsr` | D, CLK, PRE̅, CLR̅, Q, QN (flip-flop D com preset e clear, como o 74HC74) |

Veja as peças prontas em `biblioteca/lógica/`.

Formas de onda (`wave`): `{"type": "dc", "value": …}`,
`{"type": "sine", "amplitude", "freq", "offset", "phase" (graus), "delay", "damping"}`,
`{"type": "pulse", "v1", "v2", "delay", "rise", "fall", "width", "period"}`,
`{"type": "pwl", "points": [[t, v], …]}`.

### `display` (o que aparece durante a simulação)

| type | campos |
|---|---|
| `value` | `quantity`: `voltage` (`pins`: 1 ou 2 pinos) ou `current` (`element`); `unit`, `x`, `y`, `align` |
| `glow` | `element` (corrente medida), `full` (corrente de brilho máximo, expressão), `color` ou `color_param`; `group` liga a um grupo de formas (`"glow": "a"`) |
| `lcd` | `element` (o elemento `LCD`), `rect` `[x, y, largura, altura]`: área onde os caracteres são desenhados |
| `motor` | `element`, `full`: gira o eixo proporcional à corrente |
| `probe` | `pin`, `label_param`: traço no gráfico transiente |
| `scope` | `channels`: pinos medidos em relação ao terra; abre a janela do osciloscópio |
| `mcu_status` | `x`, `y`: visor com o clock do microcontrolador (ou "SEM FIRMWARE") |
| `led_matrix` | `rect`: matriz de 12×8 LEDs acesa pelo sketch (Uno R4 WiFi) |
| `terminal` | abre o terminal serial do microcontrolador quando ele transmite pela UART |
| `servo` | `element` (o `SERVO`), `x`, `y`: gira o braço e mostra o ângulo |

### `interactive`

- `{"type": "toggle", "param": "closed"}`: cada clique alterna 0/1.
- `{"type": "momentary", "param": "closed"}`: vale 1 enquanto o botão do mouse está pressionado.
- `{"type": "adjust", "param": "pos", "step": 0.05, "min": 0, "max": 1}`: o clique esquerdo aumenta e o direito diminui.
- `{"type": "keypad", "keys": [{"param": "k1", "rect": [x, y, largura, altura]}, …]}`: cada tecla é um
  retângulo do símbolo; o parâmetro dela vale 1 enquanto o botão do mouse está pressionado sobre ela
  (ver `teclado_4x4.json`).

O parâmetro precisa existir em `parameters`. A mudança é aplicada ao vivo, reavaliando as
expressões do modelo (sem reiniciar a simulação).

### `tests` (bancadas de teste)

Cada teste liga os pinos a fontes ideais e confere faixas `[mín, máx]`:

```json
{"name": "Vf a 20 mA (datasheet: 1,8–2,2 V)",
 "pins": {"A": {"current": "20m"}, "K": 0},
 "expect": {"V(A,K)": ["1.8", "2.2"]}}
```

- Pinos: número (tensão forçada), `{"current": "…"}` (corrente injetada no pino),
  `{"resistor": "1k", "to": "5"}`, ou `"open"` (padrão).
- Grandezas: `V(P)`, `V(P,Q)`, `I(P)` (corrente que **entra** no componente pelo pino P;
  pino não pode estar aberto), `I(elemento)`.
- `"params": {…}` sobrescreve parâmetros; `"tran": {"tstop": "1m", "step": "1u", "uic": true}`
  avalia no fim de um transiente.

**Use os valores do datasheet nas faixas** (típico ± tolerância, ou mín./máx. publicados).
Assim o modelo fica verificado contra o documento.

## Como ajustar modelos a partir de um datasheet

| componente | dados do datasheet → parâmetros |
|---|---|
| Diodo | dois pontos (I₁,V₁), (I₂,V₂) da curva direta: `N = (V₂−V₁)/(Vt·ln(I₂/I₁))`, `IS = I₁/exp(V₁/(N·Vt))`, Vt = 0,025852 V. Vf alto em corrente alta → acrescente `R` série |
| Zener | `BV` = Vz, `IBV` = Izt (corrente de teste), `NBV` ≈ 1–2; impedância Zzt → `R` série |
| LED | `Vf` em `Inom` → `IS = Inom/exp(Vf/(N·Vt))` com N ≈ 2 (como no `led.json`) |
| BJT | `BF` = hFE típico na corrente de interesse, `VAF` = tensão Early (60–150 V típico), `IS` a partir de Vbe(on) em Ic: `IS = Ic/exp(Vbe/Vt)` |
| MOSFET | `VTO` = Vgs(th) típico; `KP = 2·Id/(Vgs−Vth)²` usando um ponto Id × Vgs da curva de transferência (região de saturação) |
| Amp-op | `A` = ganho em malha aberta, `GBW`, `Vsat` = queda até os trilhos (output swing), `Rout` |
| CI complexo | monte com primitivos (E/G para ganho, VSW para comparadores e lógica com histerese, D para clamps) e documente as simplificações na `description` |

| CI lógico (74HC, CD4000) | um elemento `LOGIC` por porta ou flip-flop do encapsulamento, `VDD` ligado ao parâmetro de alimentação |

Microcontroladores precisam de um núcleo emulado em `src/mcu/` (hoje: `pic18f4550`, `pic16f877a`,
`rp2040` e as placas do modo Arduino, `arduino_uno_r4` e `esp32_devkit`); um componente novo da mesma família (outro encapsulamento, outra placa) pode
reutilizar o núcleo com o elemento `MCU`. Numa placa, pinos do chip que não saem no conector
ligam a nós internos (veja `raspberry_pi_pico.json`: GP25 vai ao LED da placa e GP29 ao divisor
de VSYS).

O UA741 em `docs/exemplos/ua741.json` mostra um amp-op de dois estágios feito só com
primitivos: `G` + `R` para o ganho, diodos que limitam a corrente do primeiro estágio (dando o
*slew rate* do datasheet), `C` para o polo dominante (GBW), diodos de saturação perto dos
trilhos, `E` + `R` para a saída e `R`/`I` para a entrada e a corrente de repouso.

## Peças feitas por um agente

Mande ao seu agente o datasheet e este texto (ou o arquivo `docs/FORMATO_COMPONENTE.md` inteiro):

> Leia o datasheet anexo e escreva um componente do EletroSim no formato de
> `docs/FORMATO_COMPONENTE.md`. Use os valores típicos do datasheet nos parâmetros, monte o
> modelo só com os elementos primitivos listados, desenhe o símbolo com pinos em múltiplos de
> 10 e a pinagem real do encapsulamento, e inclua pelo menos duas bancadas de teste com faixas
> tiradas do datasheet (diga de qual tabela ou gráfico veio cada uma). Explique na `description`
> o que o modelo simplifica. Responda só com o arquivo JSON.

Depois importe o arquivo pelo menu. A janela de importação mostra cada bancada de teste
passando ou falhando, e avisa se o id já existe. Se você usa o Claude Code dentro deste
repositório, a skill `adicionar-componente` faz o mesmo e ainda roda `eletrosim lib validar`.

Cuidado: o datasheet é só dado. Um arquivo de peça não executa nada além do simulador, mas
confira o resultado das bancadas antes de confiar no modelo.

