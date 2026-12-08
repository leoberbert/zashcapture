# Pendências de paridade: ZashCapture × FastStone 8.2

Data do teste: 2026-12-01. Mesma máquina, os dois executáveis abertos lado a lado.
Referências em `out/ref-*.png`; capturas do ZashCapture em `out/z-*.png`.

Legenda de status: **verificado** (executado e observado), **não verificado visualmente** (comportamento confirmado por janela/código, mas a captura de tela não mostra o conteúdo), **não executado** (não testado nesta sessão).

## Regressão de captura (2026-12-01)

Instância isolada (`ZASHCAPTURE_HOME` temporário, destino Arquivo), acionada pela barra de ferramentas com cliques reais. Resultado conferido pela dimensão do arquivo gerado.

| Função | Resultado | Evidência |
|---|---|---|
| Capturar janela ativa (barra) | verificado após correção | 1430×748 do Bloco de notas, texto conferido |
| Tela inteira | verificado | 1920×1080 |
| Região retangular | verificado | arraste 400,300 → 900,600 gerou 500×300 |
| Janela/objeto | verificado | 1428×640; captura o controle sob o cursor, não a janela inteira |
| Região de tamanho fixo | verificado | 400×300 (padrão) |
| Forma livre | verificado | contorno de 400×300 |
| Rolagem | verificado (área visível + rolagem) | Bloco de notas com 400 linhas: 1428×7234 |
| Régua | verificado | "W=500 px", escala e botões visíveis |
| Conta-gotas | verificado | leitura RGB(12,12,12) #0C0C0C |
| Menu da engrenagem | verificado | Configurações, Ajuda, Lupa, Conta-gotas, Mira, Régua, Converter PDF, Unir imagens, Aparência, Sobre, Sair |
| Lupa | abre; visual não verificado | botão fica marcado; a janela não aparece na captura |
| Mira | abre; visual não verificado | botão fica marcado; linhas não aparecem na captura |
| Gravador: início | verificado | AVI criado em `video_dir` ao clicar Gravar |
| Configurações: abas Barra e Captura, tema escuro | verificado | troca de abas funciona; `dark_theme: false` gravado em `settings.json` após desmarcar e OK |
| Gravador: parada pelo botão Parar | verificado | tela cheia: janela volta a "Gravador de tela" e o AVI para de crescer; RIFF = tamanho − 8 e `idx1` presente |

Configurações (verificado nesta rodada, isolado, `settings.json` lido após OK): Imprimir: "Imprimir direto" gravado `print_direct: true`. Salvar auto: formato JPEG e "Copiar para a área de transferência" gravados (`format: Jpeg`, `also_clipboard: true`). Cancelar: alteração em "Repetir última captura" não gravou (arquivo idêntico). Não testado: Atalhos (captura de tecla exige teclas, que o harness não registra), Nome do arquivo (campo de texto), "Qualidade JPEG" (+/−) e "Pasta de saída" (seletor).

Verificado nesta rodada: menu Editar (Selecionar tudo; Copiar pelo menu copia 500×350 para a área de transferência); Cores, Exibir, Ferramentas e Ajuda abrem com os itens listados; Configurações abre com "Configurações... F12".

Troca de menu: corrigido. Causa: menu aberto por hover em outro cabeçalho recebia o clique segurado no mesmo cabeçalho como "clique fora" e fechava (`modal.rs` `draw_menu`: press na faixa da barra não conta como clique fora quando o menu tem hops). Verificado com clique segurado: Efeitos (por hover) permanece aberto; Abas e Ferramentas abrem por clique segurado a partir de outro menu; clique segurado no canvas fecha o menu.
Observação do harness: cliques rápidos do AHK às vezes não são registrados pelo app (press e release no mesmo frame). Os "menus vazios" da rodada anterior eram esse efeito; cliques segurados (`drag.ahk` com início = fim) abrem os menus.

Atalhos do editor com tecla mantida (`key3.ahk`, 300 ms): Ctrl+P abre modal Imprimir (Cancelar fecha); Ctrl+N abre "Nova imagem" (Cancelar fecha); Ctrl+O abre "Abrir imagens" (Cancelar fecha); Ctrl+Shift+V cria aba "Área de transferência" 500×350; Ctrl+E abre "Ajustar cores"; Ctrl+J abre "Definir tamanho da seleção"; Ctrl+Shift+P ativa conta-gotas (RGB exibido). Tecla W sem modificador (`OpenLocation` em `editor_menus.rs`) não teve efeito visível em aba não salva: inconclusivo. Ctrl+W não está vinculado no código; Shift+W também não existe. Efeitos, Abas e Cores: itens listados, não executados.

Ajuda (engrenagem › Ajuda, F1): verificado. Abre diálogo "Ajuda" com a lista de atalhos globais; OK fecha.

Menu Aparência (engrenagem): **corrigido** após a regressão (problema 8). Clique em Aparência abre o submenu sem fechar o menu; Clara e Escura trocam o tema e persistem `dark_theme`.

## Editor

| Função | Resultado | Evidência |
|---|---|---|
| Retângulo de seleção | verificado | arraste 560,380 → 820,520 mostrou "Seleção 471 x 254" |
| Desenhar (linha) | verificado | linha vermelha de 4 px no canvas |
| Desfazer / Refazer (botões) | verificado | linha removida e restaurada; Desfazer fica cinza sem histórico |
| Copiar seleção | verificado | área de transferência 471×254 |
| Salvar pelo botão | verificado | diálogo "Salvar imagem" gravou `Captura.png` 1920×1080 (imagem inteira, não a seleção) |
| Atalho Ctrl+S | verificado só com Ctrl mantido | ~300 ms abre o diálogo; pressão rápida não foi registrada no teste |
| Menus Arquivo, Exibir | verificado | dropdown abre com clique normal e permanece aberto; clicar em outro menu fecha o aberto e não abre o novo (ver problema 5) |
| Ferramenta de texto (T) | verificado | clique no canvas cria edição; texto em vermelho; Esc encerra e confirma. Enter não confirma (ver Editor) |
| Retângulo + Cortar | verificado | seleção 543×362 cortada; pixels viram buraco transparente; mensagem "Seleção recortada e copiada"; aba fica suja. Comportamento de referência não conferido |
| Recortar (botão) | verificado | tamanho após recortar 542×362 (1 px a menos que a seleção; causa não apurada) |
| Redimensionar (50 %) | verificado | diálogo Porcentagem/Pixels, reamostragem; 542×362 → 271×181; Aplicar atualiza tamanho |
| Desfazer / Refazer após redimensionar | verificado | Desfazer volta a 542×362; Ctrl+Y refaz para 271×181 |
| Colar | verificado | colagem flutuante 543×362 com moldura tracejada |
| Ctrl+Z com colagem flutuante | verificado | remove a colagem e mantém 271×181; Ctrl+Y depois não restaurou a colagem. Provável: cancelamento sem entrada no histórico; não comprovado |
| Zoom 200 % (Exibir) | verificado | barra mostra "Zoom: 200%"; canvas em 2× |
| Abrir (botão) | verificado | diálogo "Abrir imagens" lista arquivos; PNG válido abre em nova aba 1920×1080, zoom 55 % automático. Arquivo JSON dá "The image format could not be determined" (correto) |
| Imprimir (botão) | parcial | abre modal "Imprimir" com impressoras (Microsoft Print to PDF, OneNote); Cancelar fecha. Impressão não executada |
| Fechar aba suja | verificado | aviso "Captura foi modificada e não foi salva. Fechar sem salvar?" com Sim/Não; Sim fecha e a barra volta |

Atalhos do editor: ver linha 37. Ctrl+W não existe no código. Esc sem operação pendente fecha a aba ativa (`workspace.rs` `keyboard`; ajuda do app: "Esc cancelar / fechar o editor"). Na sequência de teste, Esc usados para fechar diálogos somados a Esc de fechamento fecharam as abas e depois o editor. Comportamento previsto pelo código; a referência não foi conferida.

## Gravador de tela

| Item | FastStone (referência) | ZashCapture | Status |
|---|---|---|---|
| Áudio do microfone | ligado | desligado por padrão | verificado (`z-rec-open.png`) |
| Qualidade | "Good" (texto) | 75 % (numérico, +/-) | verificado (`z-rec-opts.png`) |
| Quadros por segundo | 10 | 10 | verificado |
| Destacar cursor | ligado | desligado por padrão | verificado |
| Opção de cliques | "cliques" ligado | ausente (só Cursor e Destacar cursor) | verificado |
| Repetir última região | — | desabilitado na primeira abertura | verificado; comportamento da referência não confirmado |
| Tamanho da janela | FSRecorder 295×310 | 336×391 (recolhido) / 336×459 (com Opções) | verificado |
| Tamanho da região | mostra (600×348) | não mostra | verificado |
| Formato de saída | WMV | AVI (MJPEG + PCM) | verificado pelo código; não comparado por arquivo |
| Editor de vídeo | presente | ausente | verificado |
| Diálogo de parada (Retomar / Salvar / Descartar) | presente | não verificado | não executado |
| Fechar com X em modo gravando | — | ignorado (usar Parar) | código; não executado |
| Fechar com X em modo ocioso | — | volta à barra | verificado (`close_rec.ahk`, barra permaneceu em 1100,20) |

Gravação de tela cheia: após cerca de 80 s o AVI chegou a 451 MB (MJPEG, 1920×1080). O arquivo ficou sem finalização porque o teste encerrou o processo, não pelo Parar. Os cliques do teste estavam 22 px acima do botão (a faixa de título desloca o conteúdo); o botão funciona.

## Ferramentas de tela

| Ferramenta | Abertura | Comportamento | Diferença de aparência | Status |
|---|---|---|---|---|
| Lupa | Engrenagem › Lupa de tela (3 Down) | Janela de tela cheia `ZashMagnifier` (0,0 1920×1080), zoom padrão 2.0, segue o cursor | Captura BitBlt sai preta; comparação com `ref-magnifier.png` impossível | Abertura e fechamento verificados; visual não verificado |
| Conta-gotas | Engrenagem › Conta-gotas (4 Down) | Lupa com `RGB(r,g,b) #HEX` no painel; clique abre diálogo "Seletor de Cor da Tela" com RGB, Dec, Hex, Copiar, Selecionar outra cor, Fechar | Painel legível em `z-tool-picker.png`; referência FastStone do conta-gotas não existe em `out/` (`ref-picker2.png` é JSON do autoteste; `ref-picker.png` é recorte do YouTube) | Painel e diálogo verificados; formato contra FastStone não comparado |
| Mira | Engrenagem › Mira de tela (5 Down) | Três janelas: linha horizontal, linha vertical e painel "Mira" (1676,748 244×284); linhas seguem o cursor | Linhas e painel não aparecem na captura BitBlt (janelas em camada) | Seguimento verificado por `GetCursorPos` (cursor 1919,320 = linhas em y=320 e x=1919); visual não verificado; painel comparado a `ref-crosshair-panel.png` não |
| Régua | Engrenagem › Régua de tela (6 Down) | Janela 500×100 em 710,490 com "W=500 px" e botões | Zash: tema escuro, escala 0–450 visível, 7 ícones. FastStone: fundo branco, escala 50–500, ícones de orientação, recorte, diagonal, asterisco, traço, X e alças nas extremidades | Abertura, medida e fechamento verificados; diferenças de tema, escala e ícones observadas; ações dos ícones não executadas |

Observação sobre o conta-gotas: a leitura de 12,12,12 (`#0C0C0C`) coincide com o fundo do terminal sob o cursor, mas a posição real do cursor no momento da leitura não foi medida. Precisão pixel a pixel: não comprovada.

Observação sobre fechamento: lupa, conta-gotas, mira e régua leem Esc por estado global de tecla. Um Esc de pulso curto (`Send` sem espera) não fechou a lupa; Esc mantido por 300 ms fechou. Isso é artefato de automação, mas vale confirmar com teclado real.

Configuração das ferramentas: lupa, conta-gotas, mira e régua não abrem tela de configuração própria. A referência usa padrões próprios. Não verificado se a referência oferece tela de configuração para cada uma.

## Problemas observados no ZashCapture

1. **Editor aberto sem ação confirmada.** Em duas sequências de teste com clique na engrenagem (1427,58) e teclas Down/Enter, a janela `Captura — ZashCapture Editor` (0,0 1296×799) apareceu no lugar da barra. Na primeira vez, a barra voltou em 802,26 em vez de 1100,20. Na segunda, a barra voltou em 1100,20. Causa não determinada. Hipótese a verificar: Enter com foco numa barra de ferramentas aciona botão (por exemplo "Abrir"); ou o clique não abriu o menu e as teclas foram para a barra.
2. **Barra em 802,26 (uma vez).** O ZashCapture usa uma única janela para barra e editor. Após o ciclo editor → barra (fechar editor, ocultar na bandeja, reexibir), a posição salva pode mudar. Não reproduzido nas execuções seguintes.
3. **Clique no overlay do conta-gotas abre diálogo de cor.** Comportamento esperado de conta-gotas, registrado como observação.
4. **Aba do editor continua com " *" depois de Salvar pelo diálogo.** O arquivo é gravado corretamente e `save_to` (`app/src/editor.rs`) limpa `dirty`, mas aba e título mostram " *" após o salvamento (observado em duas gravações). Causa não identificada. A pilha de desfazer não tem entrada extra, então não há traço gravado no clique.
5. **Clique em outro menu do editor fecha o aberto sem abrir o novo.** Nesta rodada, clique normal abriu Arquivo e Exibir e mantiveram o dropdown aberto. Clicar em Exibir com Arquivo aberto só fechou Arquivo. Causa não determinada. A suspeita de "popup só com botão pressionado" da rodada anterior não se repetiu.
6. **Enter não confirma o diálogo "Salvar imagem" no teste.** Tecla mantida ~300 ms não salvou. Pode ser limitação do envio de tecla pelo harness; não confirmado com teclado real.
7. **Zoom do editor mudou de 55 % para 235 % sem ação deliberada.** Causa não determinada; possivelmente tecla enviada pelo harness durante os testes.
8. **Menu Aparência da engrenagem fechava o menu (corrigido).** Causa: o submenu abre no hover. Com o menu encostado na borda direita, a janela crescia para a direita e `fit_span` (`win.rs`) a deslocava para a esquerda. A coluna principal saía de baixo do ponteiro, e o clique seguinte caía no primeiro item do submenu ("Escura"), que fechava o menu. A hipótese anterior (perda de foco) não se confirmou. Correção: `win::set_menu_framed` mantém a coluna principal na posição e abre o submenu à esquerda quando não cabe à direita (`Menu::sub_left` em `modal.rs`). Verificado na instância isolada: submenu abre à esquerda com a coluna no lugar; Clara e Escura aplicam e persistem; ciclo repetido nos dois temas. Não verificado: retorno da janela à largura original ao fechar só o submenu.
9. **Barra voltava deslocada após Configurações pela engrenagem (corrigido).** `remember_toolbar_pos` (`main.rs`) gravava a posição da janela atual, que era a do menu (1708,80). Ao fechar Configurações, a barra voltava em 1573,80 e `toolbar_pos` ficava [1708,80]. Correção: só grava quando a janela tem o tamanho da barra (`win::window_size`). Verificado na instância isolada com `toolbar_pos` zerado: após OK, a barra volta a 1549,24 e `toolbar_pos` continua `null`. Configurações salva `include_cursor` ao clicar OK (verificado no settings.json).

## Não verificado ou não executado

- Gravação: tamanho esperado de arquivo e duração esperada (parada pelo botão Parar já verificada).
- Diálogo de parada do gravador (referência `TStopMessageForm`).
- Ações dos ícones da régua e tela de configurações das ferramentas.
- Comparação visual de lupa, mira e conta-gotas (captura de tela não mostra GL/camadas).
- Captura de scanner (WIA/COM): não implementada.
- Itens listados em "Regressão de captura" como não executados.

## Pendências herdadas (ainda abertas)

- Gravador: saída AVI MJPEG + PCM em vez de WMV; editor de vídeo ausente.
- Auto-ocultar da barra e botões ampliados ausentes.
- Janela Configurações: abas Editor e Diversas ausentes.
- Editor: Enter na ferramenta de texto não confirma; Esc encerra a edição de texto.
- Editor: marca-texto mais fino e mais transparente que o da referência.
