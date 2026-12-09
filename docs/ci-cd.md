# CI e CD

## CI (`.github/workflows/ci.yml`)

A cada push na `main` e em pull requests:

| Job | O que faz |
|---|---|
| `linux` | `cargo fmt --check`, build release, testes e regressão gráfica com igualdade de pixels sob Xvfb |
| `windows` | build release e testes no Windows |
| `appimage` | build release, monta o AppImage, instala ícone/atalho em diretório temporário e roda o `--self-test` do pacote |

## Release (`.github/workflows/release.yml`)

Manual: **Actions → Release → Run workflow**, informando a tag (ex.: `v0.2.0`) e, se quiser, marcando como pré-lançamento.

1. `validate`: a tag deve ser `vX.Y.Z` e igual à `version` do `Cargo.toml`; a tag não pode existir.
2. `linux`: testes, regressão gráfica, build e `ZashCapture-<versão>-x86_64.AppImage`, com verificação da integração do desktop e autoteste do pacote (Ubuntu 22.04).
3. `windows`: build `x86_64-pc-windows-msvc` e `ZashCapture-<versão>-windows-x64-portable.zip` com `ZashCapture.exe`, `ZashCapture-portatil.cmd` (preferências na pasta `dados`), `LICENSE`, `README.md` e `CREDITS.md`.
4. `publish`: confere os checksums, cria a tag e a GitHub Release com os dois arquivos e o `SHA256SUMS.txt`, com notas geradas dos commits. Só publica depois que ambos os pacotes passaram.

Para lançar: suba a `version` no `Cargo.toml`, faça o commit na `main`, espere o CI e rode o workflow.

## Limites conhecidos

- O AppImage não embute X11 nem OpenGL: usa as bibliotecas do sistema (o Macroquad as carrega em tempo de execução).
- O executável do Windows não é assinado e ainda não tem ícone embutido.
- Só x86_64; sem aarch64.
- Releases v0.2.0, v0.2.1 e v0.2.2 publicadas pelo workflow. O CI separado encontrou falha no fixture gráfico; a validação gráfica também integra o workflow de release.
