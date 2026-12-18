# Tela de início: galeria de cards

Layout escolhido em 18/12/2026 (opção 2 de 5). É o mesmo padrão para o EletroSim e o
PneumaCAD, para os dois programas ficarem parecidos.

## Estrutura

Igual à tela de início do PneumaCAD (print do Felipe, 18/12), com o laranja do EletroSim
no lugar do azul.

- **Barra de cima**: ☰, aba "Início" e "+", desfazer, refazer e "?" à direita.
- **Cabeçalho**: logo de 50 px e "Seus esquemas" em 28 px, sem subtítulo. À direita, campo de
  busca de 375 × 50 px com lupa ("Procurar esquema", filtra os recentes pelo caminho) e o botão
  "Abrir arquivo…" (46 px de altura, fundo #373f4e, sem borda). Nada mais na tela: exemplos e
  "Importar componente…" ficam no menu ☰.
- **Grade**: margem lateral de ~3,6 % da largura (20 a 70 px), 32 px entre cabeçalho e grade,
  24 px entre cards, colunas de no mínimo 300 px (2 a 6), cards de 245 px de altura.
- **Primeiro card**: "Novo esquema" sem fundo, borda tracejada arredondada (2 px) na cor de
  destaque, "+" de 34 px e o texto em 17 px na mesma cor.
- **Cards de arquivo**: cantos de 10 px, borda #3a4350 (destaque ao passar o mouse). Em cima,
  a miniatura (card menos 80 px) em #212830 com pontos #3a4451 a cada 16 px, mostrando o desenho
  inteiro enquadrado. Embaixo, em #2a313b, o título do documento (ou nome do arquivo) em 16 px e
  "quando · duas últimas pastas" em 13,5 px ("hoje, 10:05 · Felipe\Desktop", "ontem", "5 nov").
- Arquivo que não existe mais: card sem clique, nome apagado, "arquivo não encontrado" na
  miniatura e "sumiu · pasta".

## Cores (grafite azulado)

| uso | cor |
|---|---|
| fundo da tela e barra de cima | #222933 |
| parte de baixo do card | #2a313b |
| miniatura / pontos | #212830 / #3a4451 |
| campo de busca | #1c222b |
| botão | #373f4e |
| linhas e bordas | #3a4350 |
| texto / secundário | #e6e8eb / #9ca4af |
| destaque | #f7a111 no EletroSim (azul no PneumaCAD) |

Implementação no EletroSim: `start_page`, `search_box`, `new_card`, `schematic_card` e
`draw_thumbnail` em `src/app.rs`. As miniaturas são lidas do arquivo e guardadas em cache até a
data de modificação mudar.
