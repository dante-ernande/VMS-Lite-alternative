# Roadmap — VMS Lite

Planejamento do que vem depois da versão 1.5. A ordem dentro de cada fase é a prioridade sugerida.
Legenda: 🔴 importante · 🟡 médio · 🟢 desejável · ✅ feito · ⏸ adiado

---

## ✅ Versão 1.5 (feito)

- ✅ 1.5.1: uma cópia só do app, tempo do áudio corrigido e erros de gravação no log (vistos nos testes com câmeras reais)

- ✅ Avisos por Telegram e e-mail com foto
- ✅ Uso de GPU por processo no painel de desempenho
- ✅ Log de diagnóstico opcional
- ✅ `app.rs` e `live.rs` divididos em módulos

Os avisos **não foram testados com o Telegram nem com um servidor de e-mail reais** (o Telegram só contra um servidor local).

---

## ✅ Versão 1.4 (feito)

- ✅ Reprodução: exportar trecho, zoom e prévia na linha do tempo, som em 0,5× e 2×
- ✅ ONVIF: endereço de vídeo automático, posições salvas e relógio
- ✅ Movimento: zonas ignoradas, sensibilidade por câmera e notificação do Windows

O ONVIF e a notificação ainda **não foram testados com câmera real**.

---

## ✅ Versão 1.3 (feito) — os itens 🔴

- ✅ CI no GitHub Actions, instalador Inno Setup com ffmpeg e ícone no `.exe`
- ✅ Senhas das câmeras cifradas (DPAPI), senha opcional do app e aviso de senha fraca
- ✅ Vídeo e som pela mesma conexão, escolha da saída de som e alerta de barulho
- ✅ Agenda de gravação, limite de disco, espaço por câmera e pré-gravação

Ainda **não testado com câmeras reais**: som na mesma conexão, alerta de barulho e pré-gravação (validados só com fontes geradas pelo ffmpeg).

---

## ✅ Versão 1.2 (feito) — a Fase 3 inteira

**Desempenho**
- ✅ **Conversão de cor na GPU**: o ffmpeg entrega YUV 4:2:0 (metade dos bytes do RGB) e um shader converte na placa de vídeo, respeitando faixa (TV/PC) e matriz (BT.601/BT.709). Giro e espelhamento também são feitos no shader. Sem OpenGL compatível, volta sozinho para a conversão na CPU
- ✅ **Resolução adaptativa**: com 6 telas ou mais, cada tela recebe só a resolução que cabe nela (720p/1080p/1440p/2160p); ao ampliar ou dar zoom volta à nativa, sem tela preta na troca
- ✅ **CPU e memória por câmera**: painel de desempenho (clique no indicador "ao vivo · qps") com o consumo de cada processo de vídeo, som e gravação
- ⏸ Decodificação direto na GPU (D3D11VA) sem cópia — **adiado**, ver abaixo

**Interface**
- ✅ Ajustes por câmera: nome por canal, girar 90°/180°/270°, espelhar e qualidade padrão (menu da tela e formulário do dispositivo)
- ✅ Reordenar dispositivos na lista arrastando (soltar em outro grupo muda o grupo)
- ✅ Janela de atalhos (`F1` ou botão `?`)
- ✅ **Vários monitores**: cada visualização pode abrir em uma janela própria, com tela cheia e ampliar; as janelas voltam abertas ao reiniciar
- ✅ Bandeja do sistema: fechar a janela mantém o app gravando; **iniciar com o Windows** (já minimizado)
- ✅ **Idiomas**: português, inglês e espanhol (troca na hora, em Configurações)
- ✅ Ícone do app na janela e na bandeja

### Por que o D3D11VA ficou para depois
Hoje cada câmera é decodificada por um processo `ffmpeg` separado, que entrega os quadros por um *pipe*. Isso isola falhas (uma câmera travada não derruba o app) e já usa a placa de vídeo para decodificar (`-hwaccel auto`). Mostrar o quadro **sem nenhuma cópia** exigiria decodificar dentro do próprio app (bibliotecas do FFmpeg ligadas ao programa) e compartilhar a textura D3D11 com o OpenGL (`WGL_NV_DX_interop`) — uma mudança grande de arquitetura, com ganho pequeno depois da conversão de cor na GPU. Fica como pesquisa para uma versão futura.

---

## ✅ Versão 1.1 (feito)

- ✅ **Som do ambiente ao vivo**: ffmpeg só de áudio + saída de som (cpal), volume, medidor de nível, tecla `M`, liga sozinho ao ampliar
- ✅ **Som nas gravações** (velocidade 1×)
- ✅ **Melhor resolução sempre**: fluxo principal em todas as telas, na resolução nativa; limite opcional (4K/2K/1080p/720p)
- ✅ Resolução real descoberta pela própria saída do ffmpeg (sem conexão extra com a câmera)
- ✅ Reprodução com proporção correta (não força mais 16:9)
- ✅ Senhas removidas das mensagens de erro e do `eventos.log`
- ✅ Testes automatizados iniciais (`cargo test`)

---

## Fase 1 — Base sólida (curto prazo)

### 🔴 Projeto e distribuição
- ✅ Projeto no git e publicado no GitHub
- ✅ **CI no GitHub Actions**: build, testes e clippy a cada push; `.exe` e instalador como artefatos
- ✅ **Instalador** Inno Setup com o ffmpeg incluso, atalho no menu Iniciar e desinstalador
- ✅ **Ícone do app** embutido no `.exe`
- [ ] Publicar no **winget** — manifesto pronto em `packaging/winget`; falta a release pública

### 🔴 Segurança
- ✅ **Senhas criptografadas** no `config.json` usando a DPAPI do Windows em `%APPDATA%\VMS Lite`
- ✅ Senha opcional para abrir o app / acessar Configurações e Dispositivos
- ✅ Avisar quando a câmera usa a senha padrão ou vazia

### 🟡 Reprodução
- [ ] **Início mais rápido ao buscar** na linha do tempo — medido em arquivo local: ~300 ms, quase tudo para iniciar o ffmpeg; falta reproduzir os 1–2 s com gravações reais
- ✅ Arrastar a cabeça de reprodução (scrub) com prévia
- ✅ Zoom na linha do tempo (dia → hora → minutos)
- ✅ **Exportar trecho** (de/até) para `.mp4` com um clique
- ✅ Velocidades com som (atempo) em 0,5× e 2×

---

## Fase 2 — Recursos que fazem diferença (médio prazo)

### 🔴 Som
- ✅ **Uma conexão só para vídeo + áudio** da mesma câmera (a gravação e a pré-gravação ainda usam conexões próprias)
- [ ] **Falar pela câmera (áudio bidirecional / talk-back)** — ONVIF backchannel e protocolo das câmeras iCSee/XMEye
- ✅ Escolher a saída de som (fones, caixa, HDMI)
- ✅ Alerta por **barulho alto** (usa o medidor de nível que já existe)

### 🔴 Gravação
- ✅ **Agenda de gravação** (ex.: só à noite, só em dias úteis)
- ✅ **Limite de disco**: apagar as gravações mais antigas automaticamente (por dias ou GB)
- ✅ Indicador de espaço usado por câmera
- ✅ Pré-gravação (guardar alguns segundos *antes* do movimento)

### 🟡 Movimento e alertas
- ✅ **Zonas de detecção** (desenhar áreas a ignorar, como árvores ou rua)
- ✅ Sensibilidade por câmera
- ✅ **Notificações do Windows** com foto
- ✅ Avisos por Telegram/e-mail com foto
- [ ] Detecção de **pessoas e veículos** com um modelo ONNX leve (opcional, local, sem nuvem)

### 🟡 ONVIF
- ✅ Preencher o endereço RTSP automaticamente (`GetStreamUri`) — acaba com a escolha manual de "marca / modelo"
- ✅ Listar as posições (presets) salvas na câmera, com nome
- ✅ Sincronizar a hora da câmera com o PC

---

## Fase 3 — Desempenho e experiência ✅ (entregue na versão 1.2)

Restou desta fase:
- ⏸ Decodificação direto na GPU (D3D11VA) sem cópia — ver "Por que o D3D11VA ficou para depois"
- ✅ Uso da **GPU** por câmera no painel de desempenho
- [ ] Mais idiomas (a tabela `src/i18n.tsv` aceita novas colunas com pouca mudança no código)

---

## Fase 4 — Além do PC (longo prazo)

- [ ] **Visualizador web** na rede local (abrir as câmeras pelo celular sem app)
- [ ] Versão Linux e macOS (o egui e o cpal já são multiplataforma; falta empacotar)
- [ ] Acesso remoto seguro (WireGuard/Tailscale documentado, sem nuvem própria)

---

## Dívida técnica

- ✅ `app.rs` e `live.rs` divididos: gravação, som, reprodução, árvore e painel direito em módulos próprios
- [ ] Testar a bandeja, as janelas separadas e a resolução adaptativa com câmeras RTSP reais (validados até aqui com as câmeras de demonstração)
- ✅ A página de Configurações compara os campos em vez de serializar a configuração
- [ ] Mais testes: layouts, montagem de URLs RTSP, varredura de gravações, ONVIF (com respostas gravadas)
- ✅ `cargo clippy` no CI, sem avisos
- ✅ Logs de diagnóstico em arquivo (opcional) para facilitar suporte
