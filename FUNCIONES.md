# Funciones de SlimePDF y dónde encontrarlas

Mapa de todo lo que tiene la aplicación, pantalla por pantalla. SlimePDF es un proyecto
transparente: cualquiera puede ver qué hace cada botón y dónde está, y estudiar el código a
partir de aquí. Los detalles técnicos están en `README.md`.

- ✅ funciona · 🔜 el botón existe pero avisa «Disponible en una próxima versión»
- Ruta = dónde hacer clic. «Cinta» es la barra de botones bajo las pestañas Inicio, Editar, Comentar…

---

## 1. Pantalla de inicio (sin documentos abiertos, o icono de SlimePDF arriba a la izquierda)

Código: `src/home.rs`.

| Función | Dónde | Estado |
|---|---|---|
| Abrir PDF o imagen | Botón **Abrir PDF** (rosa, barra izquierda) · Ctrl+O · arrastrar archivos a la ventana | ✅ |
| Crear PDF desde imágenes | **Crear PDF ▾ → Desde imágenes…** | ✅ |
| Crear PDF combinando archivos (directo, sin pantalla de orden) | **Crear PDF ▾ → Combinando archivos…** | ✅ |
| PDF en blanco | **Crear PDF ▾ → PDF en blanco** · Ctrl+N | ✅ |
| Archivos recientes | **Inicio** (barra izquierda) → pestaña **Recientes** | ✅ |
| Destacados | **Inicio → Destacados** (estrella al pasar el ratón por un reciente) | ✅ |
| Carpetas recientes | **Inicio → Carpetas** | ✅ |
| Buscar un archivo reciente | Campo «Buscar un archivo» arriba a la derecha | ✅ |
| Vista lista / cuadrícula, limpiar recientes | Iconos junto al buscador | ✅ |
| Menú de un reciente (abrir, destacar, mostrar en carpeta, quitar) | Clic derecho sobre el archivo | ✅ |
| Preferencias | Abajo a la izquierda · Ctrl+K | ✅ |

### Grupos de herramientas (barra izquierda, bajo «HERRAMIENTAS»)

| Grupo | Herramientas | Estado |
|---|---|---|
| **Organizar** | **Unir PDF** (abre la pantalla de unir, ver §2) ✅ · Dividir ✅ · Ordenar páginas ✅ · Rotar ✅ · Números de página ✅ · Recortar ✅ | |
| **Convertir** | *Desde PDF:* Word ✅, Excel ✅, PowerPoint ✅, imagen ✅, PDF/A 🔜, Markdown ✅ · *A PDF:* Word ✅, Excel ✅, PowerPoint ✅, imagen ✅, página web ✅, escanear 🔜 (sin documento abierto, piden elegir el PDF) | |
| **Optimizar** | Comprimir ✅ · OCR ✅ · Reparar 🔜 | |
| **Editar y firmar** | Editar ✅ · Firmar ✅ · Marca de agua ✅ · Formularios (abre la pestaña) · Comparar 🔜 | |
| **Seguridad** | Proteger ✅ · Desbloquear ✅ · Censurar ✅ | |

Las herramientas que necesitan un documento piden abrir uno y saltan a su pestaña.

## 2. Pantalla «Unir PDF»

Se abre desde **Inicio → Organizar → Unir PDF**. Aparece como una pestaña propia «Unir PDF» en
la tira de pestañas. Código: `src/merge.rs`.

| Función | Dónde |
|---|---|
| Ordenar los archivos | Arrastrar una tarjeta y soltarla en otro sitio |
| Ver peso y páginas | Pasar el ratón por una tarjeta |
| Ampliar (con páginas ◀ ▶) | Lupa de la tarjeta |
| Girar todo el archivo | Flecha circular de la tarjeta (se aplica al unir) |
| Quitar un archivo | ✕ de la tarjeta |
| Añadir más archivos | Botón **+** redondo (muestra cuántos hay) |
| Ordenar por nombre | Botón bajo el **+** |
| Unir | Botón grande **Unir PDF** (panel derecho) → crea «Combinado.pdf» en una pestaña normal |
| Cancelar | Enlace bajo el botón, o la ✕ de la pestaña |

> El diálogo de Windows no dice en qué orden se hizo clic en los archivos: por eso el orden se
> fija aquí arrastrando.

## 3. Documento abierto: barra superior

| Función | Dónde | Estado |
|---|---|---|
| Pestañas de documentos | Tira superior · Ctrl+Tab cambia · Ctrl+W cierra | ✅ |
| Menú **Archivo** | Abrir, Abrir reciente, Crear ▸, Guardar (Ctrl+S), Guardar como (Ctrl+Shift+S), Guardar en carpeta reciente, Exportar a ▸ Word, Excel, PowerPoint, Imagen, Texto, HTML, Markdown PDF basado en imagen ✅ (Epub, RTF, PDF/A 🔜), Guardar como otro ▸ tamaño reducido, aplanado ✅, Imprimir (Ctrl+P), Propiedades (Ctrl+D), Preferencias, Salir | ✅ |
| Guardar / Imprimir / Deshacer / Rehacer | Iconos junto a «Archivo» · Ctrl+Z / Ctrl+Y | ✅ |
| Tema claro/oscuro, ajustes | Iconos arriba a la derecha | ✅ |

## 4. Cinta por pestañas (`src/chrome.rs`, `ribbon_items`)

### Inicio
Alejar/Acercar ✅ · Resaltar (paleta de color y opacidad) ✅ · **Formas** ✅ (§5) · **Editar todo** ✅ ·
**Añadir texto** ✅ · OCR ✅ · Recortar ✅ · Buscar ✅ · **Dibujar** ✅ · **Enderezar** ✅ (§10) ·
**Ocultar comentarios / Mostrar comentarios** ✅ (esconde notas y resaltados del dibujo; no los borra)

### Editar
Editar todo ✅ · Añadir texto ✅ · Añadir imagen ✅ · Enlace ✅ · Marca de agua ✅ · Fondo ✅ ·
Encabezado y pie ✅ · Numeración Bates ✅ · Recortar ✅

### Comentar
Resaltar ✅ · Subrayar ✅ · Tachar ✅ · Ondulado ✅ · Lápiz ✅ · Borrador ✅ · Formas ✅ ·
Cuadro de texto ✅ · Llamada ✅ · **Nota** ✅ · Sello ✅ · Firma ✅ · Medir ✅ · **Comentarios** (panel) ✅

### Convertir
A Word ✅ · A Excel ✅ · A PowerPoint ✅ · A imagen ✅ · A texto ✅ · A HTML ✅ · A Markdown ✅ ·
**Crear PDF desde ▾** Word, Excel, PowerPoint, página web, imágenes ✅ · A PDF/A 🔜 · Por lotes 🔜

Las conversiones desde PDF abren primero la pantalla **«PDF a…»** (una pestaña más, como «Unir PDF»): a la izquierda el archivo, con el botón **+** para elegir otro; a la derecha **Sin OCR / OCR** (con OCR, las páginas escaneadas se leen con el reconocimiento de texto de Windows), en Excel también **Diseño: Una hoja / Varias hojas**, y el botón **Convertir a …**, que pregunta dónde guardar. Código: `src/convscreen.rs`.

Cómo queda cada conversión (código: `src/convert.rs`; Excel en `src/xlsx.rs`):

| Conversión | Resultado |
|---|---|
| PDF → Word | Con el aspecto del PDF: márgenes, sangrías, alineación, interlineado y espacios como en el original; letra, tamaño, color, negrita, cursiva y subrayado; tabuladores donde el texto va en columnas; imágenes en su sitio; tablas con su cuadrícula, celdas combinadas, bordes y colores; y las ecuaciones como **ecuaciones de Word** (fracciones, exponentes, subíndices, sumatorios con límites, paréntesis grandes), también las de LaTeX. El texto que el PDF tapa con una imagen no se copia. |
| PDF → Excel | Las ecuaciones van en una línea («λ = L/W = 1/12», «e^(−μt)», «P₀»). Las tablas se rehacen con las líneas que las dibujan: celdas combinadas, bordes, rellenos, letra, alineación, anchos y altos como en el PDF; el texto de varias líneas va en una sola celda; los números son números de verdad, con el separador decimal que use el documento. «Una hoja» pone todas las páginas seguidas sin repetir título, cabecera ni pie; «Varias hojas», una hoja por página. Sin líneas de tabla, las columnas salen de cómo se alinea el texto. |
| PDF → PowerPoint | Una diapositiva por página, con la página como imagen (igual que el PDF, no editable). |
| PDF → HTML / Markdown | Texto con títulos, listas, tablas e imágenes (en HTML van dentro del archivo; en Markdown, en una carpeta «nombre_imagenes»). |
| Word / Excel / PowerPoint → PDF | Usa Microsoft Office (o LibreOffice si está instalado); el PDF se abre en una pestaña nueva. |
| Página web → PDF | Dirección o archivo HTML, con Microsoft Edge; se abre en una pestaña nueva. |

Al terminar una conversión desde PDF, el archivo se abre con su programa.

### Ver
Alejar/Acercar ✅ · Tamaño real ✅ · Ajustar al ancho ✅ · Ajustar a la página ✅ · Continuo ✅ ·
Una página ✅ (la rueda pasa de página) · Dos páginas ✅ · Miniaturas ✅ · Pantalla completa (F11) ✅

### Organizar
Insertar ▾ (página en blanco, desde archivo, pegar páginas) ✅ · Eliminar ✅ · Extraer ✅ ·
Reemplazar ✅ · Dividir ✅ · Girar izquierda/derecha ✅ · Copiar/Pegar páginas ✅ · Recortar ✅ ·
Tamaño de página ✅ · Etiquetas ✅

### Herramientas
OCR ✅ · Enderezar ✅ · Comprimir ✅ · **Combinar** (directo, sin pantalla de orden) ✅ · Comparar 🔜 · Aplanar ✅ ·
Capturar 🔜 · Medir ✅ · Por lotes 🔜 · Imprimir ✅

### Formulario
Campo de texto ✅ · Casilla ✅ · Opción ✅ · Desplegable ✅ · Lista ✅ · Firma ✅ · Fecha ✅ · Más ▾ Vaciar el
formulario ✅ · Reconocer formulario 🔜 · Botón 🔜 · Importar/Exportar datos 🔜

Con esta pestaña abierta los campos se **diseñan** (arrastrar para crear, mover, estirar; nombre,
opciones y demás en Propiedades). Con cualquier otra pestaña se **rellenan** con un clic; Esc
deja el campo como estaba. Una fecha vacía propone la de hoy.

### Proteger
| Función | Qué hace |
|---|---|
| Contraseña ✅ | Cifrado AES de 256 bits, con contraseña para abrir y límites opcionales (imprimir, copiar, editar). **Se aplica al guardar.** Si se olvida, no hay forma de recuperarla. |
| Quitar contraseña ✅ | Hace falta saberla. |
| Marcar para censurar + Aplicar censura ✅ | Marca zonas y las borra de verdad. La página afectada pasa a ser una imagen con texto buscable en lo que no se tapó; la opción «Quitar también los metadatos» (marcada) borra además el autor, el programa y las fechas. «Quitar las zonas» borra las marcas sin aplicar. |
| Firmar documento ✅ | Firma dibujada o desde una imagen (no lleva certificado). |
| Quitar datos ocultos ✅ | Metadatos, adjuntos, código y, si se quiere, comentarios y marcadores. |
| Firma digital, Validar firmas | 🔜 |

## 5. Visor (la página)

| Función | Cómo | Estado |
|---|---|---|
| Seleccionar texto | Arrastrar sobre texto (herramienta flecha, barra inferior) · Ctrl+A | ✅ |
| Barra flotante del texto | Aparece al seleccionar: resaltar, subrayar, tachar, ondulado, copiar, editar | ✅ |
| Seleccionar una zona | Arrastrar en un hueco sin texto; se mueve y redimensiona | ✅ |
| Barra de la zona | Borrador de contenido ✅ · Guardar como imagen ✅ · OCR de zona ✅ (copia el texto) · Recortar página a la zona ✅ | |
| Mano (desplazar) | Icono mano en la barra inferior · rueda del ratón | ✅ |
| Zoom | Ctrl + rueda · Ctrl+/Ctrl− · Ctrl+0 · control de zoom abajo a la derecha | ✅ |
| Ir a página | Campo de página en la barra inferior | ✅ |
| Menú contextual | Clic derecho: copiar, resaltar…, **Añadir nota**, **Añadir nota al texto**, girar, imprimir, exportar | ✅ (también añadir marcador y enlace) |

### Marcas (resaltado, subrayado, tachado, ondulado)
- Crear: seleccionar texto y elegir la marca, o activar el rotulador en la cinta y arrastrar.
- **Clic en una marca** → la selecciona: minimenú con colores, comentario, copiar texto, eliminar; **Propiedades** cambia color, opacidad y comentario. Supr la borra.
- **Doble clic** en una marca → abre su comentario con respuestas.

### Formas y dibujos
Código: `src/shapes.rs`, `src/draw.rs`.

- **Dibujar**: Inicio o Comentar → **Formas ▾** y arrastrar (Mayús: cuadrado, círculo o línea recta). Polígono, nube y líneas conectadas: un clic por vértice y doble clic o Intro para terminar. **Esc** suelta la herramienta y deja la forma seleccionada.
- Trece formas: rectángulo, flecha, línea, elipse, líneas conectadas, nube, polígono, marca de verificación, aspa, triángulo, cruz, flecha doblada y bocadillo.
- **Seleccionada**: tiradores para estirar, círculo de arriba para girar, arrastrar para mover, Ctrl+C/Ctrl+V, Supr, y una barra con comentario, copiar, duplicar y eliminar.
- **Propiedades**: color, relleno, opacidad, grosor, tipo de línea y puntas de las líneas.
- **Lápiz / Dibujar** y **Borrador** (borra trozos de lo dibujado a mano).
- **Cuadro de texto** y **Llamada** (con flecha): doble clic para volver a escribir.
- **Sello ▾**: diez textos, cuatro con autor y fecha, o una imagen. **Medir**: distancia en cm.
- Las formas hechas con otros programas también se seleccionan, mueven y borran.

### Enlaces
**Editar → Enlace** y arrastrar la zona, o seleccionar texto y clic derecho. Va a una dirección web o a una página. Clic para abrirlo; clic derecho para cambiarlo o quitarlo.

### Notas
- Crear: **clic derecho → Añadir nota**, o **Comentar → Nota** y clic en la página.
- Pasar el ratón → globo con autor y texto. **Doble clic** → ventana para escribir, **responder**, cambiar color o eliminar.
- Mover: arrastrar el icono. Seleccionada: Propiedades muestra autor, fecha, respuestas. Supr la borra.
- Panel con todas: icono de bocadillo de la barra izquierda o **Comentar → Comentarios**.

### Imágenes del PDF
- **Clic en una imagen** → la selecciona y sale su barra: copiar (Ctrl+C) ✅, guardar como ✅, editar ✅, recortar ✅, reemplazar ✅, OCR ✅.
- En **Editar todo**: arrastrar la mueve, los tiradores la escalan (esquinas con proporción), Supr la elimina ✅.

## 6. Editar todo (Inicio o Editar → Editar todo · Ctrl+E)

Código: `src/editing.rs`, `src/pdfedit.rs`.

| Función | Cómo |
|---|---|
| Editar texto en el sitio | Clic en un párrafo y escribir; flechas, Inicio/Fin, Retroceso, Supr |
| Intro | Parte la línea o crea una nueva debajo |
| Seleccionar | Arrastrar, Mayús+flechas, doble clic (palabra), Ctrl+A (párrafo) |
| Copiar / cortar / pegar | Ctrl+C / Ctrl+X / Ctrl+V |
| Formato | Panel **Propiedades**: fuente, tamaño, color, negrita, cursiva, subrayado, tachado, super/subíndice, alineación, interlineado, espacio entre caracteres |
| Mover un párrafo | Arrastrar su borde (se pega a otros bordes; Alt lo suelta) |
| Girar un párrafo | Asa circular encima del párrafo activo |
| Estirar el cuadro | Tiradores redondos a izquierda y derecha: las líneas se reajustan sin cambiar la letra |
| Tablas | Cada celda es un bloque aparte |
| Sub/superíndices | Recuadro fino propio dentro de la línea |

## 7. Añadir texto (Inicio o Editar → Añadir texto)
Clic donde escribir: se abre un cuadro con borde azul y seis tiradores (esquinas y centro de arriba y de abajo). **Intro** pasa a otra línea; se termina haciendo clic fuera. Fuente, tamaño, color y estilos en Propiedades. ✅

**Cuadros de texto** (el nuevo y todos los párrafos del PDF en «Editar todo» o «Añadir texto»):
- Clic dentro: escribir. Clic en el **borde** (cursor de mover): el cuadro queda **seleccionado entero**; **Suprimir** lo borra, Esc lo deja.
- Arrastrar el borde o el tirador del centro de arriba o de abajo: mover. Tiradores de las esquinas: estirar o encoger a lo ancho (las líneas se reajustan). Círculo de arriba: girar. ✅

## 8. Paneles laterales (barra de iconos a la izquierda)

| Panel | Estado |
|---|---|
| Miniaturas: arrastrar para reordenar, clic derecho (copiar, cortar, pegar, insertar, reemplazar, extraer, girar, OCR, extraer como imagen) | ✅ |
| Comentarios (todas las notas y marcas comentadas) | ✅ |
| Buscar (Ctrl+F) con resultados | ✅ |
| Marcadores: añadir, renombrar, ordenar por niveles, eliminar | ✅ |
| Campos del formulario | ✅ |
| Adjuntos, Capas, Firmas | 🔜 |
| **Propiedades** (icono arriba a la derecha): documento, texto, marca o nota según lo seleccionado | ✅ |

## 9. Imprimir (Ctrl+P · Archivo → Imprimir · Herramientas → Imprimir)

Código: `src/print.rs`.

- Impresora (se recuerda la última), propiedades del controlador (engranaje), grises, caras, papel (A4 por defecto) o **tamaño de página del archivo de origen**, copias, orientación, intervalo.
- **Imprimir como imagen** (con su resolución) o vectorial (por defecto).
- Avanzado: contenido (documento, comentarios, formularios), subconjunto par/impar, orden inverso, marcas de corte.
- Modos: **Tamaño** (ajustar, real, escala, girar y centrar automáticos), **Póster**, **Múltiple** (2–16 por hoja, orden), **Folleto**.
- Vista previa por hojas.

## 10. OCR (Inicio → OCR · Herramientas → OCR)
Reconoce páginas escaneadas con los idiomas de Windows: capa invisible (buscar/copiar), texto editable, o solo texto. ✅
El texto editable usa la fuente instalada que más se parece a la impresa, con su negrita, tamaño, color y subrayado; firmas y logotipos se quedan como imagen. Puede enderezar antes las páginas torcidas. ✅

### Enderezar (Inicio → Enderezar · Herramientas → Enderezar)
Mide sola la inclinación (y la perspectiva, en las fotos), con vista previa y ajuste a mano de −15° a 15°. ✅ Los comentarios de la página no se giran. Código: `src/scan.rs`.

## 11. Recortar página (Inicio/Editar/Organizar → Recortar)
Márgenes, intervalo de páginas y vista previa; con una zona seleccionada empieza ajustado a ella. ✅

## 12. Otras cosas que recuerda la aplicación
- La ventana se abre maximizada si se cerró así.
- Última impresora usada.
- Tema, idioma, zoom y herramienta por defecto (Preferencias).
- Nombre del autor que se guarda en comentarios, marcas y formas (Preferencias → Comentarios; vacío: el usuario de Windows).

## 13. Atajos de teclado

| Atajo | Acción |
|---|---|
| Ctrl+O / Ctrl+N / Ctrl+S / Ctrl+W | Abrir / PDF en blanco / Guardar / Cerrar pestaña |
| Ctrl+P / Ctrl+D / Ctrl+K | Imprimir / Propiedades del documento / Preferencias |
| Ctrl+Z / Ctrl+Y | Deshacer / Rehacer |
| Ctrl+F | Buscar |
| Ctrl+E | Editar todo |
| Ctrl+A | Seleccionar todo el texto |
| Ctrl+C / Ctrl+X / Ctrl+V | Copiar texto, imagen o páginas / cortar páginas / pegar páginas |
| Ctrl + / Ctrl − / Ctrl+0 | Acercar / alejar / 100 % |
| Ctrl+Tab | Siguiente pestaña |
| Supr | Borra lo seleccionado (nota, marca, imagen en Editar todo) o las páginas seleccionadas |
| Esc | Quita la selección; si no hay, sale del modo activo |
| F11 | Pantalla completa |
