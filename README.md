# SlimePDF

Lector y editor de PDF para Windows escrito en Rust, con iconos y colores propios (paleta
guinda del logo).

Todo está explicado para que cualquiera pueda estudiar el código: qué hay en cada archivo,
qué está hecho, cómo y con qué precauciones. Es un proyecto transparente.

## Descargar

Descarga el `.zip` de la última versión en
[Releases](https://github.com/Doradoss/SlimePDF/releases/latest), descomprímelo y abre
`SlimePDF.exe` (debe quedar junto a `pdfium.dll`). No necesita instalación.

SlimePDF avisa al arrancar cuando hay una versión nueva; la versión instalada se ve en
**Preferencias → General** y en **Acerca de**. Todas las funciones y dónde encontrarlas
están en [FUNCIONES.md](FUNCIONES.md).

## Compilar y probar

```bash
cargo build --release
```

- El ejecutable queda en `target/release/SlimePDF.exe` y **necesita `pdfium.dll` al lado**
  (está en `pdfium/`). La carpeta `release/` (fuera del repositorio) es la copia de prueba:
  tras compilar se copia ahí el `.exe` (y la DLL si cambió).
- PDFium es la compilación `chromium/8125` de `bblanchon/pdfium-binaries`; debe coincidir con
  la característica `pdfium_latest` de `pdfium-render 0.9.5`.

### Publicar una versión nueva

1. Subir el número en `Cargo.toml` (`version = "1.2.0"`) y compilar.
2. Crear en GitHub una *release* con la etiqueta `v1.2.0` y adjuntar un `.zip` con
   `SlimePDF.exe`, `pdfium.dll` y la carpeta `licencias/`.
3. Los programas instalados la detectan al arrancar (`src/update.rs` consulta
   `api.github.com/repos/Doradoss/SlimePDF/releases/latest`) y ofrecen descargarla, dejarlo
   para más tarde u omitir esa versión. `SlimePDF.exe --checkupdate` hace la consulta desde la
   línea de órdenes.

### Pruebas automáticas

La app tiene ganchos de prueba por línea de comandos: abren la ventana, ejecutan acciones y
guardan una captura, así que casi toda la verificación se puede automatizar con ellos.

| Orden | Qué hace |
|---|---|
| `SlimePDF.exe --selftest <carpeta>` | Prueba el motor sin ventana: imagen→PDF, pegar, girar, eliminar, deshacer, combinar. |
| `SlimePDF.exe --edittest <carpeta> <pdf> [--blocks] [--extras] [--edit <clave> <buscar> <reemplazar>]…` | Prueba la edición de contenido sobre un PDF real y deja PNG del resultado. |
| `SlimePDF.exe --screenshot <png> [--theme dark\|light] [--lang es\|en] [--do <acción>]… [archivos]` | Abre la ventana, ejecuta acciones, guarda una captura a los 90 fotogramas y sale. Escribe además `<png>.txt` con los tiempos por fotograma. |
| `SlimePDF.exe --script <guion.txt> [archivos]` | Con la ventana **oculta**, mete los mismos sucesos que el ratón y el teclado y saca capturas por el camino. Deja `<guion>.log`. No guarda ajustes ni recientes, ni toca el portapapeles. |
| `--volatile` | No guarda ajustes ni recientes (para medir memoria sin ensuciar los del usuario). |

Las acciones de `--do` están en `App::handle_test` (`src/app.rs`): `editall`, `props`,
`search`, `prefs`, `filemenu`, `docprops`, `maximize`, `home`, `organize`, `comment`,
`copypaste`, `fitpage`, `deepzoom`, `zoomtest`, `scroll`, `seltext`, `highlight`, `selarea`,
`marktool`, `markmenu`, `crop`, `confirmexit`, `addtext` (+ `addcommit`), `editline`
(+ `editenter`, `editend`, `editbs`, `editsel`, `editselkeep`, `editfmt`, `editmove`,
`editcommit`). Las de `editline` escriben además `<png sin extensión>.edit.txt` con el
resultado de cada paso.

El proceso de la ventana no tiene consola (`windows_subsystem = "windows"`): para ver `stderr`
hay que redirigirlo a un archivo. `SLIMEPDF_DEBUG=<archivo>` anota las causas de repintado. Otros ganchos: `--edittest … --page N
--runs` (analiza la página N y lista los tramos de cada línea), `SLIME_EDIT_AT=página,x,y`
(dónde hace clic `editline`), `editresize` (+ `SLIME_RESIZE`, `SLIME_RESIZE_LEFT`),
`seldrag`, `markedit`, `markedit2`, `marknote`, `noteadd` (+ `notereply`, `noteclose`),
`sidecomments`, `imgselect` (+ `SLIME_IMG_PAGE`, `imgedit`, `imgmove`, `imgdelete`) y `SLIME_TEST_HOLD=1` (no cerrar tras la captura).

`--sizetest <pdf>` encoge y agranda cada párrafo y comprueba que no se parte ni pierde letras.

**Guiones de interacción** (`src/script.rs`, la forma recomendada de probar algo nuevo). Una orden
por línea; los puntos van en pantalla (`400,300`) o en una página (`p0:120,300`, en puntos
con el origen arriba a la izquierda):

```text
press Comentar
press Formas
press Elipse
drag p0:330,600 p0:430,660
key Escape
dump
shot C:\ruta\captura.png
save C:\ruta\resultado.pdf
```

`press RÓTULO` pulsa el botón, la pestaña o la entrada de menú **de verdad**, por su sitio en
pantalla (los componentes de `widgets.rs` lo apuntan en `SEEN`); si no está, lo dice el registro.
`cmd ORDEN` y `tool FORMA` lanzan la orden interna **sin pasar por la interfaz**: van bien para
preparar una prueba, pero no demuestran que el botón esté conectado. `dump` escribe el aviso, la
herramienta activa y las formas, campos y enlaces del documento. No pulses botones que abran
diálogos de archivos de Windows: con la ventana oculta nadie puede cerrarlos.

## Arquitectura

```
winit (ventana sin marco) ── egui (interfaz) ── rasterizador por CPU ── softbuffer
                                   │
                    app.rs (estado + órdenes Cmd)
                                   │
        engine.rs (PDFium: ver, páginas, anotaciones)   pdfedit.rs (lopdf: editar contenido)
```

- **Sin GPU.** La interfaz se dibuja por CPU. Con OpenGL el controlador gráfico cargaba
  ~140 MB; con wgpu, 200–450 MB. Ahora la app usa unos 30–45 MB y 0 % de CPU en reposo.
- **Todas las acciones son un `Cmd`.** La interfaz solo empuja órdenes a `App::cmds`; se
  ejecutan al final del fotograma en `App::run`. Así se evitan préstamos cruzados.
- **Dos motores PDF con papeles distintos:**
  - *PDFium* (`pdfium-render`) dibuja, extrae texto, busca, copia páginas entre documentos y
    crea anotaciones (resaltado, subrayado…).
  - *lopdf* edita el contenido de las páginas (texto, borrador, recorte). **No se usa PDFium
    para modificar contenido**: al regenerar una página reescribe todo su flujo y pierde el
    espaciado entre palabras (en muchos PDF los espacios son desplazamientos `TJ`, no
    caracteres). Ese era el fallo de «desaparecen los espacios» de otros editores.
- **Deshacer** guarda copias completas de los bytes del documento (límite 512 MB).

## Archivos de `src/`

| Archivo | Contenido |
|---|---|
| `main.rs` | Argumentos, `--selftest`, `--edittest` y arranque. `svg_image` convierte los logos SVG. |
| `shell.rs` | Ventana winit sin decoración, bucle de eventos, pintado por CPU, límite de fotogramas, y omisión del pintado cuando el fotograma es idéntico al anterior (`frame_hash`). |
| `app.rs` | `App` (estado global), `DocView` (estado por documento), `Cmd` y `App::run`, atajos de teclado, `Format` (formato de texto y marcas), `handle_test`. |
| `engine.rs` | `Doc` (documento PDFium + bytes + deshacer), render de página y de región, texto, búsqueda, operaciones de páginas, imagen→PDF, anotaciones de marcado, métricas de fuentes estándar, geometría de edición (`EditGeom`). |
| `pdfedit.rs` | Intérprete del flujo de contenido y editor quirúrgico (ver abajo). |
| `editing.rs` | Sesión de edición de texto en el sitio (`EditSession`): teclas, selección, formato de la selección, alinear, interlineado y mover párrafos. |
| `ocr.rs` | OCR con el motor de Windows (`Windows.Media.Ocr`): reconocimiento en otro hilo, diálogo, avance y paso del resultado a coordenadas del PDF. |
| `notes.rs` | Notas adhesivas y comentarios de marcas con lopdf: listar (con sus respuestas `/IRT`), crear con icono propio (`/AP`), escribir, responder, cambiar color, mover y borrar. El índice de una nota es su posición en `/Annots` (el mismo que usa PDFium). |
| `objects.rs` | Capa del visor para notas e imágenes (`layer`): globo al pasar el ratón, seleccionar, doble clic para abrir la nota, arrastrar notas, ventana de la nota con respuestas y colores, barra vertical de la imagen seleccionada y, en «Editar todo», mover/escalar/eliminar imágenes. |
| `shapes.rs` | Formas, dibujos a mano, cuadros de texto, llamadas, sellos y medidas como anotaciones PDF estándar con su propio dibujo (`/AP`). Leer (`list`), escribir (`put`), geometría, y poner imágenes o firmas (`stamp`). |
| `scan.rs` | Páginas escaneadas: enderezar (giro y perspectiva), reconocer la fuente de cada palabra del OCR y borrar de la imagen las letras que pasan a texto. |
| `draw.rs` | Herramientas de dibujo en el visor: dibujar, seleccionar, tiradores, giro, goma, colocar sellos e imágenes, y los controles de aspecto del panel de Propiedades (`style_ui`). |
| `pagedecor.rs` | Marca de agua, fondo, encabezado y pie: flujos de contenido aparte, marcados con `/SlimeDecor` para poder quitarlos. |
| `doctools.rs` | Enlaces, marcadores, etiquetas y tamaño de página, aplanar, comprimir, quitar datos ocultos, censurar y cifrar/descifrar. |
| `forms.rs` | Campos de formulario: crear, rellenar, propiedades, y su capa en el visor. |
| `toolsui.rs` | Diálogos de esas herramientas (`Tool`), sus órdenes (`ToolCmd`) y los paneles de marcadores y campos. |
| `script.rs` | Guiones de prueba (`--script`). |
| `print.rs` | Imprimir (solo Windows, GDI): lista de impresoras, `DEVMODE` y diálogo de propiedades del controlador, composición de las hojas, vista previa y envío del trabajo en otro hilo. |
| `fonts.rs` | Fuentes instaladas en el sistema: lista (en segundo plano, con `fontdb`) y versión reducida de cada una para incrustarla en el PDF. |
| `viewer.rs` | Área central: páginas, zoom, desplazamiento propio, selección de texto y de zona, menús contextuales, barra flotante, cursor de edición. |
| `chrome.rs` | Barra de título con pestañas y botones de ventana, cinta de herramientas por pestaña (`ribbon_items`), menú Archivo, barra de estado. |
| `side.rs` | Barra de iconos izquierda, miniaturas (con arrastre y menú de páginas), búsqueda y panel de Propiedades contextual. |
| `home.rs` | Pantalla de inicio: abrir/crear y cinco grupos de herramientas (`groups()`) a la izquierda; a la derecha los recientes (pestañas Recientes, Destacados y Carpetas) o las tarjetas del grupo elegido. Algunas herramientas aún avisan «próxima versión». |
| `dialogs.rs` | Marco de los diálogos modales, confirmaciones, contraseña, acerca de y avisos (toast). |
| `panels.rs` | Contenido de Preferencias, Propiedades del documento y Recortar página. |
| `widgets.rs` | Componentes dibujados a mano (botones, pestañas, tarjetas, elementos de menú, `image_fast`). |
| `theme.rs` | Paleta clara/oscura, fuentes (Segoe UI del sistema + Phosphor para iconos) y estilo de egui. |
| `icons.rs` | Constantes de los iconos Phosphor (copiadas del crate `egui-phosphor`, licencia MIT). |
| `i18n.rs` | Idiomas: `tr("español", "inglés")`. Solo hay español e inglés. |
| `convert.rs` | Conversiones: analiza cada página en párrafos, títulos, tablas e imágenes (`analyze`) y escribe DOCX, XLSX, PPTX, HTML y Markdown a mano (ZIP + XML). Hacia PDF usa Office por PowerShell/COM, LibreOffice o Edge sin ventana. `SlimePDF.exe --convert <pdf> <salida.docx|xlsx|pptx|html|md>` y `--topdf <archivo|url> <salida.pdf>` lo prueban sin ventana; `SLIME_CONVERT_DEBUG=1` lista las líneas detectadas. |
| `update.rs` | Aviso de versiones nuevas: consulta por WinHTTP la última *release* de GitHub en otro hilo y compara números de versión. |
| `docx.rs` | PDF → Word con el aspecto del PDF: márgenes sacados del propio texto, párrafos con sus sangrías, alineación, interlineado y espacio antes, tabuladores, imágenes, tablas (la cuadrícula de `xlsx.rs`) y ecuaciones de Word. |
| `math.rs` | Ecuaciones: reconoce los caracteres matemáticos (Cambria Math, letras matemáticas de Unicode, fuentes de LaTeX), junta las líneas de cada ecuación por sus rayas de fracción y reconstruye fracciones, exponentes, subíndices, sumatorios y paréntesis grandes; las escribe en OMML (Word) o en una línea de texto (Excel). `SLIME_MATH_DEBUG=1` lista las líneas y rayas que ve. |
| `xlsx.rs` | PDF → Excel: saca las líneas y rellenos de la página, arma la cuadrícula de cada tabla (celdas combinadas donde falta una línea), mete el texto en sus celdas y escribe el XLSX con estilos, celdas combinadas y formatos de número. Con «una hoja» quita lo que se repite en cada página. `SLIME_XLSX_SHEETS=1` (una hoja por página) y `SLIME_OCR=1` cambian las opciones de `--convert`. |
| `convscreen.rs` | Pantalla «PDF a…»: el archivo, las opciones (OCR, diseño de Excel) y el botón de convertir. |
| `merge.rs` | Pantalla «Unir PDF»: tarjetas arrastrables, vista ampliada, girar y quitar, y la unión final. |
| `settings.rs` | Preferencias y recientes en `%APPDATA%\SlimePDF\settings.json`. |

Otros: `build.rs` genera el icono del `.exe` desde `assets/icono-claro.svg`; `assets/` tiene
los logos y las fuentes de iconos; `pdfium/` la DLL y su licencia.

## Qué está hecho

- **Abrir** PDF (también con contraseña) e imágenes (se convierten a PDF), arrastrar archivos,
  varios documentos en pestañas, recientes/destacados/carpetas recientes.
- **Crear**: desde imágenes, en blanco, combinando archivos.
- **Ver**: vista continua, una página o dos páginas, zoom de 10 % a 6400 %, ajustar a ancho/página, mano, pantalla
  completa, búsqueda con resaltado.
- **Páginas**: copiar/cortar/pegar entre documentos, eliminar, girar, insertar, reemplazar,
  extraer, reordenar arrastrando, exportar como imagen o texto.
- **Seleccionar**: texto (copiar, resaltar, subrayar, tachar, ondulado) o una zona
  rectangular movible y redimensionable (borrar contenido, guardar como imagen, recortar).
- **Editar todo**: edición de texto en el sitio por párrafos, con cursor, flechas, Intro
  (parte la línea o crea una nueva), Retroceso/Supr (une líneas) y Ctrl+Z dentro de la sesión.
  Selección arrastrando, con Mayús+flechas, doble clic (palabra) o Ctrl+A (párrafo); se
  puede borrar, sobrescribir, copiar, cortar y pegar. Los párrafos se mueven arrastrándolos
  por el borde.
- **Añadir texto** con fuente, tamaño, negrita, cursiva, subrayado, tachado y color; el cuadro
  se mueve con su asa antes de confirmarlo y, ya escrito, es un párrafo más (editable y movible).
- **Panel de Propiedades del texto**: fuente (las 3 estándar más todas las TrueType del
  sistema), tamaño, color, negrita, cursiva, subrayado, tachado, super/subíndice, alineación,
  interlineado y espacio entre caracteres. Con texto seleccionado se aplica a la selección;
  sin selección, a lo que se escriba después (alineación e interlineado son del párrafo).
- **Girar y mover bloques**: el párrafo activo tiene un asa circular encima para girarlo
  (`Editor::rotate_lines`: cada tramo recibe su propia matriz `Tm` y después se restaura la
  matriz de línea). Al mover un bloque se dibujan guías a lo ancho y alto de la página y se
  pega a los bordes de los demás bloques (Alt lo desactiva).
- **Imprimir** (Ctrl+P): impresora, propiedades del controlador, grises, caras, papel (o el
  tamaño de cada página del documento), copias, calidad (72–600 ppp), orientación, intervalo,
  pares/impares, orden inverso, contenido (documento, comentarios, formularios), marcas de
  corte y vista previa por hojas. Cuatro modos (`Settings::mode`): **Tamaño** (ajustar, real o
  escala, con giro y centrado automáticos), **Póster** (la página ampliada se reparte en
  varias hojas, con solape, marcas y rótulos), **Múltiple** (2–16 páginas por hoja o cuadrícula
  propia, con cuatro órdenes) y **Folleto** (imposición para doblar, por ambas caras o solo
  anverso/reverso, encuadernado a izquierda o derecha).
  - La composición es común a la vista previa y al envío: `Settings::sheets` reparte las
    páginas en hojas (`Sheet`: orientación, papel y páginas) y `Settings::place` dice dónde va
    cada una (`Layout`). La orientación es la **del papel**; «girar automáticamente» gira el
    contenido 90° a la izquierda (`Item::rot`) cuando así aprovecha mejor la hoja o su celda.
  - Por defecto la impresión es **vectorial**: `RawDoc` llama a `FPDF_RenderPage` de
    `pdfium.dll` directamente (`pdfium-render` no lo expone) y PDFium dibuja la página con
    órdenes de GDI. Con «Imprimir como imagen» (o sin el documento) las páginas van como
    imagen por franjas (`draw_item`), solo la parte que cae en la zona imprimible.
  - El trabajo se imprime en **otro proceso** (`spawn_job` → este mismo programa con
    `--printjob`): las llamadas directas a PDFium no pasan por el cerrojo de `pdfium-render`
    y no deben coincidir con el dibujo de la ventana.
  - El papel por defecto es A4 y se recuerda la última impresora elegida
    (`settings.last_printer`); si no está instalada, sale la predeterminada de Windows.
  - «Tamaño del archivo de origen» pide el papel de cada página: el normalizado si coincide
    (`paper_of`) o uno a medida (`DMPAPER_USER`); el controlador puede no aceptarlo, y entonces
    la página se ajusta al papel que dé.
  - Todo lo que toca al controlador (consultas, diálogo de propiedades y envío) pasa por un
    único hilo permanente (`on_printer_thread`, respuestas en `Msg`): cargar un controlador de
    red tarda segundos y, con un hilo nuevo por consulta, el «Microsoft IPP Class Driver»
    dejaba colgado para siempre el diálogo de propiedades al terminar el hilo de la primera
    consulta.
  - Para probar sin gastar papel: `--do print --do printjob` imprime a un archivo con
    «Microsoft Print to PDF». Variantes (se combinan con las dos anteriores): `printland`,
    `printsrc`, `printposter`, `printmulti`, `printbooklet`, `printmarks`, `printimage`,
    `printspawn` (por el proceso auxiliar), `printsheetN` (hoja de la vista previa) y
    `printend` (lleva los ajustes al final para la captura).
- **OCR**: reconoce páginas escaneadas con los idiomas de OCR instalados en Windows y escribe
  el resultado con `Editor::add_ocr` en uno de tres modos: capa de texto invisible (buscar,
  seleccionar y copiar), texto editable (`Editor::add_styled`) o solo texto. Para el editable,
  `scan::style` dibuja cada palabra con unas 25 familias instaladas y se queda con la que más se
  parece; saca también negrita, cursiva, tamaño, color, línea base y subrayado, y corrige
  confusiones como «1» por «/» en las fechas. `scan::clean` borra esas letras de la imagen
  rellenando con el papel. Lo que no se parece a ninguna fuente (firmas, sellos, logotipos) se
  queda como imagen, con su texto invisible. Prueba sin ventana:
  `--ocrtest <carpeta> <pdf o imagen>` (con `SLIME_OCR_DEBUG=1`, las puntuaciones; `=2`, por
  palabra); con ventana: `--do ocr --do ocrgo`.
- **Enderezar** (`scan.rs`): mide la inclinación por la nitidez de las líneas de texto y, en una
  foto, también la perspectiva (inclinación por franjas y márgenes). Un escaneo se corrige en sus
  píxeles; una página con texto de verdad se gira sin convertirla en imagen.
- **Cambiar el tamaño de un párrafo**: antes se rodea su texto con la marca de contenido
  `/SlimeBlock <</N n>>`, para que siga siendo un solo cuadro aunque mezcle tamaños.
- **Notas**: clic derecho → «Añadir nota» (o la herramienta Nota de Comentar) pone una nota con
  icono; al pasar el ratón se ve autor y texto; doble clic abre su ventana para escribir,
  responder, cambiar el color o eliminarla; se mueve arrastrando el icono. Doble clic en una
  marca abre su comentario igual. «Comentarios y notas» (Inicio) abre el panel con todas.
  Las respuestas son notas ocultas enlazadas con `/IRT` (el estándar PDF para respuestas).
- **Imágenes**: clic en una imagen la selecciona y muestra su barra (copiar, guardar…). En
  «Editar todo» se mueve arrastrándola, se escala con sus tiradores (las esquinas conservan la
  proporción) y se borra con Supr (`Editor::transform_image`/`delete_image`). Si la imagen está
  recortada a su caja (`re W n`), se transforma el grupo entero para que no quede fuera del recorte.
- **Marcas** (resaltar, subrayar, tachar, ondulado): el botón de la barra abre la paleta de
  color y opacidad. Una marca se selecciona con un clic (la recién hecha queda seleccionada):
  sale un minimenú (colores, comentario, copiar el texto, eliminar) y el panel de Propiedades
  cambia su color, opacidad y comentario (`MarkSel`, `engine::marks`/`recolor_mark`). El color
  de una anotación ya dibujada se lee de su dibujo (`objects()`), nunca con `stroke_color()`:
  eso hace fallar a PDFium.
- **Recortar página** (caja de recorte) con márgenes, intervalo de páginas y vista previa.
- **Propiedades** del documento, **Preferencias** (tema, idioma, zoom y herramienta por defecto).

- **Formas** (`shapes.rs`, `draw.rs`): rectángulo, flecha, línea, elipse, líneas conectadas, nube,
  polígono, marca de verificación, aspa, triángulo, cruz, flecha doblada y bocadillo; lápiz y
  goma; cuadro de texto, llamada, sellos (con o sin fecha, o desde una imagen), firma dibujada y
  medida. Se mueven, escalan, giran, copian, comentan y cambian de color, relleno, opacidad,
  grosor, trazo y puntas. La geometría se guarda en coordenadas de la página **tal como se ve**
  (`/SlimeKind`, `/SlimePts`, `/SlimeRot`) y se convierte con `PageInfo::to_pdf`/`to_disp`. Las que
  hicieron otros programas se leen de sus claves estándar.
- **Formularios**: crear campos (texto, casilla, opción, desplegable, lista, fecha y firma) con la
  pestaña Formulario abierta; con cualquier otra pestaña, se rellenan.
- **Páginas y documento**: marca de agua, fondo, encabezado/pie y numeración Bates; enlaces;
  marcadores; dividir; tamaño de página; etiquetas; comprimir; aplanar; quitar datos ocultos.
- **Proteger**: contraseña con AES-256 (`Doc::protect`, **se aplica al guardar**) y censura.
- **Imágenes nuevas**: añadir, reemplazar y recortar; OCR de una zona o de una imagen.

**Límites que conviene saber**

- La **censura** convierte en imagen (200 ppp) la página afectada y deja como texto invisible solo
  lo que queda fuera de las zonas: lo tapado desaparece de verdad, pero esa página deja de ser
  vectorial.
- Cuadros de texto y campos solo escriben caracteres latinos (WinAnsi, Helvetica).
- La firma es un dibujo; no es una firma digital con certificado.
- Los sellos y firmas no se copian con Ctrl+C.

**Pendiente** (los botones existen y muestran «próxima versión», orden `Cmd::Soon`): PDF/A, Epub y
RTF, por lotes, comparar, capturar, escanear, reparar, crear desde el portapapeles, cajas de
página, reconocer formulario, botón de formulario, importar/exportar sus datos, firma digital y
su validación, y los paneles de adjuntos, capas y firmas.

## Cómo funciona la edición de contenido (`pdfedit.rs`)

Es la parte más delicada. La regla es **no tocar nada que no haga falta y comprobar después**.

1. `Interp` ejecuta el flujo de contenido operador a operador (matrices `cm`/`Tm`/`Td`, estado
   de texto, `q`/`Q`) y produce `Run` (un operador `Tj`/`TJ` con sus glifos y desplazamientos)
   y `Shape` (trazados e imágenes con su caja).
2. `build_lines` agrupa tramos en líneas y `build_blocks` en párrafos (mismo interlineado).
3. Cada operación reescribe solo los operadores afectados y llama a `fix_positions`, que vuelve
   a simular la página y corrige los operadores de posición para que cada tramo quede donde
   debe (los de la misma línea se desplazan; el resto no se mueve).
4. `edit_line` verifica al final que la línea dice exactamente lo pedido; si no, devuelve
   error y **no se escribe nada**.

Operaciones: `edit_line`, `restyle_line`, `split_line`, `join_line`, `new_line_text`,
`clear_line`, `shift_lines`, `move_lines`, `erase`, `add_text`, `set_crop`, `adopt_page`.

El formato del texto nuevo va en `TextStyle` (todo opcional: lo que es `None` se hereda del
texto de al lado). El trozo con formato se escribe como un tramo aparte (`fill_mid` +
`styled_ops`) que cambia fuente/tamaño/color/`Tc`/`Ts` y luego **restaura** el estado del tramo
original; por eso el intérprete recuerda el color de relleno vigente (`Run::fill`).

- **Fuentes del sistema** (`FontSpec::embed`): se incrustan como TrueType simple con
  codificación WinAnsi. `fonts.rs` reduce el archivo a los glifos WinAnsi, reescribe `cmap`
  (formato 4) y `loca`/`glyf`, y descarta las tablas que no hacen falta. Solo `.ttf`/`.ttc`
  con contornos TrueType; las de símbolos se rechazan (`nofont`).
- **Subrayado y tachado** son rectángulos dibujados al final del contenido (`Decor`), en
  coordenadas de página: no siguen al texto si después se mueve o se edita.
- **Índices de línea**: mover, alinear o cambiar formato no reordena los operadores, así que
  los índices de `PageModel::lines` se conservan; al borrar, partir o unir sí cambian y la
  sesión vuelve a buscar su línea con `EditGeom::find_line(base, comienzo)`.
- Varias operaciones seguidas de la sesión se funden en un solo paso de deshacer con
  `Doc::squash_undo`.

### Precauciones que no hay que romper

- **Fuentes incrustadas en subconjunto.** Solo contienen los glifos que el documento ya usa.
  Para texto nuevo solo se reutilizan códigos que la página ya dibuja con esa fuente
  (`used`); si falta algún carácter, el trozo insertado se escribe con una fuente estándar
  parecida (`standard_name`) y se avisa al usuario. Nunca se deja un hueco.
- **Espacios.** Un `TJ` con desplazamiento ≤ −160 milésimas se trata como espacio
  (`SPACE_KERN`). Los espacios nuevos se escriben como desplazamiento si la fuente no tiene
  glifo de espacio.
- **Huecos grandes** (≤ −1500): absorben el cambio de anchura para que el texto alineado a la
  derecha no se mueva.
- **Glifos sin carácter conocido** (símbolos matemáticos sin `ToUnicode`) se representan como
  `▯` (`UNKNOWN`): se conservan, miden y mueven, pero no se pueden escribir.
- **Borrador.** Los glifos que caen enteros en la zona se sustituyen por un desplazamiento del
  mismo ancho (el resto no se mueve); lo que queda a medias se oculta envolviendo el contenido
  en un recorte par-impar con un agujero del tamaño exacto. Ese contenido oculto sigue en el
  archivo: **no es una censura segura**.
- **No editable:** PDF cifrados, texto dentro de XObjects de formulario, fuentes Type3 y
  caracteres fuera de WinAnsi en texto nuevo.

### Sesión de edición en el sitio (`editing.rs`)

Al hacer clic en un párrafo se extrae esa página a un documento aparte (`Doc::single_page`).
Cada tecla se aplica a esa copia y es la copia lo que se dibuja, así que se ve el resultado
real con las fuentes del PDF y el coste no depende del tamaño del documento. Al terminar,
`Doc::adopt_page` copia el flujo de contenido (y las fuentes `SlimeF*` añadidas) a la página
original: un único paso de deshacer.

No hay reajuste automático de párrafo al escribir: una línea que crece se sale del margen y
los párrafos de debajo no se desplazan. Sí se puede **estirar el cuadro** del párrafo activo
con sus tiradores laterales (`Editor::reflow_block`): las palabras suben o bajan de línea sin
cambiar de tamaño, respetando los finales de párrafo. Lo que haya debajo no se aparta.

**Columnas.** Las tablas suelen escribir cada fila con un solo `TJ` y saltos enormes entre
celdas. `split_columns` (al leer la página, en `Editor::model`) parte esos operadores por los
huecos de 2 em o más (`COLUMN_KERN`) y fija cada trozo en su sitio, así cada celda es una
línea editable; el cambio solo se escribe con la primera edición de la página. Los tramos de
letra pequeña dentro de una línea (sub/superíndices) se recuadran aparte (`EditGeom::minis`).

## Detalles de la interfaz que conviene conocer

- **egui 0.37** cambió muchas APIs respecto a versiones anteriores (`Panel::top(..).show(ui)`,
  `Frame::new()`, `ui.scope_id()`, `Popup::menu`, `Id::unique`). Ante la duda, mirar el código
  fuente en `~/.cargo/registry/src`.
- **Rasterizador** (`hdrshot-egui-backend`, se importa como `egui_software_backend`): es una
  adaptación de `egui_software_backend 0.0.3` a egui 0.37. Tiene dos trampas:
  - Solo reconoce un rectángulo si la malla tiene más de 6 índices, y solo copia sin
    muestrear si la imagen no llega al borde de la textura. `widgets::image_fast` lo resuelve
    (triángulo extra sin área y recorte de la última fila/columna). Sin eso, desplazar la
    página baja de ~10 ms a ~37 ms por fotograma.
  - Descarta mallas de más de 8192 px: todo lo que se pinta sobre la página se recorta antes
    a la zona visible (`near`).
  - Se usa en modo directo (`with_caching(false)`); su caché recompone toda la pantalla.
- **Desplazamiento del visor**: es propio, no un `ScrollArea`. El de egui tiene una física de
  rebote que arrastraba la vista al crecer el contenido con el zoom. `anchored` calcula el
  desplazamiento que mantiene fijo el punto bajo el cursor; `--do zoomtest` lo comprueba.
- **Zoom alto**: hasta 4 MP la página se dibuja entera; por encima, una base a baja resolución
  más un recorte nítido de la zona visible (`Doc::render_region`).
- **Fluidez**: el fotograma se pinta en `about_to_wait`, no con `request_redraw` (WM_PAINT
  llega el último y con el ratón en movimiento se retrasa), con 4 ms mínimos entre dos.
- **Barra de título**: la ventana no tiene marco. `tab_strip` arrastra la ventana y
  `App::window_frame` permite redimensionar desde los bordes.
- **Anotaciones**: PDFium espera los vértices de `QuadPoints` en el orden arriba-izq,
  arriba-der, abajo-izq, abajo-der, y hay que fijar el rectángulo de la anotación o la recorta.
- **Diálogos de archivo** (`rfd`): se crean con `App::file_dialog()` para que queden ligados a
  la ventana y la bloqueen.

## Convenciones

- Código y comentarios en español; los comentarios explican el porqué.
- Textos de interfaz siempre con `tr("español", "inglés")`.
- Los archivos fuente son UTF-8 sin BOM. **No reescribirlos con `Get-Content`/`Set-Content` de
  Windows PowerShell 5.1**: estropea los acentos.
- Nada de inicio de sesión, anuncios, nube ni funciones de IA.
- Tras cada cambio visible: compilar, capturar con `--screenshot`, mirar el PNG y copiar el
  `.exe` a `release/`.

## Licencia

© 2026 Doradoss. Todos los derechos reservados. El código se publica para que se
pueda leer y estudiar, pero no se puede reutilizar ni redistribuir sin permiso.

Componentes de terceros, con sus propias licencias: PDFium (`pdfium/LICENSE-pdfium.txt`) e
iconos Phosphor (`assets/fonts/LICENSE-phosphor.txt`).
