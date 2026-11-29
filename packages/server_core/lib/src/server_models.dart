/// Una película o serie de la biblioteca tal como la ve la ventana del servidor.
class LibraryEntry {
  const LibraryEntry({
    required this.id,
    required this.title,
    required this.fileName,
    required this.isShow,
    required this.matched,
    required this.hasPoster,
    this.hasBackdrop = false,
    this.year,
    this.rating,
    this.overview,
    this.episodes = 0,
    this.sizeBytes = 0,
    this.addedMs = 0,
    this.posterV = 0,
    this.backdropV = 0,
    this.guessTitle = '',
    this.guessYear,
  });
  final String id, title, fileName, guessTitle;
  final bool isShow, matched, hasPoster, hasBackdrop;
  final int? year, guessYear;
  final double? rating;
  final String? overview;
  final int episodes, sizeBytes, addedMs;

  /// Cambia cada vez que se cambia la carátula (sirve para refrescar la imagen).
  final int posterV;

  /// Igual, para el fondo horizontal.
  final int backdropV;
}

/// Un capítulo de una serie tal como lo ve la ventana del servidor.
class EpisodeRow {
  const EpisodeRow({
    required this.id,
    required this.season,
    required this.episode,
    required this.title,
    required this.fileName,
    required this.manual,
  });
  final String id, title, fileName;
  final int season, episode;

  /// true si el nombre lo escribió el usuario (no viene de TMDB ni del archivo).
  final bool manual;
}

class ServerConfig {
  const ServerConfig(
      {required this.root,
      required this.dataDir,
      this.port = 8080,
      this.name,
      this.tmdbKey,
      this.avatarsDir,
      this.updatesDir,
      this.openAccess = true,
      this.language = 'es-MX'});
  final String root, dataDir, language;
  final int port;
  final String? name;

  /// Carpeta con los avatares (.jpg). Por defecto, `avatars/` dentro de [dataDir].
  final String? avatarsDir;

  /// Carpeta con el .apk del cliente Android. Por defecto, `updates/` dentro de [dataDir].
  final String? updatesDir;

  /// Clave de TMDB (v3) o token de lectura (v4). Sin ella no hay carátulas automáticas,
  /// pero los perfiles se siguen pudiendo editar a mano.
  final String? tmdbKey;

  /// Conexión automática: los dispositivos con la app entran sin PIN (red de confianza).
  final bool openAccess;
}
