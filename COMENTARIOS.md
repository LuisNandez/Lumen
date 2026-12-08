# Comentarios en la ficha de "Próximamente"

Copia cada archivo en la misma ruta de tu proyecto (los marcados NUEVO no existen todavía).

## Cliente (Flutter) — client/lib/
- comments.dart   NUEVO  Sección de comentarios (UI completa).
- upcoming.dart   Añade la sección al final de la ficha y sube la hoja con el teclado.
- api.dart        Métodos de red para comentarios.
- remote.dart     Recibe el aviso en vivo (`comments`) del servidor.

## Servidor (Rust) — lumen_rust/src/
- comments.rs     NUEVO  Rutas y almacenamiento (comments.json).
- main.rs         Registra el módulo y la ruta /api/upcoming/{clave}/comments.
- store.rs        Carga/guarda comments.json.
- profiles.rs     Al borrar un perfil se borran sus comentarios, likes y reacciones.
- upcoming.rs     Al quitar un estreno se borran sus comentarios.

Después: `cargo build --release` en lumen_rust y reinstalar el cliente.
No hace falta `flutter pub get`: no se añadió ninguna dependencia.
