# Contribuindo

Mantenha o projeto compilável e não marque recursos como concluídos sem um teste funcional. Preserve a separação entre observação do aplicativo de referência, inferência e escolha própria. Não copie código, marcas ou recursos visuais do produto de referência. Antes de enviar mudanças, execute `cargo fmt`, `cargo test`, `cargo build --release`, `--self-test` e `--screenshot`.

Novas operações Win32 devem ficar em funções pequenas, validar dimensões/handles e liberar recursos em todos os caminhos. Atualize `FEATURE_PARITY.md`, `ROADMAP.md` e `CHANGELOG.md` junto com mudanças funcionais.

