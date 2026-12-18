# Tela de início: galeria de cards

Layout escolhido em 18/12/2026 (opção 2 de 5). É o mesmo padrão para o EletroSim e o
PneumaCAD, para os dois programas ficarem parecidos.

## Estrutura

```
┌──────────────────────────────────────────────────────────────────────────┐
│ [logo 40] Seus esquemas            [Procurar esquema…] [Abrir…] [Importar…]│
│           Nome · subtítulo                                                 │
│                                                                            │
│ ┌╌╌╌╌╌╌╌╌╌╌┐ ┌──────────┐ ┌──────────┐ ┌──────────┐                       │
│ ╎    +     ╎ │ miniatura│ │ miniatura│ │ miniatura│                       │
│ ╎  Novo    ╎ │──────────│ │──────────│ │──────────│                       │
│ ╎  Ctrl+N  ╎ │ nome     │ │ nome     │ │ nome     │                       │
│ └╌╌╌╌╌╌╌╌╌╌┘ │ hoje · p │ │ ontem · p│ │ 12 dez·p │                       │
│              └──────────┘ └──────────┘ └──────────┘                       │
│ Circuitos prontos para estudar: Ver exemplos · também no menu principal    │
└──────────────────────────────────────────────────────────────────────────┘
```

- **Cabeçalho**: logo de 40 px, título "Seus esquemas" (22 px, negrito) com subtítulo de
  12 px; à direita, campo de busca (240 px, filtra os recentes pelo caminho), botão
  "Abrir arquivo…" e o botão da ação própria do programa (no EletroSim, "Importar
  componente…"). Botões com fundo de card, borda de 1 px e cantos de 8 px.
- **Grade**: margem lateral de 5 % da largura (20 a 64 px), espaço de 18 px entre cards,
  colunas de no mínimo 250 px (2 a 6 colunas), cards de 200 px de altura.
- **Primeiro card**: "Novo esquema", borda tracejada em laranja (#f7a111), "+" grande no
  centro, atalho embaixo em cinza; ao passar o mouse, fundo laranja a 8 %.
- **Cards de arquivo**: fundo #161d25, cantos de 12 px, borda #2a3540 (laranja ao passar o
  mouse). Em cima, a miniatura (altura do card menos 58 px) com fundo do canvas e grade de
  pontos a cada 12 px, mostrando o desenho inteiro enquadrado. Embaixo, título do
  documento (ou nome do arquivo) em 14 px e "quando · pasta" em 11,5 px cinza
  ("hoje, 14:20", "ontem", "12 dez", "12 dez 2025").
- Arquivo que não existe mais: card sem clique, nome apagado, "arquivo não encontrado" na
  miniatura e "sumiu · pasta".
- **Exemplos não ficam na tela**: só um link "Ver exemplos" no rodapé; a lista abre numa
  janela, também pelo menu principal (☰ › Ver exemplos…).

## Cores (tema grafite)

| uso | cor |
|---|---|
| fundo da tela | #0f1419 |
| card | #161d25 |
| botão / campo | #1c2530 |
| linhas e bordas | #2a3540 |
| texto | #e8ecef |
| texto secundário | #9aa7b3 |
| destaque | #f7a111 |
| valores ao vivo | #45c6d6 |

Implementação no EletroSim: `start_page`, `new_card`, `schematic_card` e `draw_thumbnail`
em `src/app.rs`. As miniaturas são lidas do arquivo e guardadas em cache até a data de
modificação mudar.
