# VMS Lite

Monitor de câmeras IP leve e rápido, escrito em Rust com [egui](https://github.com/emilk/egui).

![Ao vivo](shots/live.png)

## Recursos

- Mosaico ao vivo com vários layouts (1, 2 lado a lado, 2 empilhadas, 1 larga + 2/4, 4, 6, 8, 9, 16)
- **Visualizações salvas** (abas "Visualização 1", "Visualização 2"… cada uma com seu layout e câmeras — `Ctrl+1…9`)
- **Zoom digital** por tela: roda do mouse amplia no cursor, arrastar move, clique do meio / `0` redefine, minimapa da região ampliada
- Lista de câmeras ocultável (`F2`)
- Arraste câmeras da lista para o mosaico, ou uma tela sobre outra para trocar posições
- Fluxo principal/secundário automático (HD em tela única, com zoom ou poucas telas)
- Gravação manual e por movimento (segmentos `.mkv` via ffmpeg), fotos (PNG)
- Detecção de movimento, ronda automática, controle PTZ ONVIF, busca ONVIF na rede
- Reprodução das gravações com linha do tempo
- Tema claro/escuro, tela cheia (`F11`)

## Requisitos

- [Rust](https://rustup.rs/) (edição 2021)
- [ffmpeg](https://ffmpeg.org/) no `PATH` (ou caminho configurado em *Configurações*) para RTSP, gravação e reprodução

## Compilar e executar

```sh
cargo run --release
```

O executável fica em `target/release/vms-lite.exe`.

## Licença

Distribuído sob a [Licença Apache 2.0](LICENSE).
