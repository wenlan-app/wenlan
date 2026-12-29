<!-- README_SYNC: source=README.md sha256=40252ee44a31575a632229ad4eaf0a708a8a316648d099b1fa8f78d57e9f7486 -->

<p align="center">
  <picture>
    <source media="(max-width: 600px)" srcset="../assets/readme-banner-es-ES-mobile.png">
    <img src="../assets/readme-banner-es-ES.png" alt="Wenlan: Un cerebro para ti, tu equipo y tus agentes." width="100%">
  </picture>
</p>

<p align="center">
  <strong>Díselo a un agente y los demás también lo saben.</strong><br>
  Recuerda tus decisiones, mantiene los documentos al día con fuentes y lleva reglas y skills a tus agentes.
</p>

<p align="center">
  <a href="../../README.md">English</a> | <a href="./README.zh-Hans.md">简体中文</a> | <a href="./README.zh-Hant.md">繁體中文</a> | Español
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
  <img src="../assets/readme-demo.png" alt="En Claude Code se guarda una prueba gratuita de 30 días y su motivo. Después, Codex añade la prueba al plan de lanzamiento. La página Launch plan de Wenlan indica que Codex la cambió hoy, y al pasar el cursor sobre la cita se ve la memoria que guardó Claude Code, marcada como source checked. El menú cambia entre Private y un equipo." width="100%">
</p>
<p align="center">Pantalla real de Wenlan con datos de ejemplo. El texto del terminal procede de ejecuciones reales de Claude Code y Codex, abreviado.</p>

<a id="why-wenlan"></a>

## Por qué Wenlan

Claude Code no sabe lo que le dijiste a Codex. El agente de tu compañero no sabe ninguna de las dos cosas. Y tus documentos siguen mostrando la respuesta del mes pasado.

Wenlan es un cerebro compartido para ti, tu equipo y tus agentes de IA. Es una alternativa gratuita y de código abierto a Notion y Obsidian, con lo mejor de ambos: páginas que puedes compartir con un equipo, guardadas como archivos Markdown en tu ordenador.

Como una LLM wiki, convierte tus notas y lo que recuerdan tus agentes en páginas que citan sus fuentes. Úsalas desde el navegador, la app de escritorio, el terminal o una herramienta de IA.

- **Guarda una decisión una sola vez.** Díselo a Claude Code y Codex podrá encontrarla, usarla y citarla.
- **Define una regla o skill una sola vez.** Wenlan [la escribe en tus otras herramientas conectadas](https://wenlan.app/docs/rules-and-skills).
- **Las páginas se ponen al día juntas.** Pide a un agente que corrija una página y las demás pueden seguir mal. Cuando cambias una decisión, Wenlan cambia las frases que la contradicen en las páginas que la citan y deja el resto como estaba. Para eso hace falta el Steep automático; sin él, Wenlan marca esas páginas y tu herramienta de IA puede actualizarlas.
- **Confía en lo que lees.** Wenlan compara cada frase citada con su fuente y marca las coincidencias débiles.
- **Comparte lo que elijas.** Publica páginas, reglas y skills para tu equipo. Tus memorias personales se quedan contigo.

**Dile a Codex la nueva fecha y las páginas se ponen al día (18 s)**

https://github.com/user-attachments/assets/e4247c96-6946-49df-acd2-e3602854dc92

Pantallas reales de Wenlan con datos de ejemplo. La respuesta de Codex procede de una ejecución real de los mismos pasos.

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

¿Prefieres una app? [Descárgala para macOS, Windows o Linux](https://github.com/wenlan-app/wenlan/releases/latest). Te ofrece conectar tus herramientas de IA, incluido GitHub Copilot. Después, ve al paso 2.

1. Ejecuta un comando (requiere Node.js, sin clave de API). Instala Wenlan, conecta las herramientas de IA que encuentra y trae sus reglas y skills. Puedes [desinstalarlo más adelante](../setup-and-data.es-ES.md#backup-and-removal). En Codex, ejecuta `/hooks` una vez para confiar en los hooks de Wenlan.

   ```sh
   npx -y wenlan setup
   ```

2. Cuéntale algo a un agente y pregúntaselo a otro.

   > **Claude Code:** Guarda en Wenlan: publicamos los martes, cuando pasan las pruebas.

   > **Codex, más tarde:** Con la decisión que guardamos en Wenlan, redacta nuestra lista de control para publicar.

3. Ejecuta `wenlan open` para ver tu biblioteca en el navegador.

¿Usas Claude? Busca Wenlan en el directorio de plugins de Claude. Necesita la app de Wenlan abierta en tu ordenador, con el acceso web activado. ¿Ya lo tienes configurado en Claude Code? Ahí no lo necesitas.

Funciona con Claude Code, Codex, Cursor, GitHub Copilot, Gemini CLI y otras herramientas MCP: [guía de configuración](../setup-with-ai.md). [Otras formas de instalar](../setup-and-data.es-ES.md#installation).

<a id="how-it-compares"></a>

<br>

## ¿Por qué no usar Notion, Obsidian o un archivo de reglas?

- **Notion** encaja en toda una empresa que quiere una edición muy cuidada y bases de datos en un espacio alojado en la nube. Wenlan guarda las páginas como archivos en tu ordenador, y tus agentes de IA las leen, las actualizan y citan sus fuentes.
- **Obsidian** encaja con las notas que escribes y enlazas tú. Wenlan hace que tus agentes de IA ayuden a escribirlas y mantenerlas al día. ¿Ya tienes una bóveda? Wenlan puede seguirla.
- **Un archivo de reglas** basta para una herramienta en un repositorio. Wenlan ayuda cuando usas varias.

[Más comparaciones](https://wenlan.app/learn).

<a id="what-can-i-bring-in"></a>
<a id="sources-and-imports"></a>

<br>

## Qué puedes traer

- **Archivos y carpetas:** Markdown, texto, PDF con texto y DOCX. Impórtalos una vez o deja que Wenlan vigile la carpeta.
- **Obsidian y Logseq:** Wenlan sigue tu bóveda. Tus notas no se modifican salvo que lo permitas.
- **Enlaces web:** pega un enlace en una página y se convierte en una fuente.
- **Chats de IA:** archivos ZIP exportados de ChatGPT y Claude.
- **Gmail, Notion, Google Drive, Slack, GitHub:** tu herramienta de IA los lee y guarda lo importante, con un enlace.
- **Un repositorio de código:** tu herramienta de IA escribe [documentos vinculados al código](#code-repository-wiki).

[Guía de importación](../import-guide.md).

<a id="what-makes-wenlan-distinct"></a>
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

<br>

## Cómo se mantienen al día las páginas

Tu herramienta de IA convierte lo que aportas en páginas enlazadas y con fuentes. Wenlan recuerda qué fuentes cita cada página, así que sabe a qué páginas afecta un cambio.

**Steep** actualiza esas páginas juntas. Di a tu herramienta de IA «haz steep de mis páginas de Wenlan» y:

1. actualizará las páginas marcadas con sus fuentes actuales,
2. incorporará las notas nuevas a las páginas adecuadas o creará una página,
3. hará que Wenlan compruebe las citas antes de guardar una página.

Para que ocurra solo, activa Steep automático y elige un modelo local o en la nube. Trabaja mientras tu ordenador está inactivo y también puede fusionar memorias repetidas escritas por la IA.

- **Una coincidencia no es una prueba:** La comprobación compara palabras. Wenlan rechaza una página escrita por IA cuando la mayoría de sus citas no coincide.
- **Una respuesta, no dos:** Cuando las notas propias de Claude Code o Codex contradicen una memoria guardada, Wenlan puede dejar de usar esa memoria hasta que elijas la correcta.
- **Tú decides:** Bloquea una página y todos los cambios de la IA en ella esperarán tu aprobación. Algunas actualizaciones de las páginas que escribiste también esperan. Puedes restaurar cualquier versión anterior de una página y ejecutar `wenlan activity` para ver qué herramienta cambió qué.
- **Las decisiones vuelven solas:** Vincula una carpeta a un Space, tu área para un proyecto. Codex, y Claude Code con el [plugin de Wenlan](../setup-with-ai.md#claude-code), recibirán las memorias guardadas que coincidan claramente con tu mensaje.

[Cómo funciona](../steep.md).

<a id="team"></a>

<br>

## En equipo

- **Tu propio servidor:** Monta un servidor de Wenlan en un ordenador que controles.
- **Páginas:** Tus compañeros leen las páginas publicadas en Wenlan o desde sus propias herramientas de IA con una invitación de solo lectura.
- **Reglas y skills:** El propietario puede compartir reglas y skills de texto con todos, y los miembros pueden proponer cambios para su revisión. Una herramienta de IA puede ignorar una regla escrita, así que usa los permisos del repositorio para controlar el acceso.

[Guía del servidor de equipo](../team-server.md).

**Comparte una página con un compañero (23 s)**

https://github.com/user-attachments/assets/e4ffeaeb-a919-4990-ab8b-50d7c3dd1758

Pantallas reales de Wenlan con datos de ejemplo.

<a id="code-repository-wiki"></a>
<a id="a-wiki-for-your-code-repository"></a>

<br>

## Documentación para tu repositorio de código

```sh
cd your-repo
wenlan init
```

Tu herramienta de IA escribe un resumen general y una página por cada parte, y enlaza las frases clave con el código que las respalda. Cuando el código cambia, ves qué frases conviene revisar. Puedes publicar las actualizaciones como una pull request, que también corrige frases de tus documentos existentes que ya no coinciden con el código. Se conservan tus propias ediciones en el repositorio, y las páginas que citan tus memorias privadas quedan fuera.

<a id="models-and-privacy"></a>
<a id="data-and-privacy"></a>

<br>

## Datos y privacidad

- Tu biblioteca está en tu ordenador. Las páginas son archivos Markdown.
- Una herramienta de IA en la nube puede enviar a su proveedor lo que lee de Wenlan, como cualquier archivo que lee.
- Un servidor de equipo solo recibe lo que compartes con él. Lee una página antes de compartirla.
- **Steep automático** está desactivado en las instalaciones nuevas. Si lo activas, Wenlan también lee tus conversaciones con Claude Code y Codex, y guarda los puntos clave como memorias. Cualquier modelo en la nube que elijas recibe el texto con el que trabaja. Anthropic recibe texto de esas conversaciones y de las notas propias de tus herramientas de IA, a través de tu modelo de Anthropic o del Claude Code que tengas instalado. En un Mac o Linux que nunca tuvo Claude Code, puede hacerlo tu Codex con la sesión iniciada, y entonces OpenAI recibe ese texto. `wenlan steep disable` lo desactiva.
- **Las notas propias de tus herramientas de IA.** Wenlan lee las notas que Claude Code y Codex guardan en este ordenador, nunca las cambia, y guarda lo que vale la pena como memorias privadas. Con Steep automático activado y una de esas opciones configurada, su proveedor las recibe como se explica arriba. Si no, las lee tu próxima conversación con Claude Code o Codex, así que las recibe el proveedor de esa herramienta, incluidas las notas que escribió la otra. `wenlan sources ai-memory stop` lo desactiva.
- Cuando traspasas un trabajo, Wenlan puede añadirle mensajes posteriores de esa conversación, incluso con Steep automático desactivado.
- Las estadísticas de uso están desactivadas por defecto.
- **Web access (experimental)** permite que apps web de IA como Claude o ChatGPT usen tu biblioteca a través de un servicio de retransmisión. Está desactivado hasta que lo actives. Una app a la que permites escribir también guarda una decisión que tomas en su chat, con tus palabras, te lo dice en una línea y la retira si se lo pides.

[Detalles de privacidad](../PRIVACY.md) · [Copias de seguridad y desinstalación](../setup-and-data.es-ES.md#backup-and-removal)

<a id="what-wenlan-is-not"></a>
<a id="retrieval"></a>
<a id="retrieval-across-words-meaning-and-connections"></a>
<a id="architecture"></a>

<br>

## Para lectores técnicos

Escrito en Rust, con una app de escritorio en Tauri y React. La app, la CLI y el servidor MCP comparten un servicio local. La búsqueda combina palabras exactas (SQLite FTS5) y significado (embeddings locales), y no necesita clave de API. [Recuperación, evidencia y modelos](../technical-foundations.md).

<a id="evaluation"></a>

Recuperación en LongMemEval. Mide si se encuentra el conocimiento guardado correcto, no la calidad de las respuestas de la IA. [Método](../eval/README.md).

<!-- EVAL_SNAPSHOT_START -->
| Benchmark | Recall@5 | MRR | NDCG@10 |
|---|---:|---:|---:|
| LME_Oracle (500 Q) | 93.6% | 0.857 | 0.883 |
| LME_S (deep, 90 Q) | 87.7% | 0.815 | 0.822 |
<!-- EVAL_SNAPSHOT_END -->

<a id="learn-more"></a>
<a id="whats-new"></a>
<a id="offline-queue-outbox"></a>
<a id="cola-offline-outbox"></a>

<br>

## Más información

[Documentación](../README.md) · [Novedades](../../CHANGELOG.md) · [Informar de un problema](https://wenlan.app/docs/diagnostics-and-issue-reports) · [Discord](https://discord.gg/nmzVTTU3HG) · [Contribuir](../../.github/CONTRIBUTING.md) · [Seguridad](../../.github/SECURITY.md) · [Código de conducta](../../.github/CODE_OF_CONDUCT.md)

<a id="code-signing-policy"></a>

[Firma de código](../code-signing.md)

<a id="license"></a>

<br>

## Licencia

El runtime local, la CLI, el servidor MCP, los tipos compartidos y los plugins usan [Apache-2.0](../../LICENSE). La app de escritorio y su frontend usan [AGPL-3.0-only](../../app/LICENSE).

<a id="acknowledgments"></a>

Wenlan toma su nombre del pabellón Wenlan. Se basa en la [nota LLM-wiki de Karpathy](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f), la [propuesta de Rohitg00](https://gist.github.com/rohitg00/2067ab416f7bbe447c1977edaaa681e2) y [nashsu/llm_wiki](https://github.com/nashsu/llm_wiki). Su documentación de código sigue a [OpenWiki](https://github.com/langchain-ai/openwiki).
