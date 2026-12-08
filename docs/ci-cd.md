# CI e CD

## CI (`.github/workflows/ci.yml`)

A cada push na `main` e em pull requests:

| Job | O que faz |
|---|---|
| `linux` | `cargo fmt --check`, build release e testes no Ubuntu |
| `windows` | build release e testes no Windows |
| `appimage` | build release, monta o AppImage com `packaging/build-appimage.sh` e roda o `--self-test` dele |

## Release (`.github/workflows/release.yml`)

Manual: **Actions → Release → Run workflow**, informando a tag (ex.: `v0.2.0`) e, se quiser, marcando como pré-lançamento.

1. `validate`: a tag deve ser `vX.Y.Z` e igual à `version` do `Cargo.toml`; a tag não pode existir.
2. `linux`: testes, build e `ZashCapture-<versão>-x86_64.AppImage` (Ubuntu 22.04, para a glibc mais antiga).
3. `windows`: build `x86_64-pc-windows-msvc` e `ZashCapture-<versão>-windows-x64-portable.zip` com `ZashCapture.exe`, `ZashCapture-portatil.cmd` (preferências na pasta `dados`), `LICENSE`, `README.md` e `CREDITS.md`.
4. `publish`: cria a tag e a GitHub Release com os dois arquivos e o `SHA256SUMS.txt`, com notas geradas dos commits.

Para lançar: suba a `version` no `Cargo.toml`, faça o commit na `main`, espere o CI e rode o workflow.

## Limites conhecidos

- O AppImage não embute X11 nem OpenGL: usa as bibliotecas do sistema (o Macroquad as carrega em tempo de execução).
- O executável do Windows não é assinado e ainda não tem ícone embutido.
- Só x86_64; sem aarch64.
- Os workflows ainda não rodaram no GitHub Actions: só o script do AppImage foi exercitado localmente.
