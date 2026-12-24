<!-- README_SYNC: source=README.md sha256=7ed42f1bd95d78a1426c27caee2655606186afb9e5805335c440e302f208a852 -->

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="./docs/assets/readme-banner-es-ES-mobile.png">
    <img src="./docs/assets/readme-banner-es-ES.png" alt="Wenlan: Un cerebro para ti, tu equipo y tus agentes." width="100%">
  </picture>
</p>

<p align="center">
  <strong>Mantén tus documentos al día y sincroniza reglas y skills con los archivos que leen tus agentes.</strong><br>
  Convierte notas y recuerdos en páginas con fuentes y reutiliza tus creaciones en otras sesiones.
</p>

<p align="center">
  <a href="./README.md">English</a> | <a href="./README.zh-Hans.md">简体中文</a> | <a href="./README.zh-Hant.md">繁體中文</a> | Español
</p>

<p align="center">
  <a href="https://github.com/wenlan-app/wenlan/releases/latest"><strong>Descargar</strong></a> ·
  <a href="#start-in-30-seconds">Primeros&nbsp;pasos</a> ·
  <a href="#what-can-i-bring-in">Fuentes</a> ·
  <a href="#learn-more">Docs</a> ·
  <a href="https://discord.gg/nmzVTTU3HG">Discord</a>
</p>

<p align="center">
  <a href="https://github.com/wenlan-app/wenlan/actions/workflows/ci.yml?query=branch%3Amain"><img alt="CI" src="https://github.com/wenlan-app/wenlan/actions/workflows/ci.yml/badge.svg?branch=main&event=push"></a>
  <a href="https://github.com/wenlan-app/wenlan/releases/latest"><img alt="Última versión" src="https://img.shields.io/github/v/release/wenlan-app/wenlan?label=release"></a>
  <a href="#license"><img alt="Licencia: Apache-2.0 y AGPL-3.0" src="https://img.shields.io/badge/license-Apache--2.0%20%2B%20AGPL--3.0-blue.svg"></a>
</p>

<p align="center">
  <img src="./docs/assets/readme-demo.png" alt="En Claude Code se guarda una prueba gratuita de 30 días y su motivo. Después, Codex añade la prueba al plan de lanzamiento. La página Launch plan de Wenlan indica que Codex la cambió hoy, y al pasar el cursor sobre la cita se ve la memoria que guardó Claude Code, marcada como source checked. El menú cambia entre Private y un equipo." width="100%">
</p>
<p align="center">Pantalla real de Wenlan 0.24.2 con datos de ejemplo. El texto del terminal procede de ejecuciones reales de Claude Code y Codex, abreviado.</p>

<a id="why-wenlan"></a>

## Por qué Wenlan

Wenlan es una alternativa gratuita y de código abierto a Notion para documentos y wikis. Funciona en tu ordenador. El navegador, la aplicación de escritorio, el terminal y tus agentes comparten la misma base de conocimiento.

- **Díselo a un agente y los demás también lo saben.** Guarda una decisión y su motivo desde Claude Code. Después, Codex puede encontrarla, añadirla a tu plan de lanzamiento y citarla.
- **Define una regla una sola vez.** Añade una línea como `- List risks first in code reviews.` al final de tu archivo personal `~/.claude/CLAUDE.md` y Wenlan la escribe en los archivos de reglas de tus otras herramientas conectadas. Una skill nueva de texto y un solo archivo se comparte igual. Puedes deshacer ambas cosas. Si una herramienta de IA guarda una skill nueva con varios archivos o un script, espera tu aprobación.
- **Detecta respuestas desactualizadas.** Cambia la fecha de lanzamiento en una memoria y Wenlan marca la página de preguntas frecuentes que la cita.
- **Retoma un trabajo anterior.** Guarda un diagrama SVG como página y pide más adelante una revisión a tu agente. La versión anterior sigue disponible.
- **Mira quién cambió qué.** Activity, o `wenlan activity` en el terminal, muestra qué cambió, qué herramienta lo hizo y qué leyeron tus herramientas. El terminal también da el comando para deshacer los cambios que se pueden revertir.
- **Comparte con el equipo.** Publica páginas, reglas y skills seleccionadas en un servidor que tú gestionas. Tus memorias personales quedan fuera de la biblioteca del equipo.

**Ver las demos**

- [Consulta la fuente y actualiza las preguntas frecuentes (10 s)](./docs/assets/wenlan-launch.mp4?raw=1)
- [Crea una tarjeta de precios en Codex con una decisión guardada en Claude Code (20 s)](./docs/assets/wenlan-two-agents.mp4?raw=1)

<a id="how-it-compares"></a>

### ¿Por qué no usar Notion, Obsidian o un archivo de reglas?

- **Notion** encaja en empresas que quieren una edición muy cuidada y bases de datos en un espacio alojado en la nube. Elige Wenlan si quieres tus páginas como archivos en tu ordenador, y tus reglas y skills escritas en los archivos propios de cada herramienta de IA.
- **Obsidian** encaja con las notas que escribes y enlazas tú. Sigue usándolo: Wenlan puede seguir tu bóveda, citar tus notas y no modificarlas salvo que lo permitas.
- **Un archivo de reglas** basta para una herramienta en un repositorio. Wenlan ayuda cuando usas varias. El `AGENTS.md` de un repositorio se queda en ese proyecto.

Más comparaciones, incluidas las herramientas de memoria: [wenlan.app/learn](https://wenlan.app/learn).

<a id="quickstart"></a>
<a id="start-in-30-seconds"></a>
<a id="start-with-the-app"></a>
<a id="open-the-wiki"></a>
<a id="desktop-app"></a>
<a id="claude-code-in-30-seconds"></a>
<a id="codex-plugin"></a>
<a id="mcp-setup"></a>
<a id="mcp-clients"></a>

<br>

## Primeros pasos

**Por tu cuenta.** Empieza desde tu herramienta de IA. Sin instalar la app.

1. Un comando (requiere Node.js): instala Wenlan, lo arranca, conecta tus herramientas de IA y trae sus reglas y skills.

   ```sh
   npx -y wenlan setup
   ```

   Durante la configuración puedes añadir una carpeta de notas o pulsar Enter para omitirla. Si usas Codex, revisa los hooks que se ofrecen y usa `/hooks` en Codex para confiar en los que elijas. [Otras formas de instalar](docs/setup-and-data.es-ES.md#installation).

   Después: `wenlan connect cursor` y `wenlan sources add ~/notes` añaden más. [Más](docs/import-guide.md).

2. Pide a un agente conectado que guarde una decisión. Abre otro chat en el mismo Space (el espacio de trabajo de tu proyecto) con ese agente o con otro.

   > Guarda en Wenlan: publicamos los martes, cuando pasan las pruebas.

   > Con la decisión que guardamos en Wenlan, redacta el primer punto de la lista de control para publicar.

   Con el [plugin](docs/setup-with-ai.md) son `/capture` y `/recall`. [Comandos](plugin/skills/README.md).

3. Ejecuta `wenlan open` para explorar tu biblioteca. **Rules** muestra qué herramientas recibieron tus instrucciones y **Skills** reúne tus skills, plugins y conectores.

   Los cambios sencillos en reglas y skills personales se sincronizan por defecto, con **Undo**. Si un cambio requiere una decisión, revísalo en Wenlan, en tu herramienta de IA o con `wenlan rules review`.

Opcional: la [app de escritorio](https://github.com/wenlan-app/wenlan/releases/latest) para macOS, Windows y Linux añade conexión con un clic.

**En equipo.** Un servidor de Wenlan para todos. [Guía del servidor de equipo](docs/team-server.md).

- Los miembros pueden leer las páginas publicadas en Wenlan o buscarlas desde una herramienta de IA con una invitación de solo lectura.
- El propietario puede compartir reglas y skills de texto con las herramientas del equipo. Los miembros pueden proponer cambios. Un propietario o administrador revisa los cambios de reglas, y el propietario revisa los de skills.
- Los propietarios y administradores pueden bloquear reglas de seguridad o permisos para que Wenlan las entregue al final. Una herramienta de IA puede ignorar una regla escrita. Usa los permisos del repositorio para controlar el acceso.

**Comparte una página con tu equipo (23 s)**

https://github.com/user-attachments/assets/730f2395-0540-4d9c-9be1-563d94bf18fe

Funciona con Claude Code, Codex, Cursor, Copilot, Gemini CLI y otras herramientas MCP: [guía](docs/setup-with-ai.md). `wenlan connect` no tiene opción para GitHub Copilot CLI; la app lo configura. Para Copilot en VS Code, usa `wenlan connect vscode`.

### Lo que recuerdan tus herramientas de IA

- **Se usan mientras trabajas.** En una carpeta vinculada a un Space, Claude Code y Codex pueden recibir hasta dos memorias que coincidan claramente con tu mensaje. Las demás herramientas conectadas las buscan cuando las necesitan.
- **Se comparten entre herramientas.** Con un modelo en segundo plano, Wenlan también lee por defecto las notas de memoria propias de Claude Code y Codex. `wenlan sources ai-memory` muestra qué se importó y cómo revertirlo; añade `stop` para desactivarlo.
- **Los conflictos te esperan.** Cuando Wenlan detecta que la nota de una herramienta contradice una memoria guardada, deja esa memoria en espera. Consúltalas con `wenlan memories --held` y resuélvelas con `wenlan memories decide`.
- **Ordenadas por proyecto.** Cada memoria muestra de qué herramienta viene. Con un modelo en segundo plano, los proyectos con al menos 20 memorias se organizan solos en temas.

[Cómo se comparten las memorias](docs/release-notes/0.23.3.md).

<a id="what-can-i-bring-in"></a>
<a id="sources-and-imports"></a>

<br>

## Qué puedes traer

- **Archivos y carpetas:** Markdown, texto, PDF con texto y DOCX. Una vez, o Wenlan vigila la carpeta.
- **Obsidian y Logseq:** en sincronía o una sola vez. Tus notas empiezan en **Never**: la IA las lee pero no las cambia.
- **Enlaces web:** pega un enlace en una página y se convierte en fuente.
- **Gmail, Notion, Google Drive, Slack, GitHub:** tu IA los lee y guarda lo importante, con enlace al original.
- **Chats de IA:** decisiones y hallazgos se guardan como memorias. Importa el ZIP exportado de ChatGPT o Claude en el navegador, o ejecuta `wenlan sources add export.zip`.
- **Un repositorio de código:** tu herramienta de IA lee el código y escribe documentos ligados a él. [Más](#code-repository-wiki).

También carpetas OKF. Los PDF escaneados necesitan extraer el texto antes. [Guía de importación](docs/import-guide.md).

<a id="what-makes-wenlan-distinct"></a>
<a id="why-is-wenlan-different"></a>
<a id="two-lifecycles"></a>
<a id="two-lifecycles-one-maintained-knowledge-system"></a>
<a id="local-markdown"></a>
<a id="atomic-memory"></a>
<a id="maintained-page"></a>
<a id="local-markdown-that-works-with-obsidian"></a>
<a id="keep-knowledge-current-and-preserve-history"></a>
<a id="steep-keep-knowledge-useful-as-it-changes"></a>
<a id="what-it-does-on-its-own"></a>
<a id="what-does-wenlan-build"></a>
<a id="why-it-compounds"></a>
<a id="what-is-this"></a>
<a id="what-you-get"></a>
<a id="what-can-it-do"></a>
<a id="knowledge-graph"></a>
<a id="browse-and-organize-your-knowledge"></a>
<a id="connect-your-knowledge"></a>
<a id="organize-scattered-material-into-knowledge"></a>
<a id="explore-your-personal-knowledge-graph"></a>
<a id="daily-workflow"></a>
<a id="in-everyday-use"></a>
<a id="how-wenlan-works"></a>
<a id="how-does-it-work"></a>
<a id="use-your-knowledge-with-ai"></a>
<a id="put-your-knowledge-to-work-with-ai"></a>
<a id="if-you-already-use-claude-code-on-your-notes"></a>

<a id="dos-ciclos-de-vida-un-sistema-de-conocimiento-mantenido"></a>
<a id="memoria-atómica"></a>
<a id="página-mantenida"></a>
<a id="markdown-local-que-funciona-con-obsidian"></a>
<a id="mantén-el-conocimiento-al-día-y-conserva-su-historial"></a>
<a id="qué-es-esto"></a>
<a id="explora-y-organiza-tu-conocimiento"></a>
<a id="conecta-tu-conocimiento"></a>
<a id="explora-tu-grafo-de-conocimiento-personal"></a>
<a id="recuperación-a-través-de-palabras-significado-y-conexiones"></a>
<a id="usa-tu-conocimiento-con-ia"></a>
<br>

## Cómo se mantiene ordenada

Tu IA convierte lo que traes en páginas Markdown enlazadas y con citas, y las mantiene al día.

<p align="center">
  <img src="./docs/assets/wenlan-updates-history.animated.svg" alt="Flujo ilustrativo: chats de IA, documentos y carpetas (incluido Obsidian), código y contenido web entran en Steep. Escribe una página nueva a partir de varias memorias, fusiona páginas duplicadas y actualiza una página con una cita que comprueba contra la fuente; una página en «Preguntarme antes» espera tu aprobación. También encuentra un enlace nuevo y resuelve una contradicción quedándose con la afirmación más reciente, con la anterior recuperable desde el historial. La próxima vez que preguntes, tu herramienta de IA cita la página actualizada." width="100%">
</p>
<p>Ilustración basada en el comportamiento actual de actualización; no es una captura de la app.</p>

- **Páginas con fuentes:** Wenlan rechaza una página si las citas no coinciden. Pasar no es prueba.
- **Al día:** Si cambia una fuente, una memoria o el código citado, se marcan las páginas afectadas.
- **Tú decides qué cambia la IA:** Bloquea una página y cada cambio de la IA espera tu OK. Restauras cualquier versión.
- **Dos formas:** tu IA mientras trabaja (por defecto) o un modelo en segundo plano. [Guía de Steep](docs/steep.md).
- **Skills.** Abre una sugerencia para ver los cambios, actualizar todas las herramientas o descartarla. [Controles de skills y plugins](docs/release-notes/0.23.5.md).
- **En tu herramienta de IA:** nombra Wenlan y pide. El plugin añade `/wenlan`. [Comandos](plugin/skills/README.md).
- **En la app:** añade material, edita páginas, mira tus reglas y revisa cambios sin conectar ninguna IA. En el navegador, añade carpetas y archivos desde la app o con `wenlan sources add`.

**Una página al día con su fuente (17 s)**

https://github.com/user-attachments/assets/908fb7ef-49ac-46a7-8c95-0ecae4138c38

**Comprueba una cita (13 s)**

https://github.com/user-attachments/assets/5de34d88-bc24-4718-8ee7-a78f2e65038f

**Edita una skill una vez y deshazlo en las demás herramientas (22 s)**

https://github.com/user-attachments/assets/02ec8fa5-2854-429a-acea-613bc42558f7

¿Ya usas Claude Code con una carpeta de notas? Sigue. Wenlan añade comprobación de citas.

<a id="code-repository-wiki"></a>
<a id="a-wiki-for-your-code-repository"></a>

<br>

## Documentación para tu repositorio de código

En un repositorio, tu herramienta de IA lee el código y escribe un resumen y una página por cada parte.

```sh
cd your-repo
wenlan init
```

Conecta tus herramientas de IA y pregunta por la pull request diaria. Con el plugin, `/wenlan docs` los escribe ya.

- **Ligada al código:** Cada frase clave apunta a las líneas de código de las que salió. Si cambian, lo ves.
- **Como pull request:** Las páginas entran en el repositorio como pull request, al pulsar el botón o a diario.
- **También la documentación:** La misma pull request corrige frases que el código ya no respalda.
- **También las reglas:** Las reglas del proyecto van a `AGENTS.md`, para las herramientas del equipo.
- **Tus ediciones se quedan:** Lo editado en el repositorio se conserva. Tus memorias quedan fuera.

<a id="what-wenlan-is-not"></a>
<a id="retrieval"></a>
<a id="retrieval-across-words-meaning-and-connections"></a>
<a id="architecture"></a>

<br>

## Para lectores técnicos

**Una base de conocimiento local.** La app, la CLI y las herramientas de IA conectadas leen y escriben a través del servicio local de Wenlan. Las páginas son archivos Markdown. Las memorias, relaciones e índices de búsqueda se guardan en libSQL local. El servicio, la CLI y el servidor MCP están escritos en Rust. La app de escritorio usa Tauri con React y TypeScript. Una biblioteca de equipo sirve las páginas publicadas directamente desde el servidor de equipo.

<p align="center">
  <img src="./docs/assets/wenlan-architecture-es-ES.png" alt="Vista de la arquitectura: la app y las herramientas de IA comparten una base de conocimiento local, con modelos opcionales para la organización en segundo plano." width="100%">
</p>

- **Recuperación:** SQLite FTS5 encuentra términos exactos y los embeddings BGE en un índice DiskANN de libSQL encuentran significados parecidos, combinados con Reciprocal Rank Fusion (RRF) ponderado. La búsqueda básica no necesita clave de API. Los enlaces entre entidades compartidas suben las memorias relacionadas, y un reranking opcional con cross-encoder afina el orden. Elegir un Espacio limita los resultados a ese proyecto.
- **Grafo:** Con un modelo de enriquecimiento, la extracción y resolución de entidades enlaza las menciones de una misma persona, proyecto o concepto en distintas fuentes. Label Propagation (por defecto) o Leiden agrupan los temas relacionados.
- **Memorias:** Los hallazgos se guardan como memorias pequeñas y separadas, así que se puede encontrar una sin cargar una conversación o página entera.

[Recuperación, evidencias y modelos](docs/technical-foundations.md).

<a id="evaluation"></a>

### Evaluación

Estas mediciones de LongMemEval (LME) evalúan la recuperación de conocimiento guardado, no la calidad de las respuestas de IA. Recall@5 mide cuánto material relevante aparece entre los cinco primeros resultados.

<!-- EVAL_SNAPSHOT_START -->
| Benchmark | Recall@5 | MRR | NDCG@10 |
|---|---:|---:|---:|
| LME_Oracle (500 Q) | 93.6% | 0.857 | 0.883 |
| LME_S (deep, 90 Q) | 87.7% | 0.815 | 0.822 |
<!-- EVAL_SNAPSHOT_END -->

En una biblioteca de prueba con 6.000 memorias y 2.100 páginas, la búsqueda tardó 0,15 s en 0.24.1, frente a 9,8 s en 0.24.0. [Notas de la versión](docs/release-notes/0.24.1.md).

En una prueba con 10.000 páginas (páginas generadas, M2 Pro con 16 GB, v0.20.0), la búsqueda en la App respondió en 11 a 50 ms, el reinicio tardó menos de 0,3 s y la memoria llegó a un máximo de unos 1,2 GB. Con la corrección de búsqueda de 0.20.1, la búsqueda de las herramientas de IA encontró las 30 palabras raras de prueba en esa biblioteca.

Al importar una bóveda de Obsidian de 10.000 notas en 0.20.2 (notas inventadas, Mac M2 Pro con 16 GB, compilación de depuración, Claude Code escribiendo las páginas): se puede buscar a los 15 s, la primera página llega en unos 2 minutos y 8 páginas con citas en unos 4 minutos.

[Método de evaluación y detalles del benchmark](docs/eval/README.md).

<a id="models-and-privacy"></a>
<a id="data-and-privacy"></a>

<br>

## Datos y privacidad

- Las páginas son archivos Markdown en tu ordenador y solo van adonde tú las envías.
- Un servidor de equipo recibe las páginas, reglas y skills que compartes con él. Tus memorias personales y archivos fuente originales quedan fuera de la biblioteca del equipo. Revisa el contenido de una página antes de compartirla.
- Exporta las páginas que cumplan los requisitos como una carpeta Open Knowledge Format (OKF).
- Una herramienta de IA en la nube puede enviar lo que recupera a su proveedor, y un modelo en la nube recibe el material que procesa, así que el almacenamiento local no mantiene locales esas interacciones.
- Las estadísticas de uso están desactivadas por defecto.

**Web access (experimental):** Activa **Web access** en Settings para que clientes web de IA como Claude, ChatGPT o Muse puedan buscar en tu biblioteca o en un Espacio elegido, y leer tus reglas y skills, mientras tu ordenador está conectado. Al permitir una app, elige solo búsqueda o búsqueda y escritura; una app con escritura también puede añadir, editar y borrar, y las apps de IA pueden preguntarte antes de cada cambio. Las consultas y los resultados pasan por un relay. Consulta los [límites de privacidad](docs/PRIVACY.md#pre-release-standalone-wenlan-relay-connector).

[Ubicación de archivos, copias de seguridad y eliminación](docs/setup-and-data.es-ES.md#backup-and-removal) · [Detalles de red y privacidad](docs/PRIVACY.md#when-wenlan-reaches-the-network).

<a id="learn-more"></a>
<a id="whats-new"></a>

<a id="cola-offline-outbox"></a>

<br>

## Leer más

- [Primeros pasos e instalación](docs/setup-and-data.es-ES.md#installation)
- [Conectar una herramienta de IA](docs/setup-with-ai.md)
- [Fuentes e importaciones](docs/import-guide.md)
- [Archivos locales, copias y uso sin conexión](docs/setup-and-data.es-ES.md)
- [Privacidad](docs/PRIVACY.md)
- [Diagnóstico e incidencias](https://wenlan.app/docs/diagnostics-and-issue-reports)
- [Servidor de equipo](docs/team-server.md)
- [Novedades de cada versión](CHANGELOG.md)
- [Índice completo de documentación](docs/README.md)

<br>

## Contribuir

Únete a la [comunidad de Discord](https://discord.gg/nmzVTTU3HG). Informa de errores o pide funciones en [GitHub issues](https://github.com/wenlan-app/wenlan/issues); son públicos, así que oculta secretos y datos personales.

Para contribuir con código o documentación, consulta [Contribuir](.github/CONTRIBUTING.md), [Seguridad](.github/SECURITY.md) y el [Código de Conducta](.github/CODE_OF_CONDUCT.md).

<a id="code-signing-policy"></a>

<br>

## Política de firma de código

Consulta los [detalles de firma y notarización por plataforma](docs/code-signing.md).

<a id="license"></a>

<br>

## Licencia

El runtime local, la CLI, el servidor MCP, los tipos compartidos y los plugins usan [Apache-2.0](LICENSE). La aplicación de escritorio y su frontend usan [AGPL-3.0-only](app/LICENSE); si ejecutas una versión modificada como servicio de red, debes ofrecer su código fuente a los usuarios.

<a id="acknowledgments"></a>

<br>

## Linaje y proyectos afines

Wenlan toma su nombre del Pabellón Wenlan y continúa las tradiciones de LLM-wiki y agent-memory: [la nota LLM-wiki de Karpathy](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f), [la propuesta de Rohitg00](https://gist.github.com/rohitg00/2067ab416f7bbe447c1977edaaa681e2) y [nashsu/llm_wiki](https://github.com/nashsu/llm_wiki). Para documentar código, el proyecto más afín es [OpenWiki](https://github.com/langchain-ai/openwiki); la pull request diaria de Wenlan sigue su patrón.
