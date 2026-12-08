# Publicar no winget

O winget só aceita um instalador já publicado numa URL pública:

1. Crie uma release `v1.3.0` no GitHub e anexe `VMSLite-1.3.0-setup.exe` (artefato do CI).
2. Calcule o hash: `winget hash VMSLite-1.3.0-setup.exe` e coloque em `VMSLite.yaml`.
3. Valide: `winget validate packaging\winget\VMSLite.yaml`.
4. Envie para o `microsoft/winget-pkgs`, por exemplo com `wingetcreate submit`.
