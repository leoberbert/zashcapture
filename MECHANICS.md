# Parâmetros funcionais

Este alvo é um utilitário de captura, não um jogo; movimento, vida e armas não se aplicam. Os números abaixo influenciam sua sensação e operação.

| Valor | Número | Origem |
|---|---:|---|
| Largura da barra de referência | 347 px | `capture/ui-tree.json` |
| Altura total observada na referência | 58 px | `capture/ui-tree.json` |
| Largura da barra ZashCapture | 390 px | Estimado; mantém todas as ações em uma linha |
| Altura da barra ZashCapture | 64 px | Estimado; ações e estado atual |
| Botão de ação ZashCapture | 29 px | `capture/ui-tree.json` |
| Altura da faixa de ferramentas | 32 px | `capture/ui-tree.json` |
| Largura dos botões principais | 29 px | `capture/ui-tree.json` |
| Quantidade de modos de captura no despachante | 11 valores observados | função `0x723454` |
| Operação raster | SRCCOPY `0x00CC0020` | função `0x722aa8` |
| Espera após captura de janela | 100 ms em uma ramificação | função `0x723454` |
| Tecla de parada rolável 1 | Esc (`0x1B`) | função `0x615f34` |
| Tecla de parada rolável 2 | Espaço (`0x20`) | função `0x615f34` |
| Duração do feedback no ZashCapture | 4 s | decisão própria, estimado |
| Quadros antes do screenshot automatizado | 120 | requisito do ambiente |

