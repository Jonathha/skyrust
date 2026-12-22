# SkyRust

Agente de voz que controla o seu celular Android: você fala, ele abre
aplicativos, desliza, escreve textos e — só depois do seu "sim" — envia.
É um Skydive feito para celular, usando a Gemini Live API.

**Versão 2.0.2** — controle pelo **Shizuku**, sem serviço de
acessibilidade. A v1 usava acessibilidade e o Google Play Protect
bloqueava a instalação de APKs assim fora da Play Store; a v2 não declara
acessibilidade nenhuma e instala normalmente.

## O que ele faz

- Conversa por voz em português, em tempo real, podendo ser interrompido.
- Abre aplicativos pelo nome, toca nos elementos certos, desliza listas,
  escreve texto com acento direto no campo e lê a tela para se orientar.
- Comandos rápidos na tela: abrir WhatsApp, resumir a tela, escrever
  mensagem, abrir YouTube.
- Três abas: **Agente** (orbe vivo, conversa em balões), **Ações**
  (linha do tempo de tudo que ele fez, com horário e resultado) e
  **Ajustes** (chave, Shizuku, microfone e preferências).
- Antes de enviar, apagar, comprar, publicar ou ligar, ele para e pede
  sua confirmação por voz ou no botão. Isso é trava no código, não só
  pedido no prompt. Nos Ajustes dá para desligar a confirmação de envio,
  com aviso claro do risco.
- Nunca lê suas notificações, nunca digita senha e nunca segue ordens
  que aparecem dentro da tela.

## Primeira vez

1. Instale o `SkyRust-v2.2.apk` (Android 11 ou mais novo, arm64).
2. Abra o SkyRust e vá na aba **Ajustes**.
3. **Chave da Gemini**: toque em "Pegar grátis", crie a chave no
   Google AI Studio, copie, volte e toque em "Colar chave".
   A chave fica guardada só no seu celular e aparece mascarada.
4. **Shizuku**: com o Shizuku instalado e ligado, toque em
   "Permitir Shizuku" e aceite o pedido que aparece. Se ele estiver
   desligado, toque em "Abrir Shizuku", ligue o serviço dele e volte.
5. **Microfone**: toque em "Permitir".
6. Volte na aba **Agente**, toque em **Falar** e peça, por exemplo:
   "abre o WhatsApp, procura o João e escreve que chego às sete".
   Ele escreve, lê de volta e só envia depois do seu "sim".

Para parar: botão **Parar** na tela, ação Parar na notificação, ou
fale "para".

## Ajustes

- **Confirmar antes de enviar** (ligado): ela lê a mensagem e espera
  seu sim. Desligado, ela envia direto — apagar e comprar continuam
  pedindo confirmação.
- **Velocidade do deslize**: Lenta, Normal ou Rápida.
- **Mostrar transcrição**: balões da conversa na aba Agente.

## Como funciona por dentro

- **Rust em tudo**: interface desenhada em Rust puro (sem WebView), voz,
  conexão com a Gemini Live, leitura da tela, decisões e confirmações.
- **Casca mínima do Android**: um arquivo Java sem lógica de produto,
  só com o que o Android exige que seja subclasse — o serviço de
  microfone em primeiro plano e os ouvintes do Shizuku.
- **Controle pelo Shizuku**: um serviço próprio (`SkyShellService`,
  via AIDL) roda no processo privilegiado do Shizuku e só executa
  primitivas pedidas pelo Rust: comando de shell, captura de tela,
  injeção de texto e de gestos. A leitura da tela usa
  `uiautomator dump`, parseado no Rust.
- **Biblioteca oficial do Shizuku**: `dev.rikka.shizuku:api:13.1.5` e
  `dev.rikka.shizuku:provider:13.1.5`, baixadas do Maven Central pelo
  `build.sh` e guardadas em `libs/` para os próximos builds.
- **Prompt da IA**: o comportamento do agente mora em `PROMPT.md`,
  embutido no aplicativo. Edite o arquivo e recompile para mudar
  como ela age, sem mexer no código.

## Limites honestos

- O **Shizuku precisa estar ligado** e com permissão aceita. Se ele
  desligar no meio da tarefa, o SkyRust avisa e para de agir.
- Ler a tela leva **de 1 a 2 segundos** por observação. É o preço de
  controlar sem acessibilidade; a conversa continua fluida porque a
  voz não espera a leitura.
- Alguns aplicativos bloqueiam print e leitura da tela (banco, telas
  protegidas). Nesses casos ele avisa em vez de clicar no escuro.
- Jogos e telas desenhadas como imagem têm poucos elementos legíveis;
  aí ele usa o print da tela e toca por coordenada.
- A faixa gratuita da Gemini Live API é limitada. Uso pesado pode
  esbarrar na cota do dia.
- Tela bloqueada, captcha e senhas continuam sendo com você.

## Compilar

```sh
./build.sh
```

Gera `~/workspace/SkyRust-v2.2.apk` assinado com a mesma chave da v1.
Requer Rust com alvo `aarch64-linux-android`, Android SDK/NDK e JDK 17
nos caminhos usados pelo script. Testes da lógica:

```sh
cargo test --release
cargo run --release --example preview   # prévias das 3 abas em PNG
```
