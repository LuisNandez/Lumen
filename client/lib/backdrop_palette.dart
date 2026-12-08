import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import 'core.dart' show apiProvider;

// ===========================================================================
//  Colores dominantes de la portada horizontal (para el fondo degradado de las fichas).
//  Se calcula en el cliente con la misma imagen que ya pinta la cabecera (la caché de
//  imágenes la comparte), así que no hace falta que el servidor guarde nada y funciona
//  también con el servidor Dart.
// ===========================================================================

/// Dos colores dominantes (sin oscurecer) de la imagen de [url]; null si no se pudo leer.
/// Se guarda por URL, así que la URL con `?v=` renueva el resultado al cambiar la imagen.
final backdropPaletteProvider =
    FutureProvider.family<List<Color>?, String>((ref, url) async {
  final api = ref.watch(apiProvider);
  if (api == null) return null;
  try {
    return await dominantColors(NetworkImage(url, headers: api.authHeaders));
  } catch (_) {
    return null;
  }
});

Future<ui.Image> _load(ImageProvider p) {
  final done = Completer<ui.Image>();
  final stream = p.resolve(ImageConfiguration.empty);
  late ImageStreamListener l;
  l = ImageStreamListener((info, _) {
    // clone(): la imagen de la caché puede liberarse mientras la leemos.
    if (!done.isCompleted) done.complete(info.image.clone());
    stream.removeListener(l);
  }, onError: (e, s) {
    if (!done.isCompleted) done.completeError(e, s);
    stream.removeListener(l);
  });
  stream.addListener(l);
  return done.future.timeout(const Duration(seconds: 20));
}

/// Los dos tonos más presentes y vistosos de la imagen: el 2.º siempre es de otro tono
/// que el 1.º (si la imagen es casi de un solo color, se deriva girando el tono).
Future<List<Color>?> dominantColors(ImageProvider p) async {
  final img = await _load(p);
  try {
    // Se reduce a ~48 px de ancho: de sobra para saber qué colores hay.
    const w = 48;
    final h = math.max(1, (w * img.height / img.width).round());
    final rec = ui.PictureRecorder();
    Canvas(rec).drawImageRect(
        img,
        Rect.fromLTWH(0, 0, img.width.toDouble(), img.height.toDouble()),
        Rect.fromLTWH(0, 0, w.toDouble(), h.toDouble()),
        Paint()..filterQuality = FilterQuality.medium);
    final small = await rec.endRecording().toImage(w, h);
    final bytes = await small.toByteData(format: ui.ImageByteFormat.rawRgba);
    small.dispose();
    if (bytes == null) return null;

    // Cubos de 4x4x4 en RGB: cuenta ponderada (los colores vivos pesan más que los
    // apagados) y suma real para promediar el color del cubo.
    final score = <int, double>{};
    final sum = <int, List<double>>{}; // r, g, b, n
    for (var i = 0; i < w * h; i++) {
      final r = bytes.getUint8(i * 4),
          g = bytes.getUint8(i * 4 + 1),
          b = bytes.getUint8(i * 4 + 2),
          a = bytes.getUint8(i * 4 + 3);
      if (a < 200) continue;
      final hsl = HSLColor.fromColor(Color.fromARGB(255, r, g, b));
      // Fuera negros y blancos casi puros: no dan "color" al fondo.
      if (hsl.lightness < 0.08 || hsl.lightness > 0.93) continue;
      final k = ((r >> 6) << 4) | ((g >> 6) << 2) | (b >> 6);
      score[k] = (score[k] ?? 0) + 0.25 + hsl.saturation;
      final s = sum.putIfAbsent(k, () => [0, 0, 0, 0]);
      s[0] += r;
      s[1] += g;
      s[2] += b;
      s[3] += 1;
    }
    if (score.isEmpty) return null;

    final ranked = score.keys.toList()
      ..sort((a, b) => score[b]!.compareTo(score[a]!));
    Color avg(int k) {
      final s = sum[k]!;
      return Color.fromARGB(255, (s[0] / s[3]).round(), (s[1] / s[3]).round(),
          (s[2] / s[3]).round());
    }

    final first = avg(ranked.first);
    final f = HSLColor.fromColor(first);
    Color? second;
    for (final k in ranked.skip(1)) {
      final c = avg(k), hc = HSLColor.fromColor(c);
      // Distancia de tono (círculo de 360°); los tonos casi grises no cuentan como "otro".
      var dh = (hc.hue - f.hue).abs();
      if (dh > 180) dh = 360 - dh;
      if (dh >= 28 && hc.saturation >= 0.15) {
        second = c;
        break;
      }
    }
    // Imagen casi monocolor: el 2.º es el mismo tono girado, para que el degradado exista.
    second ??= f.withHue((f.hue + 35) % 360).toColor();
    return [first, second];
  } finally {
    img.dispose();
  }
}
