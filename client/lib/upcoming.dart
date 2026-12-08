import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared/upcoming.dart';

import 'api.dart';
import 'backdrop_palette.dart' show dominantColors;
import 'comments.dart';
import 'tmdb.dart' show catalogProvider;
import 'trailer_player.dart';
import 'tv.dart';

const _accent = Color(0xffe50914);

/// Carátula de un estreno de "Próximamente": póster con la cuenta atrás en una etiqueta.
/// Al tocarla abre la ficha con fecha, sinopsis y tráiler.
class UpcomingCard extends ConsumerWidget {
  const UpcomingCard(
      {super.key,
      required this.api,
      required this.item,
      this.width,
      this.focusNode});
  final Api api;
  final UpcomingItem item;
  final double? width;

  /// Nodo de foco en TV (la fila del inicio lo usa para recordar la posición).
  final FocusNode? focusNode;

  Widget _placeholder() => Container(
        decoration: const BoxDecoration(
            gradient: LinearGradient(
                begin: Alignment.topLeft,
                end: Alignment.bottomRight,
                colors: [Color(0xFF2B2F3A), Color(0xFF14161C)])),
        padding: const EdgeInsets.all(8),
        alignment: Alignment.center,
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          Icon(item.isTv ? Icons.tv : Icons.movie_outlined,
              color: Colors.white38),
          const SizedBox(height: 6),
          Text(item.title,
              textAlign: TextAlign.center,
              maxLines: 4,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(fontSize: 12, color: Colors.white70)),
        ]),
      );

  Widget _art() {
    Widget net(String url, {Map<String, String>? headers}) => Image.network(url,
        headers: headers,
        fit: BoxFit.cover,
        cacheWidth: 300,
        errorBuilder: (_, __, ___) => _placeholder());
    if (item.hasOwnPoster) {
      return net(api.upcomingPosterUrl(item), headers: api.authHeaders);
    }
    final url = item.posterUrl;
    return url == null ? _placeholder() : net(url);
  }

  Widget _chip(String t, Color c) => Container(
      padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
      decoration:
          BoxDecoration(color: c, borderRadius: BorderRadius.circular(5)),
      child: Text(t,
          style: const TextStyle(
              fontSize: 9.5,
              fontWeight: FontWeight.w800,
              letterSpacing: 0.8,
              color: Colors.white)));

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final tv = ref.watch(tvModeProvider);
    void open() => showUpcomingSheet(context, api, item);
    final radius = BorderRadius.circular(10);
    // Texto al pie de la carátula: la nota ("Temporada 2") o, si no hay, los capítulos.
    final sub = item.note.isNotEmpty ? item.note : item.episodesLabel;
    final card = SizedBox(
        width: width,
        child: AspectRatio(
            aspectRatio: 2 / 3,
            child: DecoratedBox(
                decoration: BoxDecoration(
                    borderRadius: radius,
                    boxShadow: const [
                      BoxShadow(
                          color: Color(0x66000000),
                          blurRadius: 10,
                          offset: Offset(0, 4))
                    ]),
                child: ClipRRect(
                    borderRadius: radius,
                    child: Stack(fit: StackFit.expand, children: [
                      _art(),
                      const DecoratedBox(
                          decoration: BoxDecoration(
                              gradient: LinearGradient(
                                  begin: Alignment.topCenter,
                                  end: Alignment.bottomCenter,
                                  stops: [
                            .55,
                            1
                          ],
                                  colors: [
                            Colors.transparent,
                            Color(0xCC000000)
                          ]))),
                      Positioned(
                          left: 7,
                          top: 7,
                          child: _chip(item.whenLabel(), _accent)),
                      if (sub.isNotEmpty)
                        Positioned(
                            left: 8,
                            right: 8,
                            bottom: 8,
                            child: Text(sub,
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(
                                    fontSize: 12,
                                    fontWeight: FontWeight.w700,
                                    color: Colors.white))),
                      if (!tv)
                        Material(
                            color: Colors.transparent,
                            child: InkWell(onTap: open)),
                    ])))));
    return tv
        ? TvFocusable(focusNode: focusNode, onTap: open, child: card)
        : card;
  }
}

// ===========================================================================
//  Ficha de un estreno. Mismo lenguaje visual que la ficha de películas y series
//  (theater.dart): portada apaisada que se funde hacia abajo, fondo degradado con los
//  colores de la portada, "eyebrow" con barrita roja, título grande, botón blanco en
//  píldora, títulos de sección con barrita roja y sinopsis plegable.
// ===========================================================================

const _bg = Color(0xFF141414);

/// Dos colores dominantes de la portada de TMDB (sin cabeceras: no se envía la clave del
/// servidor a un host externo). null si no se pudo leer.
final _upcomingPaletteProvider =
    FutureProvider.family<List<Color>?, String>((ref, url) async {
  try {
    return await dominantColors(NetworkImage(url));
  } catch (_) {
    return null;
  }
});

// Mismo tratamiento de color que el fondo de las fichas: se baja la luminosidad y se modera
// la saturación para que el texto blanco se lea siempre.
Color _tint(Color c) {
  const maxLight = 0.27, minLight = 0.11;
  final h = HSLColor.fromColor(c);
  final sat = (h.saturation * 0.9).clamp(0.0, 0.65).toDouble();
  final light = minLight + (maxLight - minLight) * (sat / 0.65);
  return h.withSaturation(sat).withLightness(light).toColor();
}

/// Ficha de un estreno: portada, fecha, capítulos, sinopsis y, si viene de TMDB, el tráiler.
Future<void> showUpcomingSheet(
    BuildContext context, Api api, UpcomingItem item) {
  final wide = MediaQuery.sizeOf(context).width >= 900;
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    showDragHandle: false, // el tirador se dibuja sobre la portada
    // El arrastre lo gestiona DraggableScrollableSheet: así también se cierra deslizando
    // cuando el contenido hace scroll (el de la propia hoja se lo comería).
    enableDrag: false,
    backgroundColor: Colors.transparent,
    elevation: 0,
    // Pantalla ancha (TV, escritorio): la hoja queda centrada, no a todo lo ancho.
    constraints: wide ? const BoxConstraints(maxWidth: 760) : null,
    builder: (ctx) {
      final mq = MediaQuery.of(ctx);
      // Margen inferior (más la barra de navegación de Android, si la hay) para que la hoja
      // no tape los botones del sistema.
      final bottom = mq.viewPadding.bottom + 12;
      final avail = mq.size.height - mq.padding.top - bottom;
      // Como máximo 3/4 de la pantalla.
      final max = (mq.size.height * 0.75 / avail).clamp(0.3, 1.0).toDouble();
      return Padding(
          // Con el teclado abierto (para comentar) la hoja sube y se encoge sobre él.
          padding: EdgeInsets.fromLTRB(8, 0, 8, bottom + mq.viewInsets.bottom),
          child: DraggableScrollableSheet(
              initialChildSize: max,
              maxChildSize: max,
              minChildSize: max * 0.55,
              snap: true,
              builder: (_, controller) => _UpcomingSheet(
                  api: api, item: item, controller: controller)));
    },
  );
}

class _UpcomingSheet extends ConsumerStatefulWidget {
  const _UpcomingSheet(
      {required this.api, required this.item, required this.controller});
  final Api api;
  final UpcomingItem item;

  /// Controlador de la hoja arrastrable: el scroll y el arrastre para cerrar van juntos.
  final ScrollController controller;
  @override
  ConsumerState<_UpcomingSheet> createState() => _UpcomingSheetState();
}

class _UpcomingSheetState extends ConsumerState<_UpcomingSheet> {
  bool _trailer = false;

  UpcomingItem get u => widget.item;

  /// Imagen apaisada de la cabecera: fondo de TMDB; si no hay, el póster.
  Widget _heroImage() {
    Widget net(String url, {Map<String, String>? headers, Alignment? at}) =>
        Image.network(url,
            headers: headers,
            fit: BoxFit.cover,
            alignment: at ?? Alignment.topCenter,
            errorBuilder: (_, __, ___) => const SizedBox());
    if (u.backdropUrl != null) return net(u.backdropUrl!);
    if (u.hasOwnPoster) {
      return net(widget.api.upcomingPosterUrl(u),
          headers: widget.api.authHeaders, at: Alignment.center);
    }
    if (u.posterUrl != null) return net(u.posterUrl!, at: Alignment.center);
    return const SizedBox();
  }

  Widget? _poster() {
    if (u.hasOwnPoster) {
      return Image.network(widget.api.upcomingPosterUrl(u),
          headers: widget.api.authHeaders, fit: BoxFit.cover);
    }
    if (u.posterUrl != null) {
      return Image.network(u.posterUrl!, fit: BoxFit.cover);
    }
    return null;
  }

  /// Colores del fondo: salen de la portada de TMDB; sin ella, un gris neutro.
  BoxDecoration _decoration(List<Color>? pal) {
    final cs = (pal != null && pal.length >= 2)
        ? [_tint(pal[0]), _tint(pal[1])]
        : const [_bg, _bg];
    return BoxDecoration(
        gradient: LinearGradient(
            begin: Alignment.topLeft, end: Alignment.bottomRight, colors: cs));
  }

  Widget _hero(double width) {
    final h = (width * 0.64).clamp(230.0, 340.0);
    final titleText = Text(u.title,
        maxLines: 3,
        overflow: TextOverflow.ellipsis,
        style: const TextStyle(
            fontSize: 32,
            height: 1.05,
            fontWeight: FontWeight.w700,
            letterSpacing: -0.6,
            shadows: [Shadow(blurRadius: 16, color: Colors.black54)]));
    // Logo del título de TMDB; si no hay o no carga, se escribe el título.
    final logo = u.logoUrl;
    final title = logo == null
        ? titleText
        : ConstrainedBox(
            constraints: BoxConstraints(maxWidth: width * 0.72, maxHeight: 96),
            child: Image.network(logo,
                fit: BoxFit.contain,
                alignment: Alignment.centerLeft,
                semanticLabel: u.title,
                frameBuilder: (_, child, frame, sync) => AnimatedOpacity(
                    opacity: (frame != null || sync) ? 1 : 0,
                    duration: const Duration(milliseconds: 250),
                    child: child),
                errorBuilder: (_, __, ___) => titleText));
    return SizedBox(
      height: h,
      child: Stack(fit: StackFit.expand, children: [
        _fadeOut(_heroImage()),
        // Oscurece arriba para que se vean el tirador y el botón de cerrar.
        const DecoratedBox(
            decoration: BoxDecoration(
                gradient: LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    stops: [0.0, 0.28],
                    colors: [Color(0x99000000), Color(0x00000000)]))),
        // Tirador
        Positioned(
            top: 10,
            left: 0,
            right: 0,
            child: Center(
                child: Container(
                    width: 38,
                    height: 4,
                    decoration: BoxDecoration(
                        color: Colors.white54,
                        borderRadius: BorderRadius.circular(2))))),
        // Cerrar, en círculo translúcido como la flecha de volver de las fichas.
        Positioned(
            top: 14,
            right: 14,
            child: SizedBox(
                width: 36,
                height: 36,
                child: Material(
                    color: const Color(0x66000000),
                    shape: const CircleBorder(),
                    child: IconButton(
                        padding: EdgeInsets.zero,
                        tooltip: 'Cerrar',
                        icon: const Icon(Icons.close_rounded, size: 20),
                        onPressed: () => Navigator.maybePop(context))))),
        Positioned(
            left: 20,
            right: 20,
            bottom: 10,
            child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                mainAxisSize: MainAxisSize.min,
                children: [
                  Row(mainAxisSize: MainAxisSize.min, children: [
                    Container(
                        width: 18,
                        height: 2,
                        decoration: BoxDecoration(
                            color: _accent,
                            borderRadius: BorderRadius.circular(2))),
                    const SizedBox(width: 8),
                    Flexible(
                        child: Text(
                            '${u.isTv ? 'SERIE' : 'PELÍCULA'} · PRÓXIMAMENTE',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: const TextStyle(
                                fontSize: 11,
                                fontWeight: FontWeight.w700,
                                letterSpacing: 2.0,
                                color: Colors.white70))),
                  ]),
                  const SizedBox(height: 10),
                  title,
                ])),
      ]),
    );
  }

  /// Etiqueta roja con la cuenta atrás (igual que la de la carátula).
  Widget _countdown() => Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
      decoration:
          BoxDecoration(color: _accent, borderRadius: BorderRadius.circular(6)),
      child: Text(u.whenLabel(),
          style: const TextStyle(
              fontSize: 11.5,
              fontWeight: FontWeight.w800,
              letterSpacing: 0.8,
              color: Colors.white)));

  /// "Estreno: 25 de diciembre de 2026 · Temporada 2" en una sola línea discreta.
  Widget _metaLine() {
    final parts = [
      if (u.dateLabel.isNotEmpty) 'Estreno: ${u.dateLabel}',
      if (u.note.isNotEmpty) u.note,
    ];
    if (parts.isEmpty) return const SizedBox();
    final spans = <InlineSpan>[];
    for (var i = 0; i < parts.length; i++) {
      if (i > 0) {
        spans.add(const TextSpan(
            text: '   ·   ', style: TextStyle(color: Colors.white24)));
      }
      spans.add(TextSpan(text: parts[i]));
    }
    return Text.rich(TextSpan(
        style: const TextStyle(
            color: Colors.white60, fontSize: 13.5, letterSpacing: 0.2),
        children: spans));
  }

  /// Botón blanco en píldora, igual que "Reproducir" de las fichas.
  Widget _trailerButton(bool tv) => FilledButton.icon(
      autofocus: tv,
      style: FilledButton.styleFrom(
              backgroundColor: Colors.white,
              foregroundColor: Colors.black,
              shape: const StadiumBorder(),
              padding: const EdgeInsets.symmetric(horizontal: 24, vertical: 14),
              textStyle: const TextStyle(
                  fontWeight: FontWeight.w700, letterSpacing: 0.2))
          .copyWith(side: const WidgetStatePropertyAll(BorderSide.none)),
      onPressed: () => setState(() => _trailer = true),
      icon: const Icon(Icons.play_arrow_rounded, size: 24),
      label: const Text('Ver tráiler'));

  /// Título de sección con la barrita roja (igual que en las filas del inicio).
  Widget _sectionTitle(String t) => Row(children: [
        Container(
            width: 3,
            height: 16,
            decoration: BoxDecoration(
                color: _accent, borderRadius: BorderRadius.circular(2))),
        const SizedBox(width: 10),
        Text(t,
            style: const TextStyle(
                fontSize: 18, fontWeight: FontWeight.w700, letterSpacing: 0.2)),
      ]);

  Widget _episode(UpcomingEpisode e) => Container(
      margin: const EdgeInsets.only(bottom: 8),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 11),
      decoration: BoxDecoration(
          color: const Color(0x0FFFFFFF),
          borderRadius: BorderRadius.circular(12)),
      child: Row(children: [
        Container(
            padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
            decoration: BoxDecoration(
                color: Colors.white10, borderRadius: BorderRadius.circular(6)),
            child: Text(e.code,
                style: const TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w800,
                    letterSpacing: 0.4,
                    color: Colors.white70))),
        const SizedBox(width: 12),
        Expanded(
            child: Text(e.title.isEmpty ? 'Capítulo ${e.episode}' : e.title,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(
                    fontWeight: FontWeight.w600, fontSize: 14.5))),
      ]));

  @override
  Widget build(BuildContext context) {
    final tv = ref.watch(tvModeProvider);
    final cat = ref.watch(catalogProvider);
    final palUrl = u.backdropUrl ?? (u.hasOwnPoster ? null : u.posterUrl);
    final pal = palUrl == null
        ? null
        : ref.watch(_upcomingPaletteProvider(palUrl)).valueOrNull;
    final poster = _poster();

    return ClipRRect(
      borderRadius: BorderRadius.circular(24),
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 600),
        curve: Curves.easeOut,
        decoration: _decoration(pal),
        child: LayoutBuilder(
          builder: (context, c) => SingleChildScrollView(
            controller: widget.controller,
            physics: const AlwaysScrollableScrollPhysics(),
            child:
                Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              _hero(c.maxWidth),
              Padding(
                padding: const EdgeInsets.fromLTRB(20, 14, 20, 28),
                child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Wrap(
                          spacing: 12,
                          runSpacing: 8,
                          crossAxisAlignment: WrapCrossAlignment.center,
                          children: [_countdown(), _metaLine()]),
                      if (u.tmdbId != null && cat != null) ...[
                        const SizedBox(height: 20),
                        if (_trailer)
                          ClipRRect(
                              borderRadius: BorderRadius.circular(14),
                              child: TrailerPlayer(
                                  catalog: cat,
                                  tmdbId: u.tmdbId!,
                                  title: u.title,
                                  year: u.date?.year,
                                  type: u.type,
                                  autoplay: true,
                                  tv: tv))
                        else
                          _trailerButton(tv),
                      ],
                      if (poster != null || u.overview.isNotEmpty) ...[
                        const SizedBox(height: 26),
                        Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              if (poster != null)
                                Padding(
                                    padding: const EdgeInsets.only(right: 16),
                                    child: DecoratedBox(
                                        decoration: BoxDecoration(
                                            borderRadius:
                                                BorderRadius.circular(10),
                                            boxShadow: const [
                                              BoxShadow(
                                                  color: Color(0x66000000),
                                                  blurRadius: 10,
                                                  offset: Offset(0, 4))
                                            ]),
                                        child: ClipRRect(
                                            borderRadius:
                                                BorderRadius.circular(10),
                                            child: SizedBox(
                                                width: 104,
                                                child: AspectRatio(
                                                    aspectRatio: 2 / 3,
                                                    child: poster))))),
                              Expanded(
                                  child: u.overview.isNotEmpty
                                      ? _Overview(u.overview)
                                      : const Text(
                                          'Sinopsis aún no disponible.',
                                          style: TextStyle(
                                              fontStyle: FontStyle.italic,
                                              color: Colors.white54))),
                            ]),
                      ],
                      if (u.episodes.isNotEmpty) ...[
                        const SizedBox(height: 26),
                        _sectionTitle(u.episodes.length == 1
                            ? 'Capítulo que sale ese día'
                            : 'Capítulos que salen ese día'),
                        const SizedBox(height: 12),
                        for (final e in u.episodes) _episode(e),
                      ],
                      const SizedBox(height: 30),
                      UpcomingComments(
                          api: widget.api, itemKey: u.key, title: u.title),
                    ]),
              ),
            ]),
          ),
        ),
      ),
    );
  }
}

/// Difumina la imagen de la cabecera hacia abajo dejando ver el degradado de detrás
/// (mismo recorrido que en las fichas).
Widget _fadeOut(Widget image) => ShaderMask(
    blendMode: BlendMode.dstIn,
    shaderCallback: (r) => const LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            stops: [
              0.30,
              0.45,
              0.58,
              0.70,
              0.81,
              0.90,
              0.96,
              1.0
            ],
            colors: [
              Color(0xFFFFFFFF),
              Color(0xDBFFFFFF),
              Color(0xAAFFFFFF),
              Color(0x73FFFFFF),
              Color(0x3BFFFFFF),
              Color(0x14FFFFFF),
              Color(0x00FFFFFF),
              Color(0x00FFFFFF)
            ]).createShader(r),
    child: Padding(padding: const EdgeInsets.only(bottom: 3), child: image));

/// Sinopsis plegable: si es larga se corta y aparece solo una flechita sutil (v / ^).
class _Overview extends StatefulWidget {
  const _Overview(this.text);
  final String text;
  @override
  State<_Overview> createState() => _OverviewState();
}

class _OverviewState extends State<_Overview> {
  static const _lines = 6;
  static const _style =
      TextStyle(fontSize: 15, height: 1.55, color: Colors.white70);
  bool _open = false;

  @override
  Widget build(BuildContext context) {
    final scaler = MediaQuery.textScalerOf(context);
    return LayoutBuilder(builder: (context, c) {
      final tp = TextPainter(
          text: TextSpan(text: widget.text, style: _style),
          maxLines: _lines,
          textScaler: scaler,
          textDirection: TextDirection.ltr)
        ..layout(maxWidth: c.maxWidth);
      final long = tp.didExceedMaxLines;
      return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text(widget.text,
            maxLines: (_open || !long) ? null : _lines,
            overflow:
                (_open || !long) ? TextOverflow.visible : TextOverflow.ellipsis,
            style: _style),
        if (long)
          InkWell(
              borderRadius: BorderRadius.circular(20),
              onTap: () => setState(() => _open = !_open),
              child: Padding(
                  padding: const EdgeInsets.only(top: 2, right: 12),
                  child: Icon(
                      _open
                          ? Icons.keyboard_arrow_up_rounded
                          : Icons.keyboard_arrow_down_rounded,
                      size: 28,
                      color: Colors.white38))),
      ]);
    });
  }
}