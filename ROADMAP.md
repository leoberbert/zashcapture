# Roadmap

## 1. Análise e requisitos

- [x] Confirmar identidade, formato e arquitetura do alvo.
- [x] Inventariar a barra principal e seus controles.
- [x] Localizar captura GDI, despacho de modos e registro de atalhos.
- [ ] Registrar telas de configurações, gravador e menus abertos.

## 2. Arquitetura

- [x] Isolar interface, captura, seleção e persistência.
- [x] Limitar e revisar a fronteira `unsafe` Win32.
- [x] Separar imagem, Win32, interface, editor, configurações e AVI em módulos.

## 3. Infraestrutura básica

- [x] Criar projeto Rust/macroquad diretamente em `app`.
- [x] Implementar saída PNG, diagnóstico e automação de screenshot.
- [x] Adicionar persistência JSON de preferências com validação.

## 4. Funcionalidades essenciais

- [x] Tela inteira.
- [x] Janela anterior visível.
- [x] Seleção retangular.
- [x] Clipboard e editor de captura.
- [ ] Atalhos globais configuráveis: registro, editor, remoção e aviso conectados; sete padrões identificados no manual e região fixa alinhada. Falta regressão de disparos das ações da referência sem conflitos com ShareX.

## 5. Funcionalidades avançadas

- [x] Captura de controles e região livre mascarada.
- [ ] Captura rolável baseada em evidência adicional.
- [ ] Gravador AVI com parâmetros verificados.
- [x] Exportações PNG/JPEG/BMP/GIF/TIFF e PDF de uma página.

## 6. Refinamento de experiência

- [x] Barra compacta e feedback de ação.
- [x] Ícones procedurais próprios.
- [x] Temas claro e escuro.
- [ ] Escalonamento por monitor e acessibilidade via UI Automation.

## 7. Testes e validação

- [x] Autoteste do ciclo captura–salvamento–interface.
- [x] Testes automatizados de recorte, máscara, composição, codecs, PDF e AVI.
- [ ] Testes funcionais com múltiplos monitores físicos.
- [ ] Testes funcionais em 100%, 150% e 200% de DPI.

## 8. Desempenho

- [ ] Medir tempo de captura 1080p/4K e pico de memória.
- [ ] Reutilizar buffers apenas se as medições justificarem.

## 9. Documentação

- [x] Documentar diagnóstico, arquitetura, paridade e lacunas.
- [x] Manual textual do fluxo principal e matriz de paridade atualizados.

## 11. Linux (pendências)

- [x] Camada de plataforma X11, captura Wayland (niri/GNOME/wlroots/KDE), clipboard, impressão, fontes e autostart.
- [x] Lupa, conta-gotas, mira e régua sobre imagem congelada; bandeja StatusNotifierItem; janela ativa por IPC (niri, Hyprland, sway).
- [x] Ícone do aplicativo (`packaging/icons`) e CI.
- [x] Selecionar por clique a janela de origem no Niri, ocultar a barra antes da seleção e abrir submenus da barra em uma coluna no Wayland.
- [ ] Modo ao vivo das ferramentas de tela em X11.
- [ ] PipeWire e portal de screencast (gravador e captura rolável no Wayland); portal GlobalShortcuts.
- [ ] Janela ativa em GNOME e KDE; teste em Hyprland, sway, X11 puro, HiDPI e vários monitores.
- [x] Corrigir a perda de cores/texto preto na substituição de texturas OpenGL; regressão de pixels em `examples/render_regression.rs`.
- [x] AppImage (Linux) e zip portátil (Windows) por workflow de release manual (`.github/workflows/release.yml`).
- [ ] `.deb`, AUR, ícone embutido no `.exe` e assinatura do executável do Windows.

## 10. Distribuição

- [x] Compilar e executar no Linux (X11/XWayland); `packaging/zashcapture.desktop`. Faltam AppImage/.deb e ícone próprio.
- [ ] Gerar binário release assinado.
- [ ] Criar instalador por usuário e desinstalação limpa.

