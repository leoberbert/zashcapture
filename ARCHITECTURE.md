# Arquitetura

## Estado observado

Executável Rust para Windows e Linux com interface imediata Macroquad (`src/main.rs`, `src/ui.rs`). `main.rs` coordena barra, seleção, destinos e editor. `win.rs` concentra chamadas Win32 para captura GDI, janelas, clipboard, impressão e diálogos; `img.rs` implementa imagem e codificação; `editor.rs` contém ferramentas e histórico; `settings.rs` carrega/salva preferências JSON; `avi.rs` contém funções de AVI, mas não há gravador conectado à interface.

## Fluxo

`Action` → captura GDI ou sobreposição de seleção → `Shot` RGBA → destino (editor, clipboard, arquivo ou impressão). A configuração é carregada na inicialização; preferências da barra só são gravadas quando há alteração, evitando escrita JSON a cada quadro. Os modos `--self-test`, `--screenshot` e `--screenshot-settings` permitem validação automatizada, mas não substituem testes interativos nem comparação com a referência.

## Decisões e limites

- Manter módulos existentes e concentrar chamadas Win32 inseguras em `win.rs`; conferir liberação de handles e erros em cada fluxo novo.
- Manter Rust/Macroquad e os codificadores existentes; não trocar toolkit sem motivação medida e aprovação.
- Ícones desenhados pelo aplicativo, sem distribuir recursos ou código da referência.
- Windows e Linux são alvos. `main.rs` escolhe a camada de plataforma com `cfg`: `win.rs` (Win32) ou `win_linux.rs` (X11 via `x11rb`, mais ferramentas de linha de comando para clipboard, impressão e captura no Wayland), ambos com as mesmas assinaturas `win::*`. Lupa, conta-gotas, mira e régua são janelas Win32 próprias no Windows (`tools.rs`); fora dele cada módulo tem um submódulo `snap` que roda a ferramenta dentro da janela principal sobre uma imagem congelada da tela (`Screen::Tool`, `snap_tools.rs`), pois Wayland e a maioria dos gerenciadores não permitem janelas por cima, transparentes a cliques, nem ler o ponteiro global. A bandeja do Linux é um StatusNotifierItem (`ksni`). O backend X11 do Macroquad é fixo (`LinuxBackend::X11Only`), a janela própria é achada por `WM_CLASS` `zashcapture`.
- Captura contínua (gravador, captura rolável) exige X11 (`win::continuous_capture`); no Wayland cada captura é uma imagem inteira pedida ao compositor.
- Captura rolável não compõe páginas; o gravador não está conectado; atalhos globais são registrados via Win32 e têm editor visual para ações implementadas; automação de acessibilidade não está validada.
- O atraso é agendado no loop de quadros sem bloquear a interface; Esc cancela antes do disparo. A codificação/salvamento ainda ocorre na thread da interface e pode congelar com imagens grandes; medir antes de alterar.

