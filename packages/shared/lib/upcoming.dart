/// Un capítulo que sale el día del estreno de una serie.
class UpcomingEpisode {
  const UpcomingEpisode({
    required this.season,
    required this.episode,
    this.title = '',
  });
  final int season, episode;
  final String title;

  /// "T2 E5".
  String get code => 'T$season E$episode';

  factory UpcomingEpisode.fromJson(Map<String, dynamic> j) => UpcomingEpisode(
    season: (j['season'] as num?)?.toInt() ?? 1,
    episode: (j['episode'] as num?)?.toInt() ?? 1,
    title: (j['title'] as String?) ?? '',
  );
}

/// Un estreno de la sección "Próximamente" (`GET /api/upcoming`).
///
/// La fecha viene de TMDB o la puso el dueño del servidor a mano. Si no hay fecha exacta
/// (p. ej. "Verano 2027") [date] es null y [dateText] trae el texto.
///
/// En series ya estrenadas [date] es la del próximo capítulo y [episodes] trae los que salen
/// ese día (TMDB o escritos a mano por el dueño).
class UpcomingItem {
  const UpcomingItem({
    required this.key,
    required this.title,
    this.type = 'movie',
    this.tmdbId,
    this.overview = '',
    this.date,
    this.dateText = '',
    this.note = '',
    this.posterUrl,
    this.backdropUrl,
    this.logoUrl,
    this.posterV = 0,
    this.episodes = const [],
  });

  /// Identificador estable (`m<id>`, `tv<id>` o `x<hex>` si se escribió a mano).
  final String key;
  final String title, type, overview, dateText, note;
  final int? tmdbId;
  final DateTime? date;

  /// Imágenes de TMDB (direcciones absolutas). Si [posterV] > 0 el dueño subió un póster
  /// propio y se pide al servidor. [logoUrl] es el logo del título (PNG transparente con el
  /// nombre estilizado); si no hay, se escribe el título en texto.
  final String? posterUrl, backdropUrl, logoUrl;
  final int posterV;

  /// Capítulos que salen en [date], en orden. Vacío en películas o si no se sabe cuáles.
  final List<UpcomingEpisode> episodes;

  bool get isTv => type == 'tv';
  bool get hasOwnPoster => posterV > 0;

  static const _months = [
    'ene',
    'feb',
    'mar',
    'abr',
    'may',
    'jun',
    'jul',
    'ago',
    'sep',
    'oct',
    'nov',
    'dic',
  ];
  static const _monthsLong = [
    'enero',
    'febrero',
    'marzo',
    'abril',
    'mayo',
    'junio',
    'julio',
    'agosto',
    'septiembre',
    'octubre',
    'noviembre',
    'diciembre',
  ];

  /// Días que faltan para el estreno (0 = hoy, negativo = ya pasó). null si no hay fecha.
  /// Se calcula en el dispositivo, así que el contador es correcto aunque la lista sea de ayer.
  int? daysLeft([DateTime? now]) {
    final d = date;
    if (d == null) return null;
    final n = now ?? DateTime.now();
    return DateTime.utc(
      d.year,
      d.month,
      d.day,
    ).difference(DateTime.utc(n.year, n.month, n.day)).inDays;
  }

  /// Etiqueta corta para la carátula: "HOY", "MAÑANA", "EN 12 DÍAS", "14 MAR"...
  String whenLabel([DateTime? now]) {
    final n = now ?? DateTime.now();
    final d = daysLeft(n);
    if (d == null)
      return (dateText.isNotEmpty ? dateText : 'Próximamente').toUpperCase();
    if (d < 0) return 'YA ESTRENADA';
    if (d == 0) return 'HOY';
    if (d == 1) return 'MAÑANA';
    if (d <= 30) return 'EN $d DÍAS';
    final dt = date!;
    return '${dt.day} ${_months[dt.month - 1]}${dt.year != n.year ? ' ${dt.year}' : ''}'
        .toUpperCase();
  }

  /// Resumen corto de [episodes]: "T2 E5", "T2 E5–E7" o "3 capítulos". Vacío si no hay.
  String get episodesLabel {
    if (episodes.isEmpty) return '';
    final first = episodes.first, last = episodes.last;
    if (episodes.length == 1) return first.code;
    if (episodes.every((e) => e.season == first.season)) {
      final consecutive = last.episode - first.episode == episodes.length - 1;
      return consecutive
          ? 'T${first.season} E${first.episode}–E${last.episode}'
          : 'T${first.season} E${episodes.map((e) => e.episode).join(', ')}';
    }
    return '${episodes.length} capítulos';
  }

  /// Fecha completa: "14 de marzo de 2027" (o el texto libre si no hay fecha exacta).
  String get dateLabel {
    final d = date;
    if (d == null) return dateText;
    return '${d.day} de ${_monthsLong[d.month - 1]} de ${d.year}';
  }

  factory UpcomingItem.fromJson(Map<String, dynamic> j) => UpcomingItem(
    key: j['key'] as String,
    title: (j['title'] as String?) ?? '',
    type: (j['type'] as String?) == 'tv' ? 'tv' : 'movie',
    tmdbId: (j['tmdbId'] as num?)?.toInt(),
    overview: (j['overview'] as String?) ?? '',
    date: DateTime.tryParse((j['date'] as String?) ?? ''),
    dateText: (j['dateText'] as String?) ?? '',
    note: (j['note'] as String?) ?? '',
    posterUrl: j['posterUrl'] as String?,
    backdropUrl: j['backdropUrl'] as String?,
    logoUrl: j['logoUrl'] as String?,
    posterV: (j['posterV'] as num?)?.toInt() ?? 0,
    episodes: [
      for (final e in (j['episodes'] as List?) ?? const [])
        if (e is Map) UpcomingEpisode.fromJson(e.cast<String, dynamic>()),
    ],
  );
}
