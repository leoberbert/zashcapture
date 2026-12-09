<h1 align="center">📸 ZashCapture</h1>

<p align="center">
  <strong>Captura, anotação e gravação de tela para Windows e Linux (X11 e Wayland).</strong><br>
  Barra compacta, editor com anotações, lupa, conta-gotas, mira e régua, tudo em Rust com Macroquad.
</p>

<p align="center">
  <a href="https://github.com/leoberbert/zashcapture/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/leoberbert/zashcapture/ci.yml?style=for-the-badge&logo=githubactions&logoColor=white&label=CI" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licen%C3%A7a-MIT-green?style=for-the-badge" alt="Licença MIT"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-Macroquad-DEA584?style=flat-square&logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/Linux-X11%20%7C%20Wayland-FCC624?style=flat-square&logo=linux&logoColor=black" alt="Linux">
  <img src="https://img.shields.io/badge/Windows-10%2B-0078D4?style=flat-square&logo=windows&logoColor=white" alt="Windows">
</p>

<p align="center">
  <a href="#compilar-e-executar">🔨 Compilar</a> •
  <a href="#pendências">🧭 Pendências</a> •
  <a href="FEATURE_PARITY.md">📋 Paridade</a> •
  <a href="ROADMAP.md">🗺️ Roadmap</a> •
  <a href="CHANGELOG.md">📝 Changelog</a>
</p>

---

ZashCapture é um utilitário compacto de captura de tela para Windows e Linux (X11/XWayland), reconstruído de forma independente a partir de evidências funcionais do FastStone Capture 8.2. Nenhum arquivo visual, marca ou código do aplicativo de referência foi incorporado.

## Estado desta entrega

Funcionam de verdade: tela inteira e desktop virtual, janela ativa, seleção visual de janela/objeto, região retangular, região livre com transparência, tamanho fixo, repetição da última captura, borda, atraso e cursor. Os destinos editor, área de transferência, arquivo e impressão estão conectados; PNG/JPEG são selecionáveis na barra e o editor oferece desenho, formas, texto, numeração, pixelização, recorte, rotação, redimensionamento, expansão de tela, desfazer/refazer, abrir, salvar e copiar.

Captura rolável compõe a página inteira (clique no controle a rolar; Esc ou Espaço param). O gravador salva AVI MJPEG com áudio opcional. Consulte `FEATURE_PARITY.md` para as lacunas restantes.

## Baixar

Na [página de releases](https://github.com/leoberbert/zashcapture/releases/latest):

- **Linux:** `ZashCapture-<versão>-x86_64.AppImage`. `chmod +x` e execute. Usa as bibliotecas X11 e OpenGL do sistema (veja os requisitos abaixo).
- **Windows:** `ZashCapture-<versão>-windows-x64-portable.zip`. Extraia e abra `ZashCapture-portatil.cmd` para guardar as preferências na pasta `dados`, ao lado do programa, ou `ZashCapture.exe` para usar `%APPDATA%`.
- `SHA256SUMS.txt` com os checksums. O executável do Windows não é assinado.

Para o ícone aparecer no menu e no dock (incluindo Niri), guarde o AppImage em uma pasta permanente e execute `./ZashCapture-<versão>-x86_64.AppImage --install-desktop`. Isso instala o atalho e os ícones no diretório de dados do usuário, sem root. Depois, abra pelo menu do desktop. Se mover o AppImage, execute o comando novamente. A miniatura do arquivo `.AppImage` no gerenciador de arquivos depende do suporte dele a AppImages; não é o ícone do dock.

Sem FUSE disponível, use `./ZashCapture-<versão>-x86_64.AppImage --appimage-extract-and-run` (também antes de `--install-desktop`). O atalho instalado já usa esse modo e não requer montagem FUSE.

## Compilar e executar

1. Instale o Rust estável.
2. Execute `cargo build --release` nesta pasta.
3. Abra `target/release/zashcapture.exe` (Windows) ou `target/release/zashcapture` (Linux).

### Linux

Requer bibliotecas de execução de X11 e OpenGL (`libx11`, `libxi`, `libxcursor`, `libgl`/`libegl`); o app usa o backend X11 do Macroquad, portanto em sessões Wayland precisa de XWayland. Ferramentas externas opcionais:

- Área de transferência: `wl-clipboard` (Wayland) ou `xclip` (X11).
- Captura no Wayland (sem X11 não há captura silenciosa): serviço `org.gnome.Shell.Screenshot` (GNOME, niri), `grim` (wlroots), `spectacle` (KDE) ou `gnome-screenshot`. Em X11 a captura é direta.
- Impressão: CUPS (`lpstat`, `lp`). Áudio do gravador: `parecord` (PulseAudio/PipeWire). Abrir pastas: `xdg-open`. Som da captura: `canberra-gtk-play` ou `paplay`.
- Fontes do painel de texto: via `fc-match`; famílias do Windows ausentes ficam indisponíveis (Arial, Times New Roman e Courier New usam as fontes Liberation equivalentes).
- Ícone e atalho de menu: `packaging/zashcapture.desktop` e `packaging/icons/` (SVG e PNG de 16 a 512 px, em `hicolor`). Instalação manual: copie o `.desktop` para `~/.local/share/applications/` e a pasta `hicolor` para `~/.local/share/icons/`.
- Configurações em `$XDG_CONFIG_HOME/zashcapture/settings.json`.

No Niri, os dois botões de janela ocultam a barra e abrem o seletor do compositor: clique na janela desejada ou pressione `Esc` para cancelar. A seleção é da janela inteira, não de controles internos. Em sessões Wayland, clique em um submenu da barra para abri-lo e use **Voltar** ou `Esc` para retornar.

Janelas translúcidas capturadas pelo seletor saem com o fundo visível quando estão inteiras na tela. Para recortar uma área qualquer, abra o menu de saída da barra e escolha **Capturar como aparece na tela…**. Arraste sobre a janela para delimitar o recorte. O resultado inclui o fundo e qualquer conteúdo que esteja cobrindo a janela dentro do retângulo.

Lupa, conta-gotas, mira e régua funcionam em qualquer sessão (X11 ou Wayland, qualquer gerenciador de janelas): ao iniciar, congelam uma imagem da tela, abrem em tela cheia na janela principal e medem sobre essa imagem; `Esc` fecha. Não atuam sobre a área de trabalho ao vivo como no Windows.

O ícone de bandeja usa o protocolo StatusNotifierItem (KDE, barras como waybar e noctalia, GNOME com a extensão AppIndicator); o menu é desenhado pela própria barra do sistema. Sem um host desse protocolo não há ícone e “fechar para a bandeja” apenas minimiza.

Outras limitações no Linux (ver `FEATURE_PARITY.md`): gravador de tela e captura rolável exigem sessão X11; atalhos globais no Wayland só funcionam com uma janela X11 em foco. Fora do Niri, a seleção de janela/objeto por clique depende da lista de janelas X11.

Para validar sem interação, use `--self-test resultado.json`. Para gerar uma imagem automatizada da barra, use `--screenshot imagem.png`; para inspecionar visualmente as preferências, `--screenshot-settings imagem.png`.

## Uso

- Use os ícones da barra para escolher janela, objeto, retângulo, região livre, tela inteira ou tamanho fixo.
- Em seleções, solte o botão para concluir; `Esc` cancela.
- Se definir atraso, a barra mostra a contagem enquanto continua interativa; `Esc` cancela a captura agendada, mesmo com outro aplicativo em foco.
- Escolha o destino no botão de saída e ajuste tema, cursor, atraso, borda e formato nas configurações. Atalhos globais podem ser ativados e editados ali: selecione a ação pelos controles `−`/`+`, digite `Ctrl+Shift+F11` (por exemplo) e clique **Aplicar**. Para remover um atalho em conflito, apague o campo e clique **Aplicar**. Captura rolável e gravador não recebem atalho enquanto não funcionarem integralmente.
- No campo **Modelo** das configurações, use `$Y-$M-$D_$H$N$S` para data e hora locais ou `ScreenShot#####` para sequência `ScreenShot00001`, `ScreenShot00002` etc. Clique **Aplicar**; campo vazio conserva o esquema antigo de nomes. Não use separadores de diretório no modelo.
- No editor, passe o mouse sobre os botões para ver os atalhos.


## Pendências

Resumo do que ainda falta (detalhes em `FEATURE_PARITY.md`, `PENDENCIAS_PARIDADE.md` e `ROADMAP.md`):

**Linux**
- Lupa, conta-gotas, mira e régua só existem sobre imagem congelada; falta o modo ao vivo (janelas transparentes a cliques) para X11 real.
- Gravador de tela e captura rolável só em sessão X11; no Wayland faltam PipeWire e o portal de screencast.
- Atalhos globais no Wayland (portal GlobalShortcuts) e lista de janelas fora de X11/niri/Hyprland/sway.
- Janela ativa em GNOME e KDE (sem IPC implementado); no niri a captura também vai para a área de transferência.
- HiDPI, vários monitores e X11 puro sem teste; Hyprland e sway sem teste.
- Distribuição: `.deb`/AUR, ícone embutido no `.exe` do Windows e assinatura do executável.

**Windows**
- Builds e testes executados no Windows pelo CI; interação visual no Windows ainda exige validação manual.

**Paridade com a referência**
- Janelas de configuração das ferramentas de tela, editor de vídeo, escaneamento (WIA), auto-ocultar da barra, testes em 150%/200% de DPI e com vários monitores.
