# VMS Lite

Monitor de câmeras IP leve e rápido, escrito em Rust com [egui](https://github.com/emilk/egui).

![Ao vivo](shots/live.png)

> Veja também: [APRESENTACAO.md](APRESENTACAO.md) (visão geral do projeto) · [ROADMAP.md](ROADMAP.md) (próximos passos)

## Recursos

- Mosaico ao vivo com vários layouts (1, 2 lado a lado, 2 empilhadas, 1 larga + 2/4, 4, 6, 8, 9, 16)
- **Melhor resolução sempre**: as câmeras abrem no fluxo principal, na resolução nativa (2K, 4K…). Dá para limitar em *Configurações* se o PC sofrer com muitas câmeras
- **Som do ambiente**: ouça o microfone da câmera ao vivo (ícone 🔊 na tela, botão *Som* ou tecla `M`), com volume e medidor de nível. Liga sozinho ao ampliar uma câmera
- **Som nas gravações** (na velocidade 1×)
- **Visualizações salvas** (abas "Visualização 1", "Visualização 2"… cada uma com seu layout e câmeras — `Ctrl+1…9`)
- **Zoom digital** por tela: roda do mouse amplia no cursor, arrastar move, clique do meio / `0` redefine, minimapa da região ampliada
- Lista de câmeras ocultável (`F2`)
- Arraste câmeras da lista para o mosaico, ou uma tela sobre outra para trocar posições
- Gravação manual e por movimento (segmentos `.mkv` via ffmpeg, com áudio), fotos (PNG na resolução real)
- Detecção de movimento, ronda automática, controle PTZ ONVIF, busca ONVIF na rede
- Reprodução das gravações com linha do tempo
- Tema claro/escuro, tela cheia (`F11`)

## Atalhos

| Tecla | Ação |
|---|---|
| `M` | Liga/desliga o som da câmera selecionada |
| `F2` | Mostra/oculta a lista de câmeras |
| `F11` / `Esc` | Tela cheia / sair |
| `Ctrl+1…9` | Troca de visualização |
| `+` / `-` / `0` | Zoom digital na tela selecionada |
| Duplo clique | Amplia / volta ao mosaico |

## Requisitos

- [Rust](https://rustup.rs/) (edição 2021)
- [ffmpeg](https://ffmpeg.org/) no `PATH` (ou caminho configurado em *Configurações*) para RTSP, som, gravação e reprodução

## Compilar e executar

```sh
cargo run --release
```

O executável fica em `target/release/vms-lite.exe`.

Testes: `cargo test --release`.

## Som: como funciona

O som de cada câmera é decodificado por um processo ffmpeg separado, que pede à câmera **só a trilha de áudio** (`-allowed_media_types audio`), então quase não consome rede. O PCM é tocado pela saída de som padrão do Windows (via [cpal](https://github.com/RustAudio/cpal)) com ~150 ms de buffer. Só uma câmera toca por vez. Se o fluxo secundário não tiver som, o app tenta o principal; se nenhum tiver, aparece "sem áudio" — nesse caso ative o áudio/microfone no app da câmera (no iCSee: *Configurações → Áudio*).

## Novidades da 1.1

- Som ao vivo e nas gravações
- Resolução nativa no fluxo principal (antes era reduzida para 720p/1080p) e opção "Sempre abrir na melhor resolução" (ligada por padrão)
- A tela mostra a resolução real (`1440p · principal · 15 qps`)
- Reprodução respeita a proporção real do vídeo (antes assumia 16:9)
- Usuário e senha não aparecem mais em mensagens de erro nem no `eventos.log`
- Primeiros testes automatizados

## Licença

Distribuído sob a [Licença Apache 2.0](LICENSE).
