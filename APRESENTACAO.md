# VMS Lite

### Suas câmeras de segurança no PC: leve, rápido e sem nuvem.

![VMS Lite — mosaico ao vivo com quatro câmeras](shots/live.png)

Tenho câmeras IP em casa (aquelas que funcionam com o app **iCSee / XMEye**) e queria vê-las no computador. Os programas oficiais para PC são pesados, com cara de software de 2010 e cheios de telas confusas. Então escrevi o meu.

O **VMS Lite** é um monitor de câmeras para Windows feito do zero em **Rust**. É um único executável de **~6 MB**, abre em menos de um segundo, roda tudo localmente e não manda nenhuma imagem para servidor nenhum.

---

## O que ele faz

### 🎥 Ao vivo, na melhor qualidade
- Mosaico com **10 layouts**: 1, 2, 4, 6, 8, 9 e 16 telas, além de formatos para câmeras duplas e panorâmicas
- As câmeras abrem **direto na resolução nativa** (2K, 4K…), sem a imagem embaçada do "fluxo leve"
- **Zoom digital** com a roda do mouse, no ponto do cursor, com minimapa mostrando onde você está
- Arraste câmeras da lista para o mosaico, ou uma tela sobre a outra para trocar de lugar
- **Visualizações salvas** em abas: "Frente da casa", "Garagem", "Loja"… troque com `Ctrl+1…9`

### 🔊 Ouça o ambiente
Essas câmeras têm microfone, e o VMS Lite toca o som:
- Clique no 🔊 da tela, no botão **Som** ou aperte **`M`**
- Volume e medidor de nível em tempo real
- **Liga sozinho** quando você amplia uma câmera e desliga quando volta ao mosaico
- O som também toca nas **gravações**

### ⏺ Gravação e reprodução
- Gravação manual ou **automática por movimento**, em arquivos `.mkv` com áudio
- O vídeo é **copiado da câmera sem recomprimir**, então gravar quase não gasta processador
- Linha do tempo de 24 h com as gravações e os momentos com movimento marcados
- Clique em um evento de movimento para abrir a gravação daquele instante
- Fotos (PNG) na resolução real da câmera

![Reprodução com linha do tempo](shots/playback.png)

### 🕹 Controle e organização
- **PTZ ONVIF**: mova a câmera em 8 direções, use zoom e posições salvas
- **Busca na rede**: encontra as câmeras ONVIF sozinho
- Detecção de movimento, **ronda automática** entre as câmeras e registro de eventos
- Tema escuro ou claro, 4 cores de destaque, tela cheia com `F11`

![Configurações](shots/settings.png)

---

## Por que ele é leve

| | |
|---|---|
| **Linguagem** | Rust: sem coletor de lixo, sem runtime e sem Electron |
| **Interface** | [egui](https://github.com/emilk/egui), desenhada direto na GPU (OpenGL) |
| **Vídeo** | ffmpeg com decodificação pela placa de vídeo quando disponível |
| **Som** | ffmpeg pede à câmera *só* a trilha de áudio, e o [cpal](https://github.com/RustAudio/cpal) toca com ~150 ms de atraso |
| **Gravação** | cópia direta do fluxo H.264/H.265 (`-c:v copy`) |
| **Tamanho** | executável único de ~6 MB |
| **Privacidade** | 100% local: sem conta, sem nuvem, sem telemetria |

Também tem alguns cuidados que não aparecem na tela:
- Reconexão automática com espera progressiva quando a câmera cai
- Mensagens de erro em português claro ("Usuário ou senha incorretos", e não `401 Unauthorized`)
- Usuário e senha nunca aparecem em mensagens nem no registro de eventos
- Ao fechar, as gravações são finalizadas corretamente e nenhum arquivo fica corrompido

---

## Câmeras compatíveis

Funciona com qualquer câmera ou gravador (NVR/DVR) que fale **RTSP**. Já vem com modelos de endereço para:

- **iCSee / XMEye** (as câmeras Wi-Fi mais vendidas no Brasil)
- **Hikvision**
- **Dahua / Intelbras**
- **ONVIF genérico**, ou qualquer endereço personalizado

Gravadores com vários canais aparecem como várias câmeras na lista.

---

## Experimente

1. Instale o [ffmpeg](https://ffmpeg.org/download.html) (ou aponte o caminho dele em *Configurações*)
2. Baixe e abra o `vms-lite.exe`. Ele já começa com **4 câmeras de demonstração**, então dá para testar tudo sem ter câmera
3. Em **Dispositivos → Procurar na rede** (ou *Adicionar*), informe IP, usuário e senha e clique em **Testar conexão**

Para compilar o código-fonte:

```sh
cargo run --release
```

---

## O que vem por aí

- 🔐 Senhas criptografadas e instalador com ffmpeg incluso
- 🗣 Falar pela câmera (áudio bidirecional)
- 🗓 Agenda de gravação e limpeza automática do disco
- 🧠 Detecção de pessoas e veículos, local e sem nuvem
- 📱 Visualizador web para ver as câmeras pelo celular na rede de casa

O plano completo está no [ROADMAP](ROADMAP.md).

---

<sub>Código aberto sob a licença Apache 2.0 · Feito com Rust 🦀 · Projeto independente, sem vínculo com os fabricantes citados. iCSee, XMEye, Hikvision, Dahua e Intelbras são marcas de seus respectivos donos.</sub>
