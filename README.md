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
- **Vídeo convertido na placa de vídeo** (YUV → RGB em shader): bem menos CPU com várias câmeras em 2K/4K
- **Resolução adaptativa**: com 6 telas ou mais, cada uma recebe só a resolução que cabe nela; ao ampliar volta à nativa
- **Painel de desempenho** com CPU e memória por câmera (clique no indicador "ao vivo · qps" no topo)
- **Ajustes por câmera**: nome por canal, girar, espelhar e qualidade padrão (clique direito na tela → *Ajustes da câmera*)
- **Vários monitores**: abra qualquer visualização em outra janela (clique direito na aba → *Abrir em nova janela*)
- **Bandeja do sistema**: fechar a janela mantém o app gravando; opção de **iniciar com o Windows**
- **Português, English, Español** (Configurações → Aparência)
- Janela de atalhos (`F1`)

- **Gravação por agenda**, **pré-gravação** (segundos antes do movimento) e **limite de disco** por dias ou GB
- **Alerta de barulho alto** e escolha da saída de som
- **Segurança**: senhas das câmeras cifradas pelo Windows, senha opcional do app e aviso de senha fraca

- **Exportar trecho** para MP4, linha do tempo com zoom e prévia ao arrastar
- **ONVIF**: preenche o endereço de vídeo, lista as posições salvas e acerta o relógio da câmera
- **Zonas ignoradas** e sensibilidade por câmera, com notificação do Windows e foto

- **Avisos por Telegram ou e-mail** com foto (desligados por padrão)
- **Uso de GPU** por câmera no painel de desempenho e **log de diagnóstico** opcional

## Atalhos

| Tecla | Ação |
|---|---|
| `F1` | Atalhos e dicas |
| `M` | Liga/desliga o som da câmera selecionada |
| `F2` | Mostra/oculta a lista de câmeras |
| `F11` / `Esc` | Tela cheia / sair |
| `Ctrl+1…9` | Troca de visualização |
| `+` / `-` / `0` | Zoom digital na tela selecionada |
| Duplo clique | Amplia / volta ao mosaico |
| Arrastar dispositivo na lista | Reordena (soltar em outro grupo muda o grupo) |
| Clique direito na aba da visualização | Abrir em nova janela (outro monitor) |

![Desempenho](shots/perf.png)

## Requisitos

- [Rust](https://rustup.rs/) (edição 2021)
- [ffmpeg](https://ffmpeg.org/) no `PATH` (ou caminho configurado em *Configurações*) para RTSP, som, gravação e reprodução

## Compilar e executar

```sh
cargo run --release
```

O executável fica em `target/release/vms-lite.exe`.

Testes: `cargo test --release` (com `-- --include-ignored` roda também os que usam o ffmpeg).

## Som: como funciona

O áudio vem pela mesma conexão RTSP do vídeo: o ffmpeg da câmera entrega o PCM ao app por um socket local (`127.0.0.1`). Se a câmera não estiver aberta no mosaico, ou se a opção estiver desligada em *Configurações → Som*, o app abre uma conexão só de áudio. O som é tocado pela saída escolhida (via [cpal](https://github.com/RustAudio/cpal)). Só uma câmera toca por vez. Se aparecer "sem áudio", ative o microfone no app da câmera (no iCSee: *Configurações → Áudio*).

## Segurança

As senhas das câmeras são gravadas cifradas com a DPAPI, ligadas ao seu usuário do Windows: copiar o `config.json` para outro PC exige digitá-las de novo. Versões anteriores à 1.3 não leem as senhas cifradas. Se esquecer a senha do app, feche-o e apague o valor de `lock_hash` no `config.json`.

## Avisos por Telegram e e-mail

Ligue em *Configurações → Avisos por Telegram e e-mail* e use **Enviar aviso de teste**. A foto da cena sai do seu PC pelo serviço escolhido.

- **Telegram**: crie um bot com o `@BotFather`, copie o token, mande uma mensagem ao bot e pegue o ID da conversa em `https://api.telegram.org/bot<token>/getUpdates`.
- **E-mail**: servidor SMTP com TLS (porta 587 ou 465). No Gmail use uma *senha de app*.

Token e senha são cifrados como as senhas das câmeras. O envio usa o `curl` que vem no Windows 10/11.

## Instalador

O CI gera o instalador. Para gerar no seu PC: `cargo build --release`, copie `ffmpeg.exe` e `ffprobe.exe` para `packaging/ffmpeg/` e rode `ISCC packaging\installer.iss` (Inno Setup 6).

## Novidades da 1.2

- Conversão de cor na GPU, resolução adaptativa e painel de desempenho
- Ajustes por câmera (nome, girar, espelhar, qualidade), reordenar dispositivos arrastando
- Visualizações em janelas separadas para outros monitores
- Bandeja do sistema e início com o Windows (`vms-lite.exe --minimized` inicia direto na bandeja)
- Interface em português, inglês e espanhol — as traduções ficam em `src/i18n.tsv`
- Janela de atalhos (`F1`) e ícone do app

![Janela separada](shots/popout.png)

### Capturas de tela automáticas

`vms-lite.exe --screenshot arquivo.png` abre com câmeras de demonstração, salva a janela e fecha. Variáveis opcionais: `VMS_LITE_TAB` (`playback`, `devices`, `events`, `settings`), `VMS_LITE_LANG` (`pt`, `en`, `es`), `VMS_LITE_PANEL` (`perf`, `help`) e `VMS_SHOT_FRAMES` (quadros antes de salvar).

## Novidades da 1.1

- Som ao vivo e nas gravações
- Resolução nativa no fluxo principal (antes era reduzida para 720p/1080p) e opção "Sempre abrir na melhor resolução" (ligada por padrão)
- A tela mostra a resolução real (`1440p · principal · 15 qps`)
- Reprodução respeita a proporção real do vídeo (antes assumia 16:9)
- Usuário e senha não aparecem mais em mensagens de erro nem no `eventos.log`
- Primeiros testes automatizados

## Licença

Distribuído sob a [Licença Apache 2.0](LICENSE).
