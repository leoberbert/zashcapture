This build contains the original game's own files, for the private use of the person who owns the game, on their own computer. It must not be shared or published.

# ZashCapture

ZashCapture é um utilitário compacto de captura de tela para Windows, reconstruído de forma independente a partir de evidências funcionais do FastStone Capture 8.2. Nenhum arquivo visual, marca ou código do aplicativo de referência foi incorporado.

## Estado desta entrega

Funcionam de verdade: tela inteira e desktop virtual, janela ativa, seleção visual de janela/objeto, região retangular, região livre com transparência, tamanho fixo, repetição da última captura, borda, atraso e cursor. Os destinos editor, área de transferência, arquivo e impressão estão conectados; PNG/JPEG são selecionáveis na barra e o editor oferece desenho, formas, texto, numeração, pixelização, recorte, rotação, redimensionamento, expansão de tela, desfazer/refazer, abrir, salvar e copiar.

Captura rolável compõe a página inteira (clique no controle a rolar; Esc ou Espaço param). O gravador salva AVI MJPEG com áudio opcional. Consulte `FEATURE_PARITY.md` para as lacunas restantes.

## Compilar e executar

1. Instale o Rust estável.
2. Execute `cargo build --release` nesta pasta.
3. Abra `target/release/zashcapture.exe`.

Para validar sem interação, use `--self-test resultado.json`. Para gerar uma imagem automatizada da barra, use `--screenshot imagem.png`; para inspecionar visualmente as preferências, `--screenshot-settings imagem.png`.

## Uso

- Use os ícones da barra para escolher janela, objeto, retângulo, região livre, tela inteira ou tamanho fixo.
- Em seleções, solte o botão para concluir; `Esc` cancela.
- Se definir atraso, a barra mostra a contagem enquanto continua interativa; `Esc` cancela a captura agendada, mesmo com outro aplicativo em foco.
- Escolha o destino no botão de saída e ajuste tema, cursor, atraso, borda e formato nas configurações. Atalhos globais podem ser ativados e editados ali: selecione a ação pelos controles `−`/`+`, digite `Ctrl+Shift+F11` (por exemplo) e clique **Aplicar**. Para remover um atalho em conflito, apague o campo e clique **Aplicar**. Captura rolável e gravador não recebem atalho enquanto não funcionarem integralmente.
- No campo **Modelo** das configurações, use `$Y-$M-$D_$H$N$S` para data e hora locais ou `ScreenShot#####` para sequência `ScreenShot00001`, `ScreenShot00002` etc. Clique **Aplicar**; campo vazio conserva o esquema antigo de nomes. Não use separadores de diretório no modelo.
- No editor, passe o mouse sobre os botões para ver os atalhos.

