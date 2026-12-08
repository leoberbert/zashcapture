# Créditos e proveniência

Nenhum arquivo do aplicativo original foi incorporado nesta compilação. A interface é desenhada com formas procedurais próprias; portanto, a frase obrigatória no início do README é um aviso de distribuição, não uma indicação de assets copiados.

- macroquad/miniquad — interface e renderização, licença MIT/Apache-2.0.
- `vendor/miniquad` — fontes do crate Miniquad 0.4.11, com licenças MIT e Apache-2.0 preservadas. Única alteração local: invalidar os bindings de textura antes de `glDeleteTextures` em `src/graphics/gl.rs`; patch selecionado em `[patch.crates-io]`.
- image — codificação e decodificação de imagens, licença MIT/Apache-2.0.
- serde / serde_json — relatório de autoteste, licença MIT/Apache-2.0.
- windows-sys — bindings oficiais da família Rust for Windows, licença MIT/Apache-2.0.

