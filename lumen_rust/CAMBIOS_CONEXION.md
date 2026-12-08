# Cambios para la conexión estable (lumen_rust)

Archivo modificado: `src/remote.rs` (función `session` y nueva `write_loop`).

## Qué causaba las caídas intermitentes

1. **El envío bloqueaba el bucle de lectura.** En `session` el `send(...).await`
   vivía dentro del mismo `select!` que lee los pong. Si el socket se atascaba
   (red móvil, Wi-Fi con pérdidas, cliente en segundo plano), el bucle no podía
   leer pong ni enviar pings. Al desatascarse, la bandera `alive` ya estaba en
   `false` y el servidor cerraba una conexión que en realidad seguía viva.

2. **Umbral de vida demasiado estricto.** Se exigía un pong exacto en cada
   intervalo de 15 s. Cualquier retraso mínimo cortaba la sesión.

3. **Escrituras a disco en el runtime async.** Al recibir `hello` se llamaba a
   `record_hello`, que hace `fsync` síncrono con el mutex de la base de datos
   tomado. Cada reconexión del cliente bloqueaba un hilo del runtime.

## Qué cambia

- Tarea propia de escritura (`write_loop`): envía mensajes y pings sin
  bloquear la lectura. Cada envío tiene límite de 10 s.
- Cualquier trama entrante (texto, pong o ping) renueva la señal de vida.
  La conexión se cierra solo tras 45 s sin actividad del cliente.
- `record_hello` se ejecuta con `spawn_blocking`.
- Cola de salida ampliada de 128 a 256 mensajes.

## Pendiente (no tocado aquí)

- `Store::save` escribe con `fsync` y se llama desde varios manejadores async
  con el mutex de `db` tomado (`meta`, `probe_missing`, perfiles...). Si los
  JSON crecen (`meta.json` con muchos vídeos), pueden bloquear el runtime.
  Lo correcto es serializar bajo el lock y escribir en `spawn_blocking`.
- `Hub::broadcast` usa `try_send` y descarta mensajes en silencio si la cola de
  un cliente está llena. Con el cambio anterior esto ocurre mucho menos, pero
  conviene registrar el descarte.

## Cómo verificar

`cargo build --release` y probar con un cliente que se desconecte y reconecte.
Este cambio no se ha compilado ni probado en vivo.
