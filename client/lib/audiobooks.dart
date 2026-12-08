import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared/audiobook.dart';
import 'api.dart';
import 'backdrop_palette.dart' show dominantColors;
import 'book_cache.dart';
import 'book_downloads.dart';
import 'book_playback.dart';
import 'comments.dart';
import 'core.dart';
import 'downloads.dart' show confirmAction;
import 'remote.dart' show serverOfflineProvider;
import 'tv.dart';

const _bg = Color(0xff141414), _accent = Color(0xffe50914);
final audioBooksProvider =
    FutureProvider.autoDispose<List<AudioBook>>((ref) async {
  final api = ref.watch(apiProvider);
  if (api == null) return [];
  await ref.watch(libraryProvider.future);
  return api.audioBooks();
});

String _profileOf(ProviderContainer ct) =>
    ct.read(prefsProvider).getString('profile_username') ?? '';

String _profile(WidgetRef ref) =>
    ref.read(prefsProvider).getString('profile_username') ?? '';

/// Only consumes a notification link after the normal profile gate has opened.
class BookNotificationGate extends ConsumerStatefulWidget {
  const BookNotificationGate({super.key, required this.child});
  final Widget child;
  @override
  ConsumerState<BookNotificationGate> createState() =>
      _BookNotificationGateState();
}

class _BookNotificationGateState extends ConsumerState<BookNotificationGate>
    with WidgetsBindingObserver {
  @override
  void initState() {
    super.initState();
    if (!Platform.isAndroid) return;
    WidgetsBinding.instance.addObserver(this);
    BookPlayback.channel.setMethodCallHandler((call) async {
      if (call.method == 'notificationTap') await _open();
    });
    WidgetsBinding.instance.addPostFrameCallback((_) => _open());
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) _open();
  }

  Future<void> _open() async {
    if (!mounted) return;
    final raw = await BookPlayback.channel.invokeMethod<String>('takeLink');
    if (!mounted || raw == null) return;
    final data = jsonDecode(raw) as Map;
    var book = AudioBook.fromJson(data['book']);
    final api = ref.read(apiProvider);
    if (api == null || listeningKey(api, _profile(ref), book) != data['key'])
      return;
    try {
      final fresh = (await api.audioBooks()).where((b) => b.id == book.id);
      if (fresh.isNotEmpty) book = fresh.first;
    } catch (_) {}
    if (!mounted) return;
    final nav = Navigator.of(context);
    final target = 'audio/${book.id}';
    var same = false;
    nav.popUntil((route) {
      same = route.settings.name == target;
      return same || route.isFirst;
    });
    if (!same && mounted) openBook(context, api, book, expand: true);
  }

  @override
  void dispose() {
    if (Platform.isAndroid) {
      WidgetsBinding.instance.removeObserver(this);
      BookPlayback.channel.setMethodCallHandler(null);
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => widget.child;
}

void openBook(BuildContext context, Api api, AudioBook book,
        {bool expand = false}) =>
    Navigator.of(context).push(MaterialPageRoute(
        settings: RouteSettings(name: 'audio/${book.id}'),
        builder: (_) => _BookPage(api: api, book: book, expand: expand)));

Widget _badge() => Container(
    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
    decoration: BoxDecoration(
        color: const Color(0xda171719),
        borderRadius: BorderRadius.circular(20),
        border: Border.all(color: Colors.white24, width: .7)),
    child: const Row(mainAxisSize: MainAxisSize.min, children: [
      Icon(Icons.headphones_rounded, size: 13, color: Colors.white),
      SizedBox(width: 5),
      Text('Audiolibro',
          style: TextStyle(
              color: Colors.white, fontSize: 11, fontWeight: FontWeight.w600))
    ]));

Widget _chip(String text) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
    decoration: BoxDecoration(
        color: Colors.white12, borderRadius: BorderRadius.circular(20)),
    child: Text(text,
        style: const TextStyle(
            color: Colors.white70, fontSize: 11, fontWeight: FontWeight.w600)));

Widget _art(Api api, AudioBook book, BookCopy? copy,
    {bool wide = false, int? width}) {
  final useWide = wide && book.backdrop != null;
  final id = useWide ? book.backdrop : (book.poster ?? book.backdrop);
  const fallback = DecoratedBox(
      decoration: BoxDecoration(
          gradient: LinearGradient(
              begin: Alignment.topLeft,
              end: Alignment.bottomRight,
              colors: [Color(0xff40252b), Color(0xff201f24)])),
      child: Center(
          child:
              Icon(Icons.headphones_rounded, size: 42, color: Colors.white38)));
  if (id == null) return fallback;
  final file = copy?.asset(id);
  if (file != null && file.existsSync())
    return Image.file(file,
        fit: BoxFit.cover,
        cacheWidth: width ?? (wide ? 1280 : 300),
        errorBuilder: (_, __, ___) => fallback);
  return Image.network(
      api.bookArtUrl(book, id == book.poster ? 'poster' : 'backdrop'),
      headers: api.authHeaders,
      fit: BoxFit.cover,
      cacheWidth: width ?? (wide ? 1280 : 300),
      errorBuilder: (_, __, ___) => fallback);
}

class AudioBookCard extends ConsumerWidget {
  const AudioBookCard(
      {super.key,
      required this.api,
      required this.book,
      this.width,
      this.focusNode});
  final Api api;
  final AudioBook book;
  final double? width;
  final FocusNode? focusNode;
  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final copy =
        ref.watch(bookDownloadsProvider.select((d) => d.readyFor(book.id)));
    final tv = ref.watch(tvModeProvider);
    void open() => openBook(context, api, book);
    final card = SizedBox(
        width: width,
        child: AspectRatio(
            aspectRatio: 2 / 3,
            child: ClipRRect(
                borderRadius: BorderRadius.circular(10),
                child: Stack(fit: StackFit.expand, children: [
                  _art(api, book, copy),
                  const DecoratedBox(
                      decoration: BoxDecoration(
                          gradient: LinearGradient(
                              begin: Alignment.topCenter,
                              end: Alignment.bottomCenter,
                              stops: [.48, 1],
                              colors: [Colors.transparent, Colors.black87]))),
                  Positioned(left: 7, top: 7, child: _badge()),
                  Positioned(
                      left: 10,
                      right: 10,
                      bottom: 10,
                      child: Text(book.title,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(
                              fontWeight: FontWeight.w700,
                              height: 1.12,
                              color: Colors.white))),
                  if (!tv)
                    Material(
                        color: Colors.transparent, child: InkWell(onTap: open))
                ]))));
    return tv
        ? TvFocusable(focusNode: focusNode, onTap: open, child: card)
        : card;
  }
}

const _sheetBg = Color(0xff212123);

String _time(int ms) {
  final s = Duration(milliseconds: ms < 0 ? 0 : ms);
  final sec = (s.inSeconds % 60).toString().padLeft(2, '0');
  return s.inHours == 0
      ? '${s.inMinutes}:$sec'
      : '${s.inHours}:${(s.inMinutes % 60).toString().padLeft(2, '0')}:$sec';
}

String _speedLabel(double s) =>
    '${s == s.roundToDouble() ? s.toStringAsFixed(0) : s}×';

String _sleepText(int ms) => ms < 0
    ? 'Fin del capítulo'
    : ms == 0
        ? ''
        : 'Quedan ${(ms / 60000).ceil()} min';

/// Color de fondo del reproductor: el tono de la portada, oscurecido para que el texto
/// blanco se lea siempre.
Color _tint(List<Color>? cs, [double light = .3]) {
  final base = cs == null || cs.isEmpty ? const Color(0xff5a2a33) : cs.first;
  final h = HSLColor.fromColor(base);
  return h
      .withSaturation(h.saturation.clamp(.25, .7).toDouble())
      .withLightness(light)
      .toColor();
}

/// Fondo degradado de las fichas (igual que en películas y series): los dos colores
/// dominantes de la portada, en diagonal, con la luminosidad bajada para que el texto
/// blanco se lea siempre.
const double _tintMaxLight = .27, _tintMinLight = .11;
Color _ficheTint(Color c) {
  final h = HSLColor.fromColor(c);
  final sat = (h.saturation * .9).clamp(0.0, .65).toDouble();
  final light = _tintMinLight + (_tintMaxLight - _tintMinLight) * (sat / .65);
  return h.withSaturation(sat).withLightness(light).toColor();
}

BoxDecoration _ficheDeco(List<Color>? pal) {
  // Siempre dos colores: así AnimatedContainer funde del liso al degradado.
  final cs = pal != null && pal.length >= 2
      ? [_ficheTint(pal[0]), _ficheTint(pal[1])]
      : const [_bg, _bg];
  return BoxDecoration(
      gradient: LinearGradient(
          begin: Alignment.topLeft, end: Alignment.bottomRight, colors: cs));
}

/// Difumina la imagen de la cabecera hacia abajo dejando ver el degradado de detrás.
Widget _fadeOut(Widget image) => ShaderMask(
    blendMode: BlendMode.dstIn,
    shaderCallback: (r) => const LinearGradient(
            begin: Alignment.topCenter,
            end: Alignment.bottomCenter,
            stops: [.30, .45, .58, .70, .81, .90, .96, 1.0],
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

/// Estado de escucha compartido por la ficha, el mini reproductor y el reproductor grande.
class _Listen extends ChangeNotifier with WidgetsBindingObserver {
  _Listen(this._ct, this.api, this.book)
      : key = listeningKey(api, _profileOf(_ct), book) {
    WidgetsBinding.instance.addObserver(this);
    BookPlayback.savedSpeed().then((v) {
      _saved = v;
      _notify();
    });
    watch();
  }
  final ProviderContainer _ct;
  final Api api;
  final AudioBook book;
  final String key;
  ListeningState state = const ListeningState();
  bool busy = false, loaded = false;
  String? error;
  List<Color>? colors;
  bool _reading = false, _disposed = false, _paletteTried = false;
  double _saved = 1.0;
  int _posMs = 0;
  DateTime _posAt = DateTime.now();
  Timer? _timer;

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  double get speed => state.active ? state.speed : _saved;
  int get index => book.tracks.indexWhere((t) => t.id == state.track);
  bool get hasMark => index >= 0 && !state.ended;
  int get current => hasMark ? index : 0;
  bool get playing => state.active && state.playing;
  bool canPlay(BookCopy? copy, bool offline) =>
      loaded && !busy && (copy != null || !offline);

  /// Posición actual interpolada entre lecturas, para que la barra avance con fluidez.
  int get position {
    var p = _posMs;
    if (playing) {
      p += (DateTime.now().difference(_posAt).inMilliseconds * state.speed)
          .round();
    }
    final d = state.duration;
    if (d > 0 && p > d) p = d;
    return p < 0 ? 0 : p;
  }

  // ---- Ciclo de vida: el que suena se queda vivo (mini reproductor global) ----------------
  int _attached = 0;
  bool get _live => loaded && state.active && !state.ended;

  /// La ficha o el reproductor grande lo están usando: no se libera.
  void attach() => _attached++;
  void detach() {
    _attached--;
    _maybeRelease();
  }

  void _maybeRelease() {
    if (_disposed || _attached > 0) return;
    if (identical(_playing.value, this) && _live) {
      return; // sigue sonando: lo conserva el mini reproductor
    }
    dispose();
  }

  /// Se quita de «el que suena» fuera del desmontaje del árbol (si no, los widgets que
  /// escuchan intentarían redibujarse con el árbol bloqueado).
  void _clearHolder() {
    if (!identical(_playing.value, this)) return;
    scheduleMicrotask(() {
      if (identical(_playing.value, this)) _playing.value = null;
    });
  }

  void _syncHolder() {
    if (_disposed) return;
    if (_live && !identical(_playing.value, this)) {
      final old = _playing.value;
      _playing.value = this;
      _miniMode.value = _MiniMode.bar;
      loadPalette(_ct.read(bookDownloadsProvider).readyFor(book.id));
      old?._maybeRelease();
    } else if (!_live && identical(_playing.value, this)) {
      _maybeRelease();
    }
  }

  /// Controlador para una ficha: reutiliza el que ya está sonando si es el mismo libro.
  static _Listen forPage(ProviderContainer ct, Api api, AudioBook book) {
    final cur = _playing.value;
    final key = listeningKey(api, _profileOf(ct), book);
    if (cur != null &&
        !cur._disposed &&
        cur.key == key &&
        cur.book.revision == book.revision) return cur;
    return _Listen(ct, api, book);
  }

  void watch() {
    refresh();
    _timer?.cancel();
    _timer =
        Timer.periodic(const Duration(milliseconds: 700), (_) => refresh());
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState s) {
    if (s == AppLifecycleState.resumed) {
      watch();
    } else {
      _timer?.cancel();
    }
  }

  Future<void> refresh() async {
    if (_reading || _disposed) return;
    _reading = true;
    try {
      final s = await BookPlayback.status(key);
      if (_disposed) return;
      _posMs = s.position;
      _posAt = DateTime.now();
      if (!loaded ||
          s.track != state.track ||
          s.position ~/ 1000 != state.position ~/ 1000 ||
          s.duration != state.duration ||
          s.playing != state.playing ||
          s.active != state.active ||
          s.ended != state.ended ||
          s.local != state.local ||
          s.error != state.error ||
          s.speed != state.speed ||
          (s.sleep < 0) != (state.sleep < 0) ||
          s.sleep ~/ 1000 != state.sleep ~/ 1000) {
        state = s;
        loaded = true;
        _notify();
      }
      _syncHolder();
    } catch (_) {
      if (!_disposed) {
        loaded = true;
        error = 'No se pudo consultar el reproductor.';
        _notify();
      }
    } finally {
      _reading = false;
    }
  }

  /// Para operaciones lentas (abrir el libro, borrar la descarga): bloquea los botones.
  Future<void> run(Future<void> Function() f) async {
    if (busy) return;
    busy = true;
    error = null;
    _notify();
    try {
      await f();
      await refresh();
    } catch (_) {
      if (!_disposed) {
        error = 'No se pudo reproducir la pista. Vuelve a intentarlo.';
      }
    } finally {
      busy = false;
      _notify();
    }
  }

  /// Para controles rápidos (saltar, adelantar…): no bloquean, así se pueden pulsar seguidos.
  Future<void> cmd(String action, [int value = 0]) async {
    try {
      await BookPlayback.command(key, action, value);
      await refresh();
    } catch (_) {
      if (!_disposed) {
        error = 'No se pudo controlar el reproductor.';
        _notify();
      }
    }
  }

  Future<void> play([int? i]) => run(() async {
        // Empezar a escuchar de nuevo devuelve el mini reproductor si estaba escondido.
        if (identical(_playing.value, this) && !(state.active && state.playing)) {
          _miniMode.value = _MiniMode.bar;
        }
        final copy = _ct.read(bookDownloadsProvider).readyFor(book.id);
        if (i == null && state.active && state.playing) {
          await BookPlayback.command(key, 'pause');
          return;
        }
        final onDisk = copy != null &&
            book.tracks.every((t) => copy.asset(t.id).existsSync());
        // Si el libro cambió (p. ej. se añadió un capítulo) la cola que ya está
        // en memoria tiene las pistas antiguas: hay que reconstruirla.
        if (state.active &&
            !state.ended &&
            state.error == null &&
            state.local == onDisk &&
            state.revision == book.revision) {
          await BookPlayback.command(key, i == null ? 'play' : 'jump', i ?? 0);
        } else {
          await BookPlayback.open(api, book, key, copy, index: i ?? -1);
        }
      });

  /// Como en Spotify: pasados 3 s, «anterior» vuelve al principio del capítulo.
  Future<void> previous() =>
      state.position > 3000 || position > 3000 ? cmd('seek', 0) : cmd('previous');

  Future<void> setSpeed(double v) async {
    _saved = v;
    try {
      await BookPlayback.setSpeed(key, v);
    } catch (_) {}
    await refresh();
    _notify();
  }

  Future<void> setSleep(int v) => cmd('sleep', v);

  Future<void> loadPalette(BookCopy? copy) async {
    if (colors != null || _paletteTried) return;
    _paletteTried = true;
    final id = book.poster ?? book.backdrop;
    if (id == null) return;
    try {
      final file = copy?.asset(id);
      ImageProvider p;
      if (file != null && file.existsSync()) {
        p = FileImage(file);
      } else {
        p = NetworkImage(
            api.bookArtUrl(book, id == book.poster ? 'poster' : 'backdrop'),
            headers: api.authHeaders);
      }
      colors = await dominantColors(p);
      _notify();
    } catch (_) {}
  }

  @override
  void dispose() {
    _disposed = true;
    _clearHolder();
    _timer?.cancel();
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }
}

/// Barras de «sonando ahora» que bailan mientras se reproduce.
class _Eq extends StatefulWidget {
  const _Eq({required this.playing});
  final bool playing;
  @override
  State<_Eq> createState() => _EqState();
}

class _EqState extends State<_Eq> with SingleTickerProviderStateMixin {
  late final AnimationController _ctl = AnimationController(
      vsync: this, duration: const Duration(milliseconds: 900));
  @override
  void initState() {
    super.initState();
    if (widget.playing) _ctl.repeat();
  }

  @override
  void didUpdateWidget(_Eq old) {
    super.didUpdateWidget(old);
    if (widget.playing && !_ctl.isAnimating) {
      _ctl.repeat();
    } else if (!widget.playing && _ctl.isAnimating) {
      _ctl.stop();
    }
  }

  @override
  void dispose() {
    _ctl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
      animation: _ctl,
      builder: (_, __) => SizedBox(
          width: 18,
          height: 16,
          child: Row(
              mainAxisAlignment: MainAxisAlignment.spaceBetween,
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                for (var i = 0; i < 3; i++)
                  Container(
                      width: 4,
                      height: 4 +
                          12 *
                              (widget.playing
                                  ? .5 +
                                      .5 *
                                          math.sin(_ctl.value * 2 * math.pi +
                                              i * 2.1)
                                  : .45),
                      decoration: BoxDecoration(
                          color: _accent,
                          borderRadius: BorderRadius.circular(1.5)))
              ])));
}

void _openPlayer(BuildContext context, _Listen c) =>
    _pushPlayer(Navigator.of(context), c);

void _pushPlayer(NavigatorState nav, _Listen c) {
  nav.push(PageRouteBuilder<void>(
      settings: RouteSettings(name: 'audio-player/${c.book.id}'),
      transitionDuration: const Duration(milliseconds: 320),
      reverseTransitionDuration: const Duration(milliseconds: 260),
      pageBuilder: (_, __, ___) => _NowPlaying(c: c),
      transitionsBuilder: (_, a, __, child) => SlideTransition(
          position: Tween<Offset>(begin: const Offset(0, 1), end: Offset.zero)
              .chain(CurveTween(curve: Curves.easeOutCubic))
              .animate(a),
          child: child)));
}

/// Mini reproductor: una tarjeta flotante con portada, capítulo, play/pausa y progreso.
/// Toca para abrir el reproductor grande; desliza para esconderla (ver [_SwipeAway]).
class _MiniPlayer extends StatelessWidget {
  const _MiniPlayer(
      {required this.c,
      required this.copy,
      required this.canPlay,
      required this.onOpen,
      this.safe = true});
  final _Listen c;
  final BookCopy? copy;
  final bool canPlay, safe;
  final VoidCallback onOpen;
  @override
  Widget build(BuildContext context) {
    final book = c.book, st = c.state;
    final chapter =
        book.tracks.isEmpty ? book.title : book.tracks[c.current].title;
    final dur = st.duration > 0 ? st.duration : 1;
    final frac = (c.position / dur).clamp(0.0, 1.0).toDouble();
    return SafeArea(
        top: false,
        bottom: safe,
        child: Padding(
            padding: const EdgeInsets.fromLTRB(8, 4, 8, 6),
            child: Material(
                color: _tint(c.colors, .24),
                elevation: 6,
                shadowColor: Colors.black87,
                borderRadius: BorderRadius.circular(12),
                clipBehavior: Clip.antiAlias,
                child: InkWell(
                    onTap: onOpen,
                    child: Stack(children: [
                      Padding(
                          padding: const EdgeInsets.fromLTRB(8, 7, 2, 10),
                          child: Row(children: [
                            ClipRRect(
                                borderRadius: BorderRadius.circular(6),
                                child: SizedBox(
                                    width: 40,
                                    height: 40,
                                    child: _art(c.api, book, copy))),
                            const SizedBox(width: 10),
                            Expanded(
                                child: Column(
                                    crossAxisAlignment:
                                        CrossAxisAlignment.start,
                                    mainAxisSize: MainAxisSize.min,
                                    children: [
                                  Text(chapter,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: const TextStyle(
                                          fontWeight: FontWeight.w700,
                                          fontSize: 13.5,
                                          color: Colors.white)),
                                  Text(
                                      book.author.isNotEmpty
                                          ? book.author
                                          : book.title,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: const TextStyle(
                                          fontSize: 12,
                                          color: Colors.white70))
                                ])),
                            // Sin tooltip: este widget puede vivir fuera del Navigator
                            // (sin Overlay), donde un Tooltip fallaría.
                            IconButton(
                                color: Colors.white,
                                iconSize: 30,
                                onPressed: canPlay ? () => c.play() : null,
                                icon: Icon(c.playing
                                    ? Icons.pause_rounded
                                    : Icons.play_arrow_rounded))
                          ])),
                      Positioned(
                          left: 10,
                          right: 10,
                          bottom: 0,
                          child: ClipRRect(
                              borderRadius: BorderRadius.circular(2),
                              child: TweenAnimationBuilder<double>(
                                  tween: Tween(end: frac),
                                  duration: const Duration(milliseconds: 700),
                                  builder: (_, v, __) =>
                                      LinearProgressIndicator(
                                          value: v,
                                          minHeight: 2.5,
                                          color: Colors.white,
                                          backgroundColor: Colors.white24))))
                    ])))));
  }
}

// ===========================================================================
//  Mini reproductor global: persiste en toda la app mientras suena un audiolibro.
//
//  - En las pestañas (Inicio / Sala / Peticiones / Cuenta) va justo encima de la barra
//    inferior ([BookMiniSlot], dentro de HomeShell): empuja el contenido, no lo tapa.
//  - En cualquier pantalla abierta encima (fichas, ajustes...) va pegado abajo y la
//    pantalla se acorta lo justo ([BookMiniHost], por encima del Navigator).
//  - No se muestra con un video en pantalla ni con el reproductor grande abierto.
//  - Deslizarlo (abajo o a los lados) lo reduce a una burbuja con la portada; deslizar la
//    burbuja la quita hasta que vuelva a empezar un audio. Tocar la burbuja lo restaura.
//  - En TV no se usa (ahí el mini reproductor vive solo en la ficha del libro).
// ===========================================================================

enum _MiniMode { bar, bubble, gone }

/// Controlador del audiolibro que está sonando (null = ninguno).
final _playing = ValueNotifier<_Listen?>(null);
final _miniMode = ValueNotifier<_MiniMode>(_MiniMode.bar);

typedef _NavInfo = ({int depth, String? top});

/// Pantallas (rutas de página) abiertas y nombre de la de arriba.
final _navInfo = ValueNotifier<_NavInfo>((depth: 0, top: null));

/// Cuántas pantallas de video hay abiertas (el mini reproductor se esconde con video).
final bookVideoOpen = ValueNotifier<int>(0);
void bookVideoScreen(bool open) => scheduleMicrotask(() =>
    bookVideoOpen.value = math.max(0, bookVideoOpen.value + (open ? 1 : -1)));

final bookNavKey = GlobalKey<NavigatorState>();
final bookRouteObserver = BookRouteObserver();

class BookRouteObserver extends NavigatorObserver {
  final List<Route<dynamic>> _pages = [];
  void _publish() => scheduleMicrotask(() => _navInfo.value = (
      depth: _pages.length,
      top: _pages.isEmpty ? null : _pages.last.settings.name));

  @override
  void didPush(Route<dynamic> route, Route<dynamic>? previousRoute) {
    if (route is PageRoute) _pages.add(route);
    _publish();
  }

  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) {
    _pages.remove(route);
    _publish();
  }

  @override
  void didRemove(Route<dynamic> route, Route<dynamic>? previousRoute) {
    _pages.remove(route);
    _publish();
  }

  @override
  void didReplace({Route<dynamic>? newRoute, Route<dynamic>? oldRoute}) {
    final i = oldRoute == null ? -1 : _pages.indexOf(oldRoute);
    if (i >= 0) {
      if (newRoute is PageRoute) {
        _pages[i] = newRoute;
      } else {
        _pages.removeAt(i);
      }
    } else if (newRoute is PageRoute) {
      _pages.add(newRoute);
    }
    _publish();
  }
}

void _openPlayerGlobal(_Listen c) {
  final nav = bookNavKey.currentState;
  if (nav != null) _pushPlayer(nav, c);
}

bool _hiddenByScreen(_NavInfo n) =>
    n.top?.startsWith('audio-player/') == true || bookVideoOpen.value > 0;

bool _visible(_Listen? c) =>
    c != null && c.loaded && c.state.active && !c.state.ended;

/// Se lleva el mini reproductor con un deslizamiento (abajo o a los lados).
class _SwipeAway extends StatefulWidget {
  const _SwipeAway({required this.child, required this.onAway});
  final Widget child;
  final VoidCallback onAway;
  @override
  State<_SwipeAway> createState() => _SwipeAwayState();
}

class _SwipeAwayState extends State<_SwipeAway> {
  Offset _o = Offset.zero;
  bool _drag = false;

  @override
  Widget build(BuildContext context) {
    final fade =
        (1 - (_o.dx.abs() / 320 + _o.dy / 140)).clamp(.25, 1.0).toDouble();
    return GestureDetector(
        behavior: HitTestBehavior.translucent,
        onPanStart: (_) => setState(() => _drag = true),
        onPanUpdate: (d) => setState(() =>
            _o = Offset(_o.dx + d.delta.dx, math.max(0.0, _o.dy + d.delta.dy))),
        onPanCancel: () => setState(() {
              _drag = false;
              _o = Offset.zero;
            }),
        onPanEnd: (d) {
          final v = d.velocity.pixelsPerSecond;
          final away = _o.dx.abs() > 90 ||
              _o.dy > 38 ||
              v.dx.abs() > 700 ||
              v.dy > 600;
          if (away) {
            widget.onAway();
            setState(() {
              _drag = false;
              _o = Offset.zero;
            });
          } else {
            setState(() {
              _drag = false;
              _o = Offset.zero;
            });
          }
        },
        child: AnimatedContainer(
            duration: _drag ? Duration.zero : const Duration(milliseconds: 200),
            curve: Curves.easeOut,
            transform: Matrix4.translationValues(_o.dx, _o.dy, 0),
            child: Opacity(opacity: fade, child: widget.child)));
  }
}

class _MiniArea extends ConsumerWidget {
  const _MiniArea({required this.c, required this.safe});
  final _Listen c;
  final bool safe;
  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final copy = ref.watch(bookDownloadsProvider).readyFor(c.book.id);
    final offline = ref.watch(serverOfflineProvider);
    return _SwipeAway(
        onAway: () => _miniMode.value = _MiniMode.bubble,
        child: _MiniPlayer(
            c: c,
            copy: copy,
            canPlay: c.canPlay(copy, offline),
            safe: safe,
            onOpen: () => _openPlayerGlobal(c)));
  }
}

/// La burbuja: portada redonda con el progreso alrededor. Tocar = volver a la tarjeta.
class _MiniBubble extends ConsumerWidget {
  const _MiniBubble({required this.c});
  final _Listen c;
  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final copy = ref.watch(bookDownloadsProvider).readyFor(c.book.id);
    final dur = c.state.duration > 0 ? c.state.duration : 1;
    final frac = (c.position / dur).clamp(0.0, 1.0).toDouble();
    return _SwipeAway(
        onAway: () => _miniMode.value = _MiniMode.gone,
        child: GestureDetector(
            onTap: () => _miniMode.value = _MiniMode.bar,
            child: Container(
                width: 52,
                height: 52,
                decoration: const BoxDecoration(
                    shape: BoxShape.circle,
                    boxShadow: [
                      BoxShadow(
                          color: Colors.black54,
                          blurRadius: 12,
                          offset: Offset(0, 4))
                    ]),
                child: Stack(fit: StackFit.expand, children: [
                  Padding(
                      padding: const EdgeInsets.all(3),
                      child: ClipOval(child: _art(c.api, c.book, copy))),
                  Padding(
                      padding: const EdgeInsets.all(3),
                      child: DecoratedBox(
                          decoration: const BoxDecoration(
                              shape: BoxShape.circle, color: Colors.black38),
                          child: Icon(
                              c.playing
                                  ? Icons.graphic_eq_rounded
                                  : Icons.headphones_rounded,
                              size: 22,
                              color: Colors.white))),
                  CircularProgressIndicator(
                      value: frac,
                      strokeWidth: 2.5,
                      color: Colors.white,
                      backgroundColor: Colors.black38)
                ]))));
  }
}

/// Hueco del mini reproductor encima de la barra inferior de las pestañas.
class BookMiniSlot extends StatelessWidget {
  const BookMiniSlot({super.key});
  @override
  Widget build(BuildContext context) => ValueListenableBuilder<_Listen?>(
      valueListenable: _playing,
      builder: (_, c, __) => AnimatedBuilder(
          animation:
              Listenable.merge([if (c != null) c, _miniMode, _navInfo, bookVideoOpen]),
          builder: (_, __) {
            final bar = _visible(c) &&
                _miniMode.value == _MiniMode.bar &&
                _navInfo.value.depth <= 1 &&
                !_hiddenByScreen(_navInfo.value);
            return AnimatedSize(
                duration: const Duration(milliseconds: 220),
                alignment: Alignment.topCenter,
                child: bar
                    ? Material(
                        type: MaterialType.transparency,
                        child: _MiniArea(c: c!, safe: false))
                    : const SizedBox(width: double.infinity));
          }));
}

/// Envuelve el Navigator de la app (MaterialApp.builder): en las pantallas abiertas encima
/// de las pestañas pone el mini reproductor pegado abajo, y gestiona la burbuja.
class BookMiniHost extends StatefulWidget {
  const BookMiniHost({super.key, required this.child});
  final Widget child;
  @override
  State<BookMiniHost> createState() => _BookMiniHostState();
}

class _BookMiniHostState extends State<BookMiniHost> {
  final _childKey = GlobalKey();
  @override
  Widget build(BuildContext context) {
    final safeBottom = MediaQuery.paddingOf(context).bottom;
    return ValueListenableBuilder<_Listen?>(
        valueListenable: _playing,
        builder: (_, c, __) => AnimatedBuilder(
            animation: Listenable.merge(
                [if (c != null) c, _miniMode, _navInfo, bookVideoOpen]),
            builder: (ctx, __) {
              final nav = _navInfo.value;
              final show = _visible(c) && !_hiddenByScreen(nav);
              final bar =
                  show && _miniMode.value == _MiniMode.bar && nav.depth > 1;
              final bubble = show && _miniMode.value == _MiniMode.bubble;
              return Stack(fit: StackFit.expand, children: [
                Column(children: [
                  Expanded(
                      child: MediaQuery.removePadding(
                          context: ctx,
                          removeBottom: bar,
                          child: KeyedSubtree(
                              key: _childKey, child: widget.child))),
                  AnimatedSize(
                      duration: const Duration(milliseconds: 220),
                      alignment: Alignment.topCenter,
                      child: bar
                          ? Material(
                              type: MaterialType.transparency,
                              child: _MiniArea(c: c!, safe: true))
                          : const SizedBox(width: double.infinity))
                ]),
                if (bubble)
                  Positioned(
                      right: 12,
                      // En las pestañas, por encima de la barra inferior (64).
                      bottom: safeBottom + (nav.depth > 1 ? 0 : 64) + 12,
                      child: Material(
                          type: MaterialType.transparency,
                          child: _MiniBubble(c: c!)))
              ]);
            }));
  }
}

/// Reproductor a pantalla completa, al estilo Spotify: portada grande, fondo del color
/// de la portada, barra de progreso, ±15 s, velocidad, temporizador de sueño y capítulos.
class _NowPlaying extends ConsumerStatefulWidget {
  const _NowPlaying({required this.c});
  final _Listen c;
  @override
  ConsumerState<_NowPlaying> createState() => _NowPlayingState();
}

class _NowPlayingState extends ConsumerState<_NowPlaying> {
  _Listen get c => widget.c;
  Timer? _tick;
  double? _drag;

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  void initState() {
    super.initState();
    c.addListener(_changed);
    c.attach();
    // Redibuja a 4 fps mientras suena para que la barra avance sin saltos.
    _tick = Timer.periodic(const Duration(milliseconds: 250), (_) {
      if (mounted && c.playing && _drag == null) setState(() {});
    });
    c.loadPalette(ref.read(bookDownloadsProvider).readyFor(c.book.id));
  }

  @override
  void dispose() {
    c.removeListener(_changed);
    c.detach();
    _tick?.cancel();
    super.dispose();
  }

  Widget _pill(IconData icon, String label, VoidCallback onTap,
          {bool on = false}) =>
      TextButton.icon(
          style: TextButton.styleFrom(
              foregroundColor: Colors.white,
              backgroundColor: on ? Colors.white24 : Colors.white10,
              shape: const StadiumBorder(),
              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10)),
          onPressed: onTap,
          icon: Icon(icon, size: 18),
          label: Text(label,
              style:
                  const TextStyle(fontSize: 13, fontWeight: FontWeight.w600)));

  Widget _skip(bool back, bool enabled) {
    final fg = enabled ? Colors.white : Colors.white24;
    return IconButton(
        iconSize: 44,
        tooltip: back ? 'Retroceder 15 s' : 'Adelantar 15 s',
        onPressed: enabled ? () => c.cmd('relative', back ? -15000 : 15000) : null,
        icon: SizedBox(
            width: 44,
            height: 44,
            child: Stack(alignment: Alignment.center, children: [
              Transform.scale(
                  scaleX: back ? 1 : -1,
                  child: Icon(Icons.replay_rounded, size: 44, color: fg)),
              Padding(
                  padding: const EdgeInsets.only(top: 2),
                  child: Text('15',
                      style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w800,
                          color: fg)))
            ])));
  }

  void _speedSheet() {
    const opts = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];
    showModalBottomSheet<void>(
        context: context,
        backgroundColor: _sheetBg,
        showDragHandle: true,
        builder: (_) => AnimatedBuilder(
            animation: c,
            builder: (_, __) => SafeArea(
                child: Padding(
                    padding: const EdgeInsets.fromLTRB(20, 0, 20, 20),
                    child: Column(
                        mainAxisSize: MainAxisSize.min,
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          const Text('Velocidad de reproducción',
                              style: TextStyle(
                                  fontSize: 18, fontWeight: FontWeight.w700)),
                          const SizedBox(height: 14),
                          Wrap(spacing: 8, runSpacing: 8, children: [
                            for (final o in opts)
                              _speedChip(o, (c.speed - o).abs() < .001)
                          ])
                        ])))));
  }

  Widget _speedChip(double o, bool sel) => ChoiceChip(
      label: Text(_speedLabel(o)),
      selected: sel,
      showCheckmark: false,
      selectedColor: Colors.white,
      backgroundColor: Colors.white12,
      side: BorderSide.none,
      labelStyle: TextStyle(
          color: sel ? Colors.black : Colors.white,
          fontWeight: FontWeight.w700),
      onSelected: (_) => c.setSpeed(o));

  void _sleepSheet() {
    const mins = [5, 10, 15, 30, 45, 60];
    showModalBottomSheet<void>(
        context: context,
        backgroundColor: _sheetBg,
        showDragHandle: true,
        builder: (sheet) => AnimatedBuilder(
            animation: c,
            builder: (_, __) {
              final left = c.state.sleep;
              Widget tile(String label, int value, {bool on = false}) =>
                  ListTile(
                      title: Text(label),
                      trailing: on
                          ? const Icon(Icons.check_rounded, color: Colors.white)
                          : null,
                      onTap: () {
                        c.setSleep(value);
                        Navigator.of(sheet).pop();
                      });
              return SafeArea(
                  child: SingleChildScrollView(
                      child: Column(mainAxisSize: MainAxisSize.min, children: [
                Padding(
                    padding: const EdgeInsets.fromLTRB(20, 0, 20, 6),
                    child: Align(
                        alignment: Alignment.centerLeft,
                        child: Text(
                            left > 0
                                ? 'Temporizador · ${_sleepText(left).toLowerCase()}'
                                : 'Temporizador de sueño',
                            style: const TextStyle(
                                fontSize: 18, fontWeight: FontWeight.w700)))),
                tile('Desactivado', 0, on: left == 0),
                for (final m in mins) tile('$m minutos', m),
                tile('Al final del capítulo', -1, on: left < 0)
              ])));
            }));
  }

  void _chaptersSheet(bool canPlay) {
    final book = c.book;
    final h = MediaQuery.sizeOf(context).height;
    final sc = ScrollController(
        initialScrollOffset: math.max(0.0, c.current * 56.0 - 112));
    showModalBottomSheet<void>(
        context: context,
        backgroundColor: _sheetBg,
        showDragHandle: true,
        isScrollControlled: true,
        constraints: BoxConstraints(maxHeight: h * .72),
        builder: (sheet) => AnimatedBuilder(
            animation: c,
            builder: (_, __) => SafeArea(
                child: Column(children: [
              Padding(
                  padding: const EdgeInsets.fromLTRB(20, 0, 20, 8),
                  child: Row(children: [
                    const Expanded(
                        child: Text('Capítulos',
                            style: TextStyle(
                                fontSize: 18, fontWeight: FontWeight.w700))),
                    Text('${book.tracks.length}',
                        style: const TextStyle(color: Colors.white60))
                  ])),
              Expanded(
                  child: ListView.builder(
                      controller: sc,
                      itemExtent: 56,
                      itemCount: book.tracks.length,
                      itemBuilder: (_, i) {
                        final sel = c.hasMark && i == c.index;
                        return ListTile(
                            tileColor: sel ? Colors.white10 : null,
                            leading: SizedBox(
                                width: 30,
                                child: sel
                                    ? _Eq(playing: c.playing)
                                    : Text((i + 1).toString().padLeft(2, '0'),
                                        style: const TextStyle(
                                            color: Colors.white54))),
                            title: Text(book.tracks[i].title,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                    fontWeight: sel
                                        ? FontWeight.w700
                                        : FontWeight.w400)),
                            onTap: canPlay
                                ? () {
                                    Navigator.of(sheet).pop();
                                    c.play(i);
                                  }
                                : null);
                      }))
            ])))).whenComplete(sc.dispose);
  }

  @override
  Widget build(BuildContext context) {
    final book = c.book, st = c.state;
    final dl = ref.watch(bookDownloadsProvider), copy = dl.readyFor(book.id);
    final offline = ref.watch(serverOfflineProvider);
    final canPlay = c.canPlay(copy, offline);
    final size = MediaQuery.sizeOf(context);
    final wide = size.width >= 720 && size.width > size.height * 1.2;
    final n = book.tracks.length;
    final chapter = n == 0 ? book.title : book.tracks[c.current].title;
    final dur = st.duration > 0 ? st.duration.toDouble() : 1.0;
    final pos = (_drag ?? c.position.toDouble()).clamp(0.0, dur).toDouble();
    final issue = c.error ?? st.error ?? dl.errors[book.id];

    final cover = LayoutBuilder(builder: (_, box) {
      final h = box.maxHeight.isFinite ? box.maxHeight : 420.0;
      final w = math.max(60.0, math.min(math.min(box.maxWidth, 440.0), h * 2 / 3));
      return Center(
          child: AnimatedScale(
              scale: c.playing ? 1 : .9,
              duration: const Duration(milliseconds: 350),
              curve: Curves.easeOutCubic,
              child: Container(
                  width: w,
                  height: w * 1.5,
                  decoration: BoxDecoration(
                      borderRadius: BorderRadius.circular(14),
                      boxShadow: const [
                        BoxShadow(
                            color: Colors.black54,
                            blurRadius: 34,
                            offset: Offset(0, 16))
                      ]),
                  child: ClipRRect(
                      borderRadius: BorderRadius.circular(14),
                      child: _art(c.api, book, copy, width: 900)))));
    });

    final info = Padding(
        padding: const EdgeInsets.symmetric(horizontal: 24),
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(chapter,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(
                  fontSize: 22,
                  fontWeight: FontWeight.w800,
                  height: 1.12,
                  letterSpacing: -.3,
                  color: Colors.white)),
          const SizedBox(height: 4),
          Text(book.author.isNotEmpty ? book.author : book.title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: const TextStyle(fontSize: 15, color: Colors.white70)),
          if (n > 1)
            Padding(
                padding: const EdgeInsets.only(top: 2),
                child: Text('Capítulo ${c.current + 1} de $n',
                    style:
                        const TextStyle(fontSize: 12.5, color: Colors.white54)))
        ]));

    final scrubber = Column(children: [
      Padding(
          padding: const EdgeInsets.symmetric(horizontal: 12),
          child: SliderTheme(
              data: SliderTheme.of(context).copyWith(
                  trackHeight: 4,
                  activeTrackColor: Colors.white,
                  inactiveTrackColor: Colors.white24,
                  thumbColor: Colors.white,
                  overlayColor: Colors.white12,
                  thumbShape:
                      const RoundSliderThumbShape(enabledThumbRadius: 6),
                  overlayShape:
                      const RoundSliderOverlayShape(overlayRadius: 16)),
              child: Slider(
                  value: pos,
                  max: dur,
                  onChanged: st.active && st.duration > 0
                      ? (v) => setState(() => _drag = v)
                      : null,
                  onChangeEnd: (v) {
                    setState(() => _drag = null);
                    c.cmd('seek', v.round());
                  }))),
      Padding(
          padding: const EdgeInsets.symmetric(horizontal: 24),
          child: Row(children: [
            Text(_time(pos.round()),
                style: const TextStyle(fontSize: 12, color: Colors.white70)),
            const Spacer(),
            Text('-${_time((dur - pos).round())}',
                style: const TextStyle(fontSize: 12, color: Colors.white70))
          ]))
    ]);

    final controls = Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12),
        child: Row(mainAxisAlignment: MainAxisAlignment.spaceBetween, children: [
          IconButton(
              iconSize: 40,
              tooltip: 'Capítulo anterior',
              color: Colors.white,
              disabledColor: Colors.white24,
              onPressed: st.active ? c.previous : null,
              icon: const Icon(Icons.skip_previous_rounded)),
          _skip(true, st.active),
          SizedBox(
              width: 72,
              height: 72,
              child: FilledButton(
                  autofocus: true,
                  style: FilledButton.styleFrom(
                      shape: const CircleBorder(),
                      padding: EdgeInsets.zero,
                      backgroundColor: Colors.white,
                      foregroundColor: Colors.black,
                      disabledBackgroundColor: Colors.white24),
                  onPressed: canPlay ? () => c.play() : null,
                  child: c.busy
                      ? const SizedBox(
                          width: 28,
                          height: 28,
                          child: CircularProgressIndicator(
                              strokeWidth: 3, color: Colors.black))
                      : Icon(
                          c.playing
                              ? Icons.pause_rounded
                              : Icons.play_arrow_rounded,
                          size: 44))),
          _skip(false, st.active),
          IconButton(
              iconSize: 40,
              tooltip: 'Capítulo siguiente',
              color: Colors.white,
              disabledColor: Colors.white24,
              onPressed: st.active && c.current + 1 < n
                  ? () => c.cmd('next')
                  : null,
              icon: const Icon(Icons.skip_next_rounded))
        ]));

    final extras = Wrap(
        alignment: WrapAlignment.center,
        spacing: 8,
        runSpacing: 8,
        children: [
          _pill(Icons.speed_rounded, _speedLabel(c.speed), _speedSheet,
              on: (c.speed - 1).abs() > .001),
          _pill(
              st.sleep == 0 ? Icons.bedtime_outlined : Icons.bedtime_rounded,
              st.sleep == 0 ? 'Dormir' : _sleepText(st.sleep),
              _sleepSheet,
              on: st.sleep != 0),
          _pill(Icons.format_list_bulleted_rounded,
              n > 0 ? '${c.current + 1}/$n' : 'Capítulos',
              () => _chaptersSheet(canPlay))
        ]);

    final error = issue == null
        ? const SizedBox.shrink()
        : Padding(
            padding: const EdgeInsets.fromLTRB(24, 10, 24, 0),
            child: Text(issue,
                textAlign: TextAlign.center,
                style: const TextStyle(color: Color(0xffffacaa))));

    final header = Padding(
        padding: const EdgeInsets.fromLTRB(4, 4, 4, 0),
        child: Row(children: [
          IconButton(
              iconSize: 32,
              color: Colors.white,
              tooltip: 'Minimizar',
              onPressed: () => Navigator.of(context).maybePop(),
              icon: const Icon(Icons.keyboard_arrow_down_rounded)),
          Expanded(
              child: Column(children: [
            const Text('REPRODUCIENDO AUDIOLIBRO',
                style: TextStyle(
                    fontSize: 10.5,
                    fontWeight: FontWeight.w700,
                    letterSpacing: 1.2,
                    color: Colors.white70)),
            Text(book.title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(
                    fontSize: 13,
                    fontWeight: FontWeight.w700,
                    color: Colors.white))
          ])),
          IconButton(
              iconSize: 26,
              color: Colors.white,
              tooltip: 'Capítulos',
              onPressed: () => _chaptersSheet(canPlay),
              icon: const Icon(Icons.queue_music_rounded))
        ]));

    final body = wide
        ? Row(children: [
            Expanded(
                child: Padding(
                    padding: const EdgeInsets.fromLTRB(32, 8, 16, 24),
                    child: cover)),
            Expanded(
                child: Center(
                    child: SingleChildScrollView(
                        child: ConstrainedBox(
                            constraints: const BoxConstraints(maxWidth: 520),
                            child: Column(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                          info,
                          const SizedBox(height: 18),
                          scrubber,
                          const SizedBox(height: 6),
                          controls,
                          const SizedBox(height: 18),
                          extras,
                          error
                        ])))))
          ])
        : Column(children: [
            Expanded(
                child: Padding(
                    padding: const EdgeInsets.fromLTRB(32, 12, 32, 20),
                    child: cover)),
            info,
            const SizedBox(height: 14),
            scrubber,
            const SizedBox(height: 4),
            controls,
            const SizedBox(height: 14),
            extras,
            error,
            const SizedBox(height: 16)
          ]);

    return Scaffold(
        backgroundColor: _bg,
        body: AnimatedContainer(
            duration: const Duration(milliseconds: 700),
            curve: Curves.easeOut,
            decoration: _ficheDeco(c.colors),
            child: SafeArea(
                child: Column(children: [header, Expanded(child: body)]))));
  }
}

class _BookPage extends ConsumerStatefulWidget {
  const _BookPage(
      {required this.api, required this.book, this.expand = false});
  final Api api;
  final AudioBook book;

  /// Abre directamente el reproductor grande (al venir desde la notificación).
  final bool expand;
  @override
  ConsumerState<_BookPage> createState() => _BookPageState();
}

class _BookPageState extends ConsumerState<_BookPage> {
  AudioBook get book => widget.book;
  late final _Listen c;
  @override
  void initState() {
    super.initState();
    c = _Listen.forPage(
        ProviderScope.containerOf(context, listen: false), widget.api, book)..addListener(_changed);
    c.attach();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      c.loadPalette(ref.read(bookDownloadsProvider).readyFor(book.id));
      if (widget.expand) _openPlayer(context, c);
    });
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    c.removeListener(_changed);
    c.detach();
    super.dispose();
  }

  Future<void> _remove(BookDownloads dl) async {
    if (!await confirmAction(
        context,
        'Eliminar descarga',
        'Se quitarán los audios y las portadas de este dispositivo. Conservarás tu posición.',
        'Eliminar')) return;
    if (!mounted) return;
    await c.run(() async {
      if (c.state.local) await BookPlayback.stop(c.key);
      await dl.remove(book.id);
    });
  }

  bool _more = false;

  /// Tocar una pista abre el reproductor grande y la reproduce (o reanuda si es la actual).
  void _tapTrack(int i, bool canPlay) {
    if (!canPlay) return;
    _openPlayer(context, c);
    if (c.hasMark && c.index == i) {
      if (!c.playing) c.play();
    } else {
      c.play(i);
    }
  }

  @override
  Widget build(BuildContext context) {
    final dl = ref.watch(bookDownloadsProvider), copy = dl.readyFor(book.id);
    final progress = dl.progress[book.id],
        offline = ref.watch(serverOfflineProvider);
    final st = c.state;
    final n = book.tracks.length;
    final canPlay = c.canPlay(copy, offline);
    final downloaded =
        copy != null && (copy.book.revision == book.revision || offline);
    final playing = c.playing;
    final cta = playing
        ? 'Pausar'
        : st.ended
            ? 'Volver a escuchar'
            : c.hasMark
                ? 'Reanudar'
                : 'Escuchar';
    final issue = c.error ?? st.error ?? dl.errors[book.id];
    final w = MediaQuery.sizeOf(context).width;
    final big = w >= 700;
    final pad = EdgeInsets.symmetric(
        horizontal: w > 900
            ? (w - 840) / 2
            : w >= 600
                ? 40
                : 20);
    final resume = c.hasMark && st.duration > 0 && n > 0
        ? '${book.tracks[c.current].title} · ${_time(st.position)} de ${_time(st.duration)}'
        : null;
    final longText = book.description.length > 170;

    String downloadLabel() => progress != null
        ? 'Pausar · ${(progress * 100).round()}%'
        : downloaded
            ? 'Descargado'
            : copy != null
                ? 'Actualizar'
                : dl.copies.containsKey(book.id)
                    ? 'Continuar'
                    : 'Descargar';

    return Scaffold(
        backgroundColor: _bg,
        // En móvil el mini reproductor es global (BookMiniHost / BookMiniSlot); en TV, que
        // no lo usa, vive aquí en la ficha del libro.
        bottomNavigationBar: ref.watch(tvModeProvider)
            ? AnimatedSize(
                duration: const Duration(milliseconds: 220),
                alignment: Alignment.bottomCenter,
                child: st.active
                    ? _MiniPlayer(
                        c: c,
                        copy: copy,
                        canPlay: canPlay,
                        onOpen: () => _openPlayer(context, c))
                    : const SizedBox(width: double.infinity))
            : null,
        body: AnimatedContainer(
            duration: const Duration(milliseconds: 600),
            curve: Curves.easeOut,
            decoration: _ficheDeco(c.colors),
            child: CommentFocusHost(
                thread: 'b:${book.id}',
                child: CustomScrollView(slivers: [
              SliverAppBar(
                  pinned: true,
                  backgroundColor: Colors.transparent,
                  surfaceTintColor: Colors.transparent,
                  scrolledUnderElevation: 0,
                  foregroundColor: Colors.white,
                  expandedHeight: big ? 300 : 250,
                  flexibleSpace: FlexibleSpaceBar(
                      background: Stack(fit: StackFit.expand, children: [
                    _fadeOut(_art(widget.api, book, copy, wide: true)),
                    const DecoratedBox(
                        decoration: BoxDecoration(
                            gradient: LinearGradient(
                                begin: Alignment.topCenter,
                                end: Alignment.bottomCenter,
                                stops: [0, .28],
                                colors: [Color(0x99000000), Color(0x00000000)])))
                  ]))),
              SliverPadding(
                  padding: pad,
                  sliver: SliverToBoxAdapter(
                      child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                        Padding(
                            padding: const EdgeInsets.only(top: 6),
                            child: Row(
                                crossAxisAlignment: CrossAxisAlignment.end,
                                children: [
                                  Container(
                                      decoration: BoxDecoration(
                                          borderRadius:
                                              BorderRadius.circular(12),
                                          boxShadow: const [
                                            BoxShadow(
                                                color: Colors.black54,
                                                blurRadius: 22,
                                                offset: Offset(0, 10))
                                          ]),
                                      child: ClipRRect(
                                          borderRadius:
                                              BorderRadius.circular(12),
                                          child: SizedBox(
                                              width: big ? 120 : 102,
                                              height: big ? 180 : 153,
                                              child: _art(
                                                  widget.api, book, copy,
                                                  width: 420)))),
                                  const SizedBox(width: 16),
                                  Expanded(
                                      child: Padding(
                                          padding:
                                              const EdgeInsets.only(bottom: 2),
                                          child: Column(
                                              crossAxisAlignment:
                                                  CrossAxisAlignment.start,
                                              children: [
                                            Wrap(
                                                spacing: 6,
                                                runSpacing: 6,
                                                children: [
                                                  _badge(),
                                                  if (n > 0)
                                                    _chip(
                                                        '$n ${n == 1 ? 'capítulo' : 'capítulos'}')
                                                ]),
                                            const SizedBox(height: 10),
                                            Text(book.title,
                                                style: TextStyle(
                                                    fontSize: big ? 32 : 26,
                                                    fontWeight: FontWeight.w800,
                                                    height: 1.08,
                                                    letterSpacing: -.6,
                                                    color: Colors.white)),
                                            if (book.author.isNotEmpty)
                                              Padding(
                                                  padding: const EdgeInsets.only(
                                                      top: 6),
                                                  child: Text(book.author,
                                                      style: const TextStyle(
                                                          fontSize: 15,
                                                          color:
                                                              Colors.white70))),
                                            if (book.narrator.isNotEmpty)
                                              Text(
                                                  'Narración de ${book.narrator}',
                                                  style: const TextStyle(
                                                      fontSize: 13.5,
                                                      color: Colors.white54))
                                          ])))
                                ])),
                        const SizedBox(height: 20),
                        Wrap(
                            spacing: 10,
                            runSpacing: 10,
                            crossAxisAlignment: WrapCrossAlignment.center,
                            children: [
                              FilledButton.icon(
                                  autofocus: true,
                                  style: FilledButton.styleFrom(
                                      backgroundColor: Colors.white,
                                      foregroundColor: Colors.black,
                                      shape: const StadiumBorder(),
                                      textStyle: const TextStyle(
                                          fontSize: 16,
                                          fontWeight: FontWeight.w700),
                                      padding: const EdgeInsets.symmetric(
                                          horizontal: 28, vertical: 15)),
                                  onPressed: canPlay
                                      ? () {
                                          if (playing) {
                                            c.play();
                                          } else {
                                            _openPlayer(context, c);
                                            c.play();
                                          }
                                        }
                                      : null,
                                  icon: Icon(
                                      playing
                                          ? Icons.pause_rounded
                                          : Icons.play_arrow_rounded,
                                      size: 26),
                                  label: Text(cta)),
                              TextButton.icon(
                                  style: TextButton.styleFrom(
                                      foregroundColor: Colors.white,
                                      backgroundColor: Colors.white12,
                                      shape: const StadiumBorder(),
                                      textStyle: const TextStyle(
                                          fontSize: 15,
                                          fontWeight: FontWeight.w600),
                                      padding: const EdgeInsets.symmetric(
                                          horizontal: 20, vertical: 15)),
                                  onPressed: progress != null
                                      ? () => dl.pause(book.id)
                                      : downloaded
                                          ? () => _remove(dl)
                                          : offline
                                              ? null
                                              : () => dl.start(widget.api, book),
                                  icon: Icon(
                                      progress != null
                                          ? Icons.pause_rounded
                                          : downloaded
                                              ? Icons.download_done_rounded
                                              : Icons.download_rounded,
                                      size: 20),
                                  label: Text(downloadLabel())),
                              if (!downloaded &&
                                  dl.copies.containsKey(book.id) &&
                                  progress == null)
                                IconButton(
                                    tooltip: 'Eliminar descarga',
                                    color: Colors.white70,
                                    onPressed: () => _remove(dl),
                                    icon: const Icon(
                                        Icons.delete_outline_rounded))
                            ]),
                        if (progress != null)
                          Padding(
                              padding: const EdgeInsets.only(top: 12),
                              child: ClipRRect(
                                  borderRadius: BorderRadius.circular(3),
                                  child: LinearProgressIndicator(
                                      value: progress,
                                      minHeight: 4,
                                      color: _accent,
                                      backgroundColor: Colors.white12))),
                        if (resume != null)
                          Padding(
                              padding: const EdgeInsets.only(top: 14),
                              child: Row(children: [
                                const Icon(Icons.history_rounded,
                                    size: 16, color: Colors.white54),
                                const SizedBox(width: 7),
                                Expanded(
                                    child: Text('Continúas en $resume',
                                        maxLines: 1,
                                        overflow: TextOverflow.ellipsis,
                                        style: const TextStyle(
                                            fontSize: 13,
                                            color: Colors.white60)))
                              ])),
                        if (issue != null)
                          Padding(
                              padding: const EdgeInsets.only(top: 10),
                              child: Text(issue,
                                  style: const TextStyle(
                                      color: Color(0xffffacaa)))),
                        if (book.description.isNotEmpty)
                          Padding(
                              padding: const EdgeInsets.only(top: 20),
                              child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: [
                                    AnimatedSize(
                                        duration:
                                            const Duration(milliseconds: 220),
                                        alignment: Alignment.topCenter,
                                        child: Text(book.description,
                                            maxLines: _more ? null : 4,
                                            overflow: _more
                                                ? TextOverflow.visible
                                                : TextOverflow.ellipsis,
                                            style: const TextStyle(
                                                height: 1.5,
                                                fontSize: 14.5,
                                                color: Colors.white70))),
                                    if (longText)
                                      TextButton(
                                          style: TextButton.styleFrom(
                                              foregroundColor: Colors.white,
                                              padding: EdgeInsets.zero,
                                              minimumSize: const Size(0, 32),
                                              tapTargetSize: MaterialTapTargetSize
                                                  .shrinkWrap),
                                          onPressed: () =>
                                              setState(() => _more = !_more),
                                          child: Text(
                                              _more ? 'Ver menos' : 'Ver más',
                                              style: const TextStyle(
                                                  fontWeight:
                                                      FontWeight.w700)))
                                  ])),
                        const SizedBox(height: 26),
                        Row(children: [
                          Container(
                              width: 3,
                              height: 18,
                              decoration: BoxDecoration(
                                  color: _accent,
                                  borderRadius: BorderRadius.circular(2))),
                          const SizedBox(width: 10),
                          const Expanded(
                              child: Text('Capítulos',
                                  style: TextStyle(
                                      fontSize: 20,
                                      fontWeight: FontWeight.w800))),
                          Text('$n',
                              style: const TextStyle(color: Colors.white54))
                        ]),
                        const SizedBox(height: 12)
                      ]))),
              SliverPadding(
                  padding: pad,
                  sliver: SliverList.builder(
                      itemCount: n,
                      itemBuilder: (_, i) {
                        final sel = c.hasMark && i == c.index;
                        return Padding(
                            padding: const EdgeInsets.only(bottom: 7),
                            child: Material(
                                color: sel
                                    ? Colors.white.withAlpha(34)
                                    : Colors.white.withAlpha(13),
                                borderRadius: BorderRadius.circular(13),
                                clipBehavior: Clip.antiAlias,
                                child: InkWell(
                                    onTap: canPlay
                                        ? () => _tapTrack(i, canPlay)
                                        : null,
                                    child: Padding(
                                        padding: const EdgeInsets.symmetric(
                                            horizontal: 14, vertical: 13),
                                        child: Row(children: [
                                          SizedBox(
                                              width: 32,
                                              child: sel
                                                  ? _Eq(playing: playing)
                                                  : Text(
                                                      (i + 1)
                                                          .toString()
                                                          .padLeft(2, '0'),
                                                      style: const TextStyle(
                                                          fontSize: 13.5,
                                                          fontWeight:
                                                              FontWeight.w600,
                                                          color:
                                                              Colors.white38))),
                                          const SizedBox(width: 6),
                                          Expanded(
                                              child: Text(book.tracks[i].title,
                                                  maxLines: 2,
                                                  overflow:
                                                      TextOverflow.ellipsis,
                                                  style: TextStyle(
                                                      fontSize: 15,
                                                      height: 1.25,
                                                      fontWeight: sel
                                                          ? FontWeight.w700
                                                          : FontWeight.w500,
                                                      color: Colors.white))),
                                          const SizedBox(width: 10),
                                          Icon(
                                              sel && playing
                                                  ? Icons.graphic_eq_rounded
                                                  : Icons.play_circle_outline_rounded,
                                              size: 22,
                                              color: sel
                                                  ? Colors.white
                                                  : Colors.white38)
                                        ])))));
                      })),
              // Sin servidor no hay comentarios (la ficha de un libro descargado sigue
              // funcionando igual).
              if (!offline)
                SliverPadding(
                    padding: pad.add(const EdgeInsets.only(top: 22)),
                    sliver: SliverToBoxAdapter(
                        child: CommentsSection(
                            api: widget.api,
                            scope: CommentScope.book,
                            itemKey: book.id,
                            title: book.title))),
              const SliverSafeArea(
                  top: false,
                  sliver: SliverToBoxAdapter(child: SizedBox(height: 24)))
            ]))));
  }
}

class DownloadedBooks extends ConsumerWidget {
  const DownloadedBooks({super.key});
  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final dl = ref.watch(bookDownloadsProvider), api = ref.watch(apiProvider);
    if (dl.copies.isEmpty || api == null)
      return const Center(
          child: Text('Aquí aparecerán tus audiolibros descargados.'));
    return ListView(children: [
      for (final c in dl.copies.values)
        ListTile(
            leading: SizedBox(
                width: 38,
                height: 52,
                child: ClipRRect(
                    borderRadius: BorderRadius.circular(4),
                    child: _art(api, c.book, c))),
            title: Text(c.book.title),
            subtitle: Text(dl.progress.containsKey(c.book.id)
                ? 'Descargando · ${(100 * dl.progress[c.book.id]!).round()}%'
                : c.complete
                    ? 'Disponible sin conexión'
                    : 'Descarga pendiente'),
            trailing: const Icon(Icons.chevron_right),
            onTap: () {
              final fresh = ref
                  .read(audioBooksProvider)
                  .valueOrNull
                  ?.where((b) => b.id == c.book.id);
              openBook(context, api,
                  fresh != null && fresh.isNotEmpty ? fresh.first : c.book);
            })
    ]);
  }
}