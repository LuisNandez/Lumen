# Lumen Servidor

Proyecto Cargo independiente para Windows x64. Abre esta carpeta en Visual Studio Code. Con Rust estable para MSVC y las herramientas de C++ de Visual Studio instaladas, ejecuta en la terminal:

```powershell
cargo run --locked
```

Elige tu carpeta de videos y pulsa **Iniciar**. La ventana muestra el PIN y el número de videos y dispositivos emparejados. Puedes detener el servicio, volver a escanear o alternar entre acceso abierto y emparejamiento con PIN. Cerrar la ventana la oculta en la bandeja. Si la bandeja de Windows no está disponible, se minimiza en la barra de tareas. Para detener el servidor y cerrar la aplicación, elige **Servidor → Salir y detener servidor**.

Se usan los datos de `%APPDATA%\MiStreaming`. Cierra la versión anterior antes de iniciar ésta con los mismos datos y conserva la misma ruta de videos. Usa `LUMEN_DATA` para elegir otra carpeta de datos. La ventana recuerda la carpeta de videos y el puerto al iniciar el servicio. Puedes introducir la clave TMDB en la ventana o usar la variable `TMDB_KEY`.

## Consola y compilación

```powershell
cargo test --locked
cargo build --release --locked
.\target\release\lumen_rust.exe
.\target\release\lumen_rust.exe "D:\Videos" 8080
```

Al indicar una carpeta por consola, el ejecutable arranca el servicio directamente. En ese modo el directorio de datos predeterminado es `data` bajo la carpeta de trabajo. Coloca FFmpeg y FFprobe junto al ejecutable o en el PATH para las funciones multimedia. El descubrimiento usa UDP 41234. El cliente Flutter sigue usando HTTP y WebSocket.

## Administración

Al iniciar el servidor se abre la administración en una ventana propia de Microsoft Edge en modo aplicación, con un perfil aislado en `%APPDATA%\MiStreaming\admin-window`. Sin Edge se usa el navegador predeterminado. En cuanto se abre, la ventana de ajustes se oculta en la bandeja del sistema, así que solo queda una ventana visible. Al hacer clic en el icono de la bandeja se abre la administración. Su menú también tiene **Ajustes del servidor** y **Salir y detener servidor**. Los ajustes se abren además desde **Servidor → Abrir ajustes** en la propia administración. Al hacer clic en una notificación de petición se abre directamente esa sección.

El ejecutable se compila como aplicación gráfica, así que no abre una consola. En el modo de línea de comandos (`lumen-server <carpeta> [puerto] [clave]`), la salida se escribe en la consola desde la que se lanzó.

- **Biblioteca** muestra los pósters en cuadrícula con filtros (películas, series, sin portada y sin identificar), orden y tamaño ajustable. Cada ficha tiene fondo panorámico, edición de todos los campos, identificación con TMDB por búsqueda visual o por ID, identificación automática, portada y fondo desde un archivo o una URL, miniatura del video, restablecimiento y títulos de episodios por temporada.
- **Peticiones** permite agregar películas o lotes de episodios a la biblioteca. La temporada y el episodio se deducen del nombre del archivo y puedes ajustarlos. Elige si copiar o mover los originales. Una serie que ya está en la biblioteca conserva el botón **Agregar capítulos** para seguir ampliándola.
- **Agregar capítulos a una serie** también se puede hacer desde su ficha de la **Biblioteca** (botón **Agregar capítulos**, sin necesidad de petición): eliges los archivos, revisas temporada y episodio, y quedan en la carpeta de la serie, en la subcarpeta de su temporada (`Temporada 02`, o la que ya tenga la serie), así que sirve para completar una temporada o añadir una nueva. Los capítulos que ya existen se marcan y se omiten, y una serie ya identificada conserva su ficha de TMDB. La acción administrativa es `fulfill` con `{id, move, episodes:[{season, episode, path}]}` (por `id` de la serie en la biblioteca) o con `{tmdbId, move, episodes}` (por la petición o por el id de TMDB de una serie ya presente). En la ventana nativa, las acciones **Copiar capítulos a biblioteca** y **Mover capítulos a biblioteca** de la página Biblioteca hacen lo mismo.
- **Audiolibros** permite crear y editar libros con portada, fondo y capítulos que puedes reordenar. Los cambios se publican juntos al pulsar **Guardar audiolibro**.
- **Perfiles**, **Dispositivos**, **Avatares** (con vista previa del recorte en vivo), **Actualizaciones** y **Servidor** (PIN, direcciones, acceso abierto y mantenimiento) completan el panel.

La página está en `src/web/admin.html`, un único archivo sin dependencias externas que se incrusta en el ejecutable. La sirve `src/console.rs` en `127.0.0.1` con un puerto aleatorio. Cada sesión usa un token secreto que viaja en el fragmento de la URL y se valida en cada comando junto con el origen. El menú **Servidor** de la ventana sigue gestionando ajustes, inicio con Windows, firewall y registro.

Para probar los comandos administrativos con datos temporales en Windows, compila la versión release y ejecuta `python test_console.py target/release/lumen_rust.exe`.

## Próximamente

La sección **Próximamente** de la administración lista películas y series con su fecha de estreno, y los dispositivos la muestran como una fila del inicio (con cuenta atrás: "Hoy", "Mañana", "En 12 días"...). Un estreno desaparece solo de los clientes cuando llega a la biblioteca o 14 días después de su fecha.

- **Agregar**: busca un título en TMDB (la fecha, el póster y la sinopsis se toman de allí), mira los estrenos populares de TMDB con **Estrenos de TMDB**, o agrégalo **a mano** (título, fecha exacta o un texto como "Verano 2027", sinopsis y póster propio).
- **Fechas automáticas**: lo que viene de TMDB se vuelve a consultar al arrancar y cada 6 horas, así que si el estreno se mueve, la fecha se corrige sola (también con **Actualizar fechas**). Si cambias la fecha a mano deja de actualizarse; **Usar la fecha de TMDB** la devuelve a automático. En series se usa la fecha de estreno o, si ya estrenó, la del próximo episodio (con la nota "Temporada N" si es el primero de una temporada) y se guardan los capítulos que salen ese mismo día (`episodes`). Una serie que ya está en la biblioteca sigue apareciendo mientras le falten capítulos por salir.
- **Capítulos a mano**: en series, al agregar o editar, un capítulo por línea (`2x05 Título` o un rango `2x05-07`). Se respetan hasta que TMDB mueva la fecha; **Usar fecha y capítulos de TMDB** vuelve a automático.
- **Editar**: título, fecha, texto de fecha, nota (p. ej. "Temporada 2"), capítulos, sinopsis y póster propio. Lo que edites a mano no lo pisa TMDB.

Los datos se guardan en `upcoming.json` y los pósters propios en `upcoming/` dentro de la carpeta de datos.

Para los clientes:

| Ruta | Respuesta |
|---|---|
| `GET /api/upcoming` | `{"items":[...]}`, el más cercano primero y sin fecha al final. Cada título trae `key`, `type` (`movie`/`tv`), `title`, `overview`, `date` (`"AAAA-MM-DD"` o `null`), `dateText`, `note`, `tmdbId`, `posterUrl`, `backdropUrl` (direcciones de TMDB), `posterV`, `daysLeft` y `episodes` (`[{season, episode, title}]`: los capítulos que salen en `date`, vacío si no se sabe). |
| `GET /api/upcoming/{key}/poster` | `image/jpeg` con el póster propio (solo si `posterV` > 0; con autenticación como las demás imágenes). |

Al cambiar algo, el servidor avisa por el WebSocket con `{"type":"upcoming"}` y los clientes recargan la fila.

## Color de portada y logo del título

Al identificar un título con TMDB, el servidor descarga también su logo: el PNG transparente con el nombre estilizado, igual al que usa Plex. Se elige primero en el idioma del servidor (`LUMEN_LANGUAGE`), luego en inglés y por último sin idioma, el más votado en cada caso. Además, calcula el color más característico de la portada. Los títulos que ya estaban identificados se completan solos en la siguiente pasada de **Identificar biblioteca**.

Para los clientes, cada tarjeta de video o serie trae dos campos nuevos (los clientes antiguos los ignoran):

| Campo | Valor |
|---|---|
| `color` | `"#rrggbb"` o `null`. Es el tono de la portada sin oscurecer, así que conviene bajar su luminosidad para usarlo de fondo. |
| `logoV` | `0` si no hay logo. Si no, es la versión, para usarla como parámetro de caché. |

El logo se descarga con `GET /api/videos/{id}/logo` o `GET /api/shows/{id}/logo` (`image/png`, con autenticación como la portada). Los episodios usan el de su serie.

En la administración, la ficha usa ambos, y el logo se puede cambiar por un PNG propio o quitar. Un logo elegido o quitado a mano no se reemplaza con el de TMDB.
