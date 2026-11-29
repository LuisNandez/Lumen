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
- **Peticiones** permite agregar películas o lotes de episodios a la biblioteca. La temporada y el episodio se deducen del nombre del archivo y puedes ajustarlos. Elige si copiar o mover los originales.
- **Audiolibros** permite crear y editar libros con portada, fondo y capítulos que puedes reordenar. Los cambios se publican juntos al pulsar **Guardar audiolibro**.
- **Perfiles**, **Dispositivos**, **Avatares** (con vista previa del recorte en vivo), **Actualizaciones** y **Servidor** (PIN, direcciones, acceso abierto y mantenimiento) completan el panel.

La página está en `src/web/admin.html`, un único archivo sin dependencias externas que se incrusta en el ejecutable. La sirve `src/console.rs` en `127.0.0.1` con un puerto aleatorio. Cada sesión usa un token secreto que viaja en el fragmento de la URL y se valida en cada comando junto con el origen. El menú **Servidor** de la ventana sigue gestionando ajustes, inicio con Windows, firewall y registro.

Para probar los comandos administrativos con datos temporales en Windows, compila la versión release y ejecuta `python test_console.py target/release/lumen_rust.exe`.
