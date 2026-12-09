# Matriz de equivalência funcional

Referência analisada: FastStone Capture 8.2, SHA-256 `2577fe997977d723fbe4a3d28dba48152d42a579b26e9b5a2522739125397431`.

| Funcionalidade | Referência | Meu aplicativo | Prioridade | Complexidade | Dependências / risco | Critério de aceitação | Status |
|---|---|---|---|---|---|---|---|
| Barra flutuante compacta | Disponível | Disponível, identidade própria | Alta | Média | Escala de DPI | Ações legíveis, dicas e estado atual visíveis | Concluído |
| Capturar tela inteira | Disponível | Disponível | Alta | Baixa | GDI / múltiplos monitores | PNG contém todos os pixels do desktop virtual | Concluído |
| Capturar janela ativa | Disponível | Disponível | Alta | Média | Ordem Z, janelas protegidas | PNG corresponde à janela visível anterior | Concluído |
| Capturar janela/objeto | Disponível | Disponível | Alta | Alta | Hierarquia Win32 | Realce sob o cursor e seleção de controles filhos | Concluído |
| Região retangular | Disponível | Disponível | Alta | Média | Conversão DPI/coordenadas | Arrastar gera recorte nas dimensões selecionadas | Concluído |
| Região livre | Disponível | Disponível | Média | Alta | Máscara poligonal | Área externa transparente | Concluído |
| Tela rolável | Disponível | Somente área visível, com aviso | Alta | Muito alta | Automação de rolagem, composição | Página inteira sem emendas; Esc/Espaço interrompem | Parcial documentado |
| Região de tamanho fixo | Disponível | Disponível | Média | Média | Preferências | Dimensões persistidas e captura centrada no cursor | Concluído |
| Gravador de tela | Disponível | Ausente | Alta | Muito alta | Áudio, codec, temporização | AVI reproduzível com parâmetros verificados | Não verificado |
| Destino: editor | Disponível | Disponível | Alta | Alta | Editor interno | Captura abre sem perder pixels | Concluído |
| Destino: área de transferência | Disponível | Disponível | Alta | Média | Clipboard Win32 | CF_DIB disponível em outro processo | Concluído |
| Destino: arquivo automático | Disponível; modelo com `#` e `$Y/$M/$D/$H/$N/$S` (`Settings.htm`) | Modelo editável, data local e números sequenciais com criação atômica; padrão antigo preservado | Alta | Média | Colisões entre processos, nomes reservados, preferências existentes | Dois arquivos simultâneos preservam anterior; modelo `ScreenShot#####` gera `00001`, `00002` | Parcial: política de reinício da sequência da referência não verificada |
| Formatos de imagem | BMP/GIF/JPEG/PCX/PNG/TGA/TIFF e outros observados | PNG/JPEG na barra; BMP/GIF/TIFF/PDF pelo editor | Média | Alta | Codificadores e opções | Arquivos abrem e respeitam qualidade | Parcial |
| Conversão PDF | Disponível | PDF de uma página | Baixa | Alta | Gerador PDF | PDF válido com a imagem | Parcial |
| Atalhos configuráveis | Sete capturas com atalhos padrão documentados em `CapturePanel.htm`; slots 1–6 e 10 coerentes com `fsc.db` | Sete ações funcionais editáveis, registro global Win32, aviso de conflito; rolável não registrado enquanto parcial | Alta | Média | Conflitos globais/ShareX; configuração antiga do usuário | Configurar, remover, persistir, disparar fora da janela e comparar ação real sem conflito | Parcial; disparos da referência incompletos |
| Configurações persistentes | Disponível | Destino, formato, tema, cursor, atraso, borda, atalhos e pastas em JSON; “+ copiar” persistente | Média | Média | Falha de escrita, gravação ociosa, opções ausentes | Alternar e reiniciar preserva escolha; painel ocioso não altera arquivo | Parcial: opções da referência ausentes |
| Atraso antes de capturar | Configurável em segundos (`Settings.htm`) | Agendado sem bloquear barra; contagem e cancelamento por Esc | Média | Baixa | Foco externo e momento da captura | Barra responde durante espera; Esc impede arquivo; captura ocorre após o prazo | Parcial: reação da referência a Esc não verificada |
| Temas claro/escuro | Preferências visuais próprias | Ambos aplicados à barra e ao painel | Média | Baixa | Contraste de ícones, preferências antigas | Alternar tema altera barra, texto e controles sem perda de legibilidade | Concluído no ZashCapture; estilo da referência não replicado |
| Ferramentas auxiliares | Régua, lupa, conta-gotas observados | Ausente | Baixa | Média | Sobreposição | Cada ferramenta funciona sobre o desktop | Pendente |

## Evidência principal

- `ev_4f3f790fac7dd82e51d2408e6449a9b9a445c0219a72ed7092c01fa10b817a12`: formato e tecnologia do executável.
- `ev_97e2a8502c2ae67071d87c20be62e5c9307d73466a3ca3b84f2f19414dea7a01`: 14.828 funções, 35.641 strings e 630 imports.
- `ev_58e5498364807276cf91b392b446f4142cecd52f14f529ff06215109a398293d`: despachante de modos de captura.
- `ev_a374ba6f9e612ae3ac7871aa6a6d90fbbcdd3a852ceccfe13de1146ae7412760`: captura de janela por `BitBlt`/`SRCCOPY`.
- `ev_4875f63d3161447602b7aba3f1facae61d576f980ca02cbce8eca4d30003cd3f`: registro parametrizado de hotkeys.
- `ev_eb2baceff0e9dc3d9169d59a6d554128eb154f8565fdb1030d786c7cc740f5ba`: formatos, destinos, PDF e clipboard presentes nos recursos.

## Regressão de atalhos — evidência e limites

- `FSCapture82/fsc.db` é um formulário binário Delphi `TProgramSettings` com 14 pares `HotkeyCtrlN`/`HotkeyCodeN`; slots 1–6 e 10 contêm `PrintScreen` com modificadores 4, 1, 2, 6, 0, 3 e 7, respectivamente. Cruzamento com o manual `CapturePanel.htm` associa-os a janela/objeto, janela ativa, retângulo, região livre, tela inteira, janela rolável e região fixa. São valores desta instalação; não distribuir o arquivo (contém dados de registro).
- O ZashCapture registra apenas ações implementadas; captura rolável e gravador não recebem atalhos. O editor visual aceita combinações `Ctrl`/`Alt`/`Shift` + tecla reconhecida e rejeita duplicações entre ações implementadas.
- Regressão dinâmica (sessão Windows): sem a referência aberta, `RegisterHotKey` para `PrintScreen` com modificadores 0, 1, 2, 4 e 6 falhou; 3 e 7 estavam livres. Com o FastStone aberto, 3 e 7 também falharam, consistente com o registro dos slots 6 e 10 do formulário. Um disparo `Shift+PrintScreen` abriu a sobreposição do ShareX, não a referência: essa combinação está ocupada por outro aplicativo nesta sessão. Disparo `Ctrl+Alt+Shift+PrintScreen` não permitiu identificar inequivocamente a ação da referência pela janela ativa; comportamento de captura segue não verificado.
- ZashCapture foi iniciado com `ZASHCAPTURE_HOME` temporário, destino `File` e `Ctrl+Alt+Shift+F12` para tela inteira. Após a janela aparecer, uma segunda tentativa de registro da combinação falhou (`registered_by_app=True`); o disparo por teclado gerou **um PNG** no diretório isolado. A primeira tentativa de teste, a 900 ms da inicialização, encontrou janela ainda sem título e nenhum PNG; era uma corrida do teste, não prova de falha da captura. Isso valida um atalho fora de foco no ZashCapture, não todas as ações nem a correspondência de slots.
- Diferença confirmada no ambiente: combinações `PrintScreen` competem com ShareX e outras reservas. O ZashCapture notifica falhas de registro, permite reatribuir ou remover atalhos; desativá-los descarta eventos pendentes. O manual `Settings.htm` confirma que atalhos são globais e conflitos exigem reatribuição ou remoção.
- O manual `CapturePanel.htm` documenta os sete padrões: `Alt+PrtSc` janela ativa, `Shift+PrtSc` janela/objeto, `Ctrl+PrtSc` retângulo, `Ctrl+Shift+PrtSc` região livre, `PrtSc` tela inteira, `Ctrl+Alt+PrtSc` rolável e `Ctrl+Shift+Alt+PrtSc` região fixa. Corrigido o padrão de região fixa do ZashCapture, antes `Shift+Alt+PrtSc`. Gravador e repetição não têm padrão comprovado; novas configurações não reservam teclas para eles. Preferências existentes não são sobrescritas silenciosamente.
- Regressão ZashCapture após correção: perfil temporário com `fixed_w=160`, `fixed_h=120`, destino arquivo e atalhos padrão; `Ctrl+Shift+Alt+PrintScreen` ficou registrado globalmente e gerou **um PNG 160×120** fora de foco. Isso valida a região fixa nesse cenário, não elimina as limitações de conflito nem prova equivalência de todos os modos.
- O painel de preferências passa a manter um indicador vermelho para a ação selecionada quando `RegisterHotKey` falha, além do aviso temporário; a indicação some ao desativar os atalhos ou resolver o conflito. Teste de regressão fixa explicitamente os sete padrões do manual para evitar alteração acidental.

## Regressão de salvamento automático

- Manual da referência `Settings.htm` descreve `#` como dígito sequencial e `$Y/$M/$D/$H/$N/$S` como ano, mês, dia, hora, minuto e segundo. O painel ZashCapture agora permite configurar esse modelo; vazio mantém a nomenclatura anterior de prefixo e carimbo temporal. Nomes com separadores de caminho, tokens inválidos e dispositivos reservados são rejeitados. A política de reinício da sequência da referência não foi observada dinamicamente.
- O salvamento direto e o arquivo temporário de impressão agora usam `create_new` no ato da escrita; a pré-verificação de nome sozinha não impedia sobrescrita quando duas instâncias escolhiam o mesmo caminho. Teste concorrente exige dois arquivos distintos e preservação de um arquivo preexistente.
- Regressão real: clicar **Settings → Modelo → Aplicar** persistiu `Photo###`; dois disparos globais com modelo `ScreenShot#####` produziram `ScreenShot00001.png` e `ScreenShot00002.png`, ambos 1920×1080. Outro disparo com `$Y-$M-$D_$H$N$S` produziu `2026-12-01_000312.png`. Testes isolados também cobrem exemplos do manual, nomes inválidos e preservação de arquivo existente.

## Regressão de preferências

- Perfil isolado com `also_clipboard=true`: 120 quadros com preferências abertas não alteraram tamanho nem hora de modificação de `settings.json`.
- Outro perfil isolado: clique real na barra em **Output** → **+ copiar** gravou `also_clipboard=true` no JSON. O teste iniciou com `false`; não foi apenas uma inspeção do controle visual.

## Regressão de atraso

- Manual `Settings.htm` confirma atraso em segundos para preparar janela ou menu; não descreve cancelamento por Esc. Não atribuir esse comportamento à referência sem execução.
- Com perfil isolado e atraso de três segundos, a barra ampliou o painel de configurações para 760 px durante a espera; Esc impediu o arquivo (0 PNG após quatro segundos); um segundo disparo sem cancelamento criou `Delay001.png`. Uma execução separada confirmou foco em outra janela (`external_focus=true`) e nenhum PNG após Esc.
- A contagem apareceu na barra (`ZashCapture · 4s (Esc)`); nessa sessão, aviso independente de conflito de atalhos ocupou temporariamente a faixa de botões, limitação de feedback ainda aberta.


## Sessão de paridade 2026-12-01 (comparação lado a lado, ZashCapture × FastStone 8.2)

Método: os dois executáveis foram abertos na mesma máquina; menus, janela Configurações (9 abas), editor (10 menus), gravador, lupa, conta-gotas, mira e régua da referência foram fotografados em `out/ref-*.png` e reproduzidos. Scripts reais em `tests/` (AutoHotkey v2 + PowerShell): `tests/parity/scroll.sh`, `tests/parity/capture_modes.sh`, `tests/parity/lib.sh`.

Prioridade do usuário (núcleo): capturar tela, **captura rolável**, **editar após capturar** (setas, realce, retângulo, texto, numeração), salvar.

| Núcleo | Resultado real |
|---|---|
| Captura rolável | Notepad com 400 linhas: ZashCapture gerou 1428×7234 sem emendas visíveis (referência parou em 3697 px no mesmo teste com Esc manual). Barra de rolagem e cursor piscando são ignorados na costura; 20 testes unitários da costura. |
| Abrir no editor após captura | Imagem rolável abre em aba com zoom ajustado; menus, barra de ferramentas e abas no layout do FastStone. |
| Anotações | Seta, linha, retângulo, elipse, marca-texto, texto, numeração, pixelização: desenhados com o mouse real; PNG salvo contém os pixels vermelhos (1615 amostrados). |
| Salvar | Diálogo Salvar como → PNG 1428×7234. |

Diferenças da referência descobertas e corrigidas nesta sessão: atalhos padrão reais (`Shift+PrtSc` = janela ativa, `Alt+PrtSc` = janela/objeto; o manual os troca), modelo de nome padrão `$Y-$M-$D_$H$N$S`, região fixa agora mostra o retângulo e captura no clique (F2/Shift+setas mudam o tamanho), tamanho fixo padrão 400×300, botões de minimizar/fechar/arrastar da barra (antes inertes), controle de acessibilidade que engolia cliques na área da barra antiga, menus nativos Output/Settings, destinos arquivo, área de transferência e impressora, bandeja do sistema, Configurações com 6 abas, atraso 0–10 s, lupa durante seleção.

Ainda não equivalente: gravador gera AVI MJPEG (+ áudio PCM), não WMV, e não tem o editor de vídeo; escaneamento de imagens (WIA) ausente; auto-ocultar da barra e botões ampliados ausentes; abas Editor e Diversas da janela Configurações ausentes (a lupa/mira/régua/conta-gotas usam padrões da referência mas ainda sem tela de configuração); comparação pixel-a-pixel automática de todos os modos (`capture_modes.sh`) não concluída.

### Linux (X11/XWayland)
`win_linux.rs` implementa a fronteira de `win.rs`. Estado verificado em niri com XWayland (`xwayland-satellite`): barra renderizada e flutuante com o tamanho certo, sobreposição em tela cheia e retorno, captura de tela inteira (≈0,4 s) e recorte, área de transferência de texto, fontes por fontconfig, testes unitários e autoteste.

| Recurso no Linux | Status |
|---|---|
| Captura de tela inteira/região/livre, destinos editor, área de transferência, arquivo, impressora (CUPS) | Implementado; área de transferência de imagem, impressão e captura X11 direta ainda sem teste manual |
| Captura de janela pelo botão “Janela ativa” | No Niri, oculta a barra e permite clicar na janela de origem; fora do Niri, mantém a captura da janela ativa |
| Captura de janela/objeto | No Niri, usa o mesmo seletor visual de janela inteira. Nas demais sessões Linux, seleciona apenas janelas listadas por X11/EWMH; sem seleção de controles filhos |
| Atalhos globais | XGrabKey; no Wayland só com janela X11 em foco (portal GlobalShortcuts não implementado) |
| Gravador, captura rolável | Só sessão X11 (sem teste em X11 real); no Wayland recusam com mensagem (exigiria PipeWire/portal) |
| Lupa, conta-gotas, mira, régua | Sobre imagem congelada da tela, em tela cheia (funciona em X11, Wayland e qualquer gerenciador); não são sobreposições vivas e transparentes a cliques como no Windows; estilos, atalhos da mira, grips e botões da régua, diálogo do conta-gotas e opções da lupa implementados; sem tela de configuração |
| Bandeja | StatusNotifierItem (`ksni`) com menu nativo do host; verificado com o host do noctalia (Activate, menu, Configurações, Sair por D-Bus); sem host o ícone não existe e “fechar para a bandeja” minimiza |
| Posição de janelas | Compositores que posicionam janelas (niri, sway) ignoram a posição pedida |
| Submenus da barra | Em Wayland, abrem na mesma coluna com “Voltar”, sem área vazia lateral; em X11, continuam em cascata |
| DPI/escala, múltiplos monitores | Não verificado |
| Experiência das janelas | Controles com estados e foco visíveis, configurações em painel central, editor adaptável à largura e ferramentas congeladas com instruções e retorno explícito à barra; manter acessibilidade por teclado completa e escala de DPI como pendências |

Perda de cores/texto preto: corrigida invalidação do cache de texturas OpenGL no Miniquad 0.4.11 local. `examples/render_regression.rs` verifica pixels RGB após substituir uma textura ligada e compara menus/imagem antes, durante e depois de crescimento do atlas; o CI Linux executa o teste sob Xvfb.

### Ferramentas de tela e gravador: segunda rodada (2026-12-01)
Diferenças com verificação executada, e as que ficaram sem verificação visual, estão em `PENDENCIAS_PARIDADE.md`.
