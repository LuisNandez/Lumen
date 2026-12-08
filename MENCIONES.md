# Menciones (@Nombre, @todos) y avisos de respuesta

Copia cada archivo en la misma ruta de tu proyecto (NUEVO = no existe todavía).

## Cliente (Flutter) — client/lib/
- mentions.dart       NUEVO  Avisos, campanita, notificación de Android y navegación al comentario.
- comments.dart       Sugerencias al escribir `@`, botón "@", menciones resaltadas, scroll + resaltado al comentario.
- news.dart           La campanita cuenta y lista los avisos.
- notifications.dart  Activa los avisos desde que arranca la app.
- api.dart / remote.dart  Red y aviso en vivo (`mentions`).
- theater.dart, upcoming.dart, peticiones.dart, audiobooks.dart  Pasan el título de la ficha y llevan el scroll hasta los comentarios.

## Servidor (Rust) — lumen_rust/src/
- comments.rs  Detecta menciones y respuestas, guarda avisos en comments.json, rutas /api/mentions.
- main.rs      Registra /api/mentions.
- profiles.rs  El nombre de perfil "todos" queda reservado.

Después: `cargo build --release` en lumen_rust y reinstalar el cliente. Sin dependencias nuevas.
No he podido compilar aquí (sin Rust ni Flutter): si algo falla al compilar, pásame el error.
