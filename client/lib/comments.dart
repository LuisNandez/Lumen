import 'dart:async';

import 'package:dio/dio.dart' show DioException;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared/shared.dart' show ProfilesData, UserProfile;

import 'api.dart';
import 'downloads.dart' show confirmAction;
import 'profiles.dart' show AvatarCircle, profilesProvider;
import 'tv.dart' show TvTextEntry, tvModeProvider;

// ===========================================================================
//  Comentarios de las fichas (estilo red social): Próximamente, película, serie,
//  petición y audiolibro.
//  - Comentar, responder (un nivel), editar y eliminar (solo el autor).
//  - "Me gusta" y reacciones con emoji.
//  - La foto y el nombre salen del perfil en cada momento: si alguien cambia de foto,
//    todos sus comentarios la muestran al instante.
//  - Se actualiza en vivo: el servidor avisa por el WebSocket (`comments`).
//  - Menciones: `@Nombre` avisa a ese perfil y `@todos` a todos. Al escribir `@` se
//    sugieren perfiles. Quien es mencionado recibe un aviso en la campanita (ver
//    mentions.dart) que lleva a este comentario: ver [CommentTarget].
// ===========================================================================

const _accent = Color(0xffe50914);
const _mention = Color(0xFF6CB6FF);
const _maxLen = 1000;

/// Una mención dentro de un texto: `@Nombre` precedido de nada, un espacio o un signo (así un
/// correo como a@b.com no cuenta). El grupo 1 es ese carácter previo y el 2 el nombre.
final _mentionRe =
    RegExp(r'(^|[^\p{L}\p{N}_.-])@([\p{L}\p{N}_.-]+)', unicode: true);

/// ¿Es un carácter que, al final de un nombre, se trata como puntuación?
bool _isTail(String c) => c == '_' || c == '.' || c == '-';

/// Reacciones disponibles (el "me gusta" va aparte). Deben coincidir con las del servidor.
const _reactions = ['😂', '😮', '😢', '😡', '🔥', '👏'];

/// A qué pertenece un hilo. [code] es el ámbito que usa el servidor.
enum CommentScope {
  upcoming('u'),
  movie('v'),
  series('s'),
  request('t'),
  book('b');

  const CommentScope(this.code);
  final String code;
}

/// Normaliza la clave del aviso en vivo. Un servidor anterior la envía sin ámbito
/// (solo tenía los comentarios de "Próximamente").
String commentsPulseKey(String raw) =>
    raw == '*' || raw.contains(':') ? raw : '${CommentScope.upcoming.code}:$raw';

/// Pulso con el que el WebSocket avisa de cambios: `key` es el hilo afectado
/// (`ámbito:clave`; `*` = cualquiera, p. ej. al borrarse un perfil).
class CommentsPulse extends Notifier<({String key, int n})> {
  @override
  ({String key, int n}) build() => (key: '', n: 0);
  void bump(String key) => state = (key: key, n: state.n + 1);
}

final commentsPulseProvider =
    NotifierProvider<CommentsPulse, ({String key, int n})>(CommentsPulse.new);

// ---------------------------------------------------------------------------
//  Ir a un comentario concreto (al abrir un aviso de mención)
// ---------------------------------------------------------------------------

/// Comentario al que hay que llevar a la persona. Lo fija el aviso de la campanita justo antes
/// de abrir la ficha; la sección de comentarios de esa ficha lo consume: abre las respuestas si
/// hace falta, se desplaza hasta él y lo resalta un momento.
class CommentTarget {
  CommentTarget(this.thread, this.cid)
      : at = DateTime.now().millisecondsSinceEpoch;

  /// `ámbito:clave` del hilo y id del comentario.
  final String thread, cid;
  final int at;

  /// Pasado un rato ya no se persigue (p. ej. si la ficha no llegó a abrirse).
  bool get expired => DateTime.now().millisecondsSinceEpoch - at > 25000;
}

class CommentTargetNotifier extends Notifier<CommentTarget?> {
  @override
  CommentTarget? build() => null;
  void go(String thread, String cid) => state = CommentTarget(thread, cid);
  void clear() => state = null;
}

final commentTargetProvider =
    NotifierProvider<CommentTargetNotifier, CommentTarget?>(
        CommentTargetNotifier.new);

/// Hilos cuya sección de comentarios está ahora mismo construida (en una lista perezosa solo
/// existe cuando se ha desplazado hasta ella).
final _mountedThreads = <String, int>{};

/// Envuelve la lista de una ficha para llevarla hasta sus comentarios cuando hay un
/// [CommentTarget] de su hilo. Las listas perezosas no construyen la sección hasta llegar a ella:
/// aquí se baja al final (donde van los comentarios) hasta que aparece, y entonces la propia
/// sección se encarga de ir al comentario.
///
/// [thread] es `ámbito:clave` (p. ej. `v:<id>`). Sin [controller] se usa el de la pantalla
/// (`PrimaryScrollController`), que es el que usa un `ListView` sin controlador propio.
class CommentFocusHost extends ConsumerStatefulWidget {
  const CommentFocusHost(
      {super.key, required this.thread, required this.child, this.controller});
  final String thread;
  final Widget child;
  final ScrollController? controller;

  @override
  ConsumerState<CommentFocusHost> createState() => _CommentFocusHostState();
}

class _CommentFocusHostState extends ConsumerState<CommentFocusHost> {
  CommentTarget? _driven;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _check());
  }

  void _check() {
    if (!mounted) return;
    final t = ref.read(commentTargetProvider);
    if (t == null ||
        t.expired ||
        t.thread != widget.thread ||
        identical(t, _driven)) {
      return;
    }
    _driven = t;
    _drive(t);
  }

  Future<void> _drive(CommentTarget t) async {
    for (var i = 0; i < 60 && mounted; i++) {
      if (!identical(ref.read(commentTargetProvider), t) || t.expired) return;
      if ((_mountedThreads[widget.thread] ?? 0) > 0) return;
      final c = widget.controller ?? PrimaryScrollController.maybeOf(context);
      if (c != null && c.hasClients && c.positions.length == 1) {
        c.jumpTo(c.position.maxScrollExtent);
      }
      await WidgetsBinding.instance.endOfFrame;
    }
  }

  @override
  Widget build(BuildContext context) {
    ref.listen(commentTargetProvider, (_, __) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _check());
    });
    return widget.child;
  }
}

/// Un comentario tal como lo devuelve el servidor.
class CommentItem {
  const CommentItem({
    required this.id,
    this.parent,
    required this.user,
    required this.name,
    this.avatar,
    this.avatarV = 0,
    required this.text,
    required this.ts,
    this.edited = 0,
    this.likes = 0,
    this.liked = false,
    this.reactions = const {},
    this.mine,
  });

  final String id;

  /// Comentario raíz al que responde (null = es un comentario raíz).
  final String? parent;

  /// Clave del autor (su nombre en minúsculas) y su nombre tal cual.
  final String user, name;
  final String? avatar;
  final int avatarV;
  final String text;
  final int ts, edited, likes;
  final bool liked;
  final Map<String, int> reactions;

  /// Reacción de este perfil (null = ninguna).
  final String? mine;

  factory CommentItem.fromJson(Map<String, dynamic> j) => CommentItem(
        id: '${j['id']}',
        parent: j['parent'] as String?,
        user: '${j['user']}',
        name: '${j['name']}',
        avatar: j['avatar'] as String?,
        avatarV: (j['avatarV'] as num?)?.toInt() ?? 0,
        text: '${j['text']}',
        ts: (j['ts'] as num?)?.toInt() ?? 0,
        edited: (j['edited'] as num?)?.toInt() ?? 0,
        likes: (j['likes'] as num?)?.toInt() ?? 0,
        liked: j['liked'] == true,
        reactions: {
          for (final e in ((j['reactions'] as Map?) ?? const {}).entries)
            '${e.key}': (e.value as num).toInt()
        },
        mine: j['mine'] as String?,
      );

  static const _keep = Object();

  CommentItem copyWith({
    String? text,
    int? edited,
    int? likes,
    bool? liked,
    Map<String, int>? reactions,
    Object? mine = _keep,
  }) =>
      CommentItem(
        id: id,
        parent: parent,
        user: user,
        name: name,
        avatar: avatar,
        avatarV: avatarV,
        text: text ?? this.text,
        ts: ts,
        edited: edited ?? this.edited,
        likes: likes ?? this.likes,
        liked: liked ?? this.liked,
        reactions: reactions ?? this.reactions,
        mine: identical(mine, _keep) ? this.mine : mine as String?,
      );

  /// Copia con la reacción de este perfil cambiada a [emoji] (la misma otra vez la quita).
  CommentItem withReaction(String emoji) {
    final next = Map<String, int>.from(reactions);
    final old = mine;
    if (old != null) {
      final n = (next[old] ?? 1) - 1;
      if (n <= 0) {
        next.remove(old);
      } else {
        next[old] = n;
      }
    }
    final now = emoji == old ? null : emoji;
    if (now != null) next[now] = (next[now] ?? 0) + 1;
    return copyWith(reactions: next, mine: now);
  }
}

String _ago(int ms) {
  final t = DateTime.fromMillisecondsSinceEpoch(ms);
  final d = DateTime.now().difference(t);
  if (d.inSeconds < 45) return 'ahora';
  if (d.inMinutes < 60) return 'hace ${d.inMinutes < 1 ? 1 : d.inMinutes} min';
  if (d.inHours < 24) return 'hace ${d.inHours} h';
  if (d.inDays < 7) return 'hace ${d.inDays} d';
  String two(int n) => n.toString().padLeft(2, '0');
  return '${two(t.day)}/${two(t.month)}/${t.year}';
}

String _errMsg(Object e) {
  if (e is DioException) {
    final d = e.response?.data;
    if (d is String && d.isNotEmpty) return d;
    if (e.response?.statusCode == 404) return 'Ese comentario ya no existe.';
    return 'No se pudo conectar con el servidor.';
  }
  return '$e';
}

/// Título "Comentarios" con la barrita roja y el contador.
Widget _heading(int count) => Row(children: [
      Container(
          width: 3,
          height: 16,
          decoration: BoxDecoration(
              color: _accent, borderRadius: BorderRadius.circular(2))),
      const SizedBox(width: 10),
      const Text('Comentarios',
          style: TextStyle(
              fontSize: 18, fontWeight: FontWeight.w700, letterSpacing: 0.2)),
      if (count > 0) ...[
        const SizedBox(width: 10),
        Container(
            padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
            decoration: BoxDecoration(
                color: Colors.white12, borderRadius: BorderRadius.circular(10)),
            child: Text('$count',
                style: const TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w700,
                    color: Colors.white70))),
      ],
    ]);

/// Tarjeta translúcida con un aviso.
Widget _note(IconData icon, String text) => Container(
    width: double.infinity,
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 18),
    decoration: BoxDecoration(
        color: const Color(0x0FFFFFFF),
        borderRadius: BorderRadius.circular(14)),
    child: Column(children: [
      Icon(icon, color: Colors.white38, size: 28),
      const SizedBox(height: 8),
      Text(text,
          textAlign: TextAlign.center,
          style: const TextStyle(color: Colors.white54, height: 1.4)),
    ]));

/// La sección cuando todavía no se puede comentar (p. ej. un título que nadie ha pedido).
class CommentsLocked extends StatelessWidget {
  const CommentsLocked(this.message, {super.key});
  final String message;

  @override
  Widget build(BuildContext context) =>
      Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        _heading(0),
        const SizedBox(height: 14),
        _note(Icons.forum_outlined, message),
      ]);
}

/// Sección "Comentarios" de la ficha de cualquier elemento.
class CommentsSection extends StatelessWidget {
  const CommentsSection(
      {super.key,
      required this.api,
      required this.scope,
      required this.itemKey,
      this.title});
  final Api api;
  final CommentScope scope;

  /// Clave del elemento dentro de su ámbito (id del video, de la serie, etc.).
  final String itemKey;

  /// Título de la ficha: acompaña al aviso de quien sea mencionado ("en «Título»").
  final String? title;

  @override
  Widget build(BuildContext context) =>
      // Material propio: así el resaltado del mando y las ondas al tocar se pintan por
      // encima del fondo degradado de cada ficha, no debajo.
      Material(
          type: MaterialType.transparency,
          // Si cambia el elemento, se empieza de cero.
          child: _Thread(
              key: ValueKey('${scope.code}:$itemKey'),
              api: api,
              scope: scope.code,
              itemKey: itemKey,
              title: title));
}

/// Comentarios de un estreno de "Próximamente".
class UpcomingComments extends StatelessWidget {
  const UpcomingComments(
      {super.key, required this.api, required this.itemKey, this.title});
  final Api api;

  /// Clave del estreno (`UpcomingItem.key`).
  final String itemKey;
  final String? title;

  @override
  Widget build(BuildContext context) => CommentsSection(
      api: api, scope: CommentScope.upcoming, itemKey: itemKey, title: title);
}

class _Thread extends ConsumerStatefulWidget {
  const _Thread(
      {super.key,
      required this.api,
      required this.scope,
      required this.itemKey,
      this.title});
  final Api api;
  final String scope, itemKey;
  final String? title;

  @override
  ConsumerState<_Thread> createState() => _ThreadState();
}

class _ThreadState extends ConsumerState<_Thread>
    with AutomaticKeepAliveClientMixin {
  // En una lista perezosa no se descarta al salir de la vista: no se pierde lo que se
  // estaba escribiendo ni salta el desplazamiento al volver a cargar.
  @override
  bool get wantKeepAlive => true;

  List<CommentItem>? _items;
  Object? _error;
  String? _replyTo, _editing, _reactFor, _msg;
  final Set<String> _open = {};
  int _shown = 10;
  Timer? _msgTimer, _hiTimer;

  // Ir a un comentario (aviso de mención).
  final Map<String, GlobalKey> _keys = {};
  String? _hi; // comentario resaltado
  CommentTarget? _handled;
  Set<String> _known = const {'todos'}; // claves de perfiles mencionables

  String get _threadId => '${widget.scope}:${widget.itemKey}';

  GlobalKey _keyOf(String id) => _keys.putIfAbsent(id, GlobalKey.new);

  @override
  void initState() {
    super.initState();
    _mountedThreads.update(_threadId, (n) => n + 1, ifAbsent: () => 1);
    _load();
  }

  @override
  void dispose() {
    _msgTimer?.cancel();
    _hiTimer?.cancel();
    final n = (_mountedThreads[_threadId] ?? 1) - 1;
    if (n <= 0) {
      _mountedThreads.remove(_threadId);
    } else {
      _mountedThreads[_threadId] = n;
    }
    super.dispose();
  }

  /// Si hay un aviso apuntando a un comentario de este hilo: abre las respuestas que lo
  /// esconden, muestra más comentarios si hace falta, se desplaza hasta él y lo resalta.
  void _applyTarget() {
    if (!mounted) return;
    final t = ref.read(commentTargetProvider);
    final items = _items;
    if (t == null || t.expired || items == null) return;
    if (t.thread != _threadId || identical(t, _handled)) return;
    _handled = t;
    CommentItem? c;
    for (final x in items) {
      if (x.id == t.cid) c = x;
    }
    if (c == null) {
      ref.read(commentTargetProvider.notifier).clear();
      _flash('Ese comentario ya no existe.');
      return;
    }
    final rootId = c.parent ?? c.id;
    final roots = [
      for (final x in items)
        if (x.parent == null) x
    ]..sort((a, b) => b.ts.compareTo(a.ts));
    final at = roots.indexWhere((r) => r.id == rootId);
    final id = c.id;
    setState(() {
      if (c!.parent != null) _open.add(rootId);
      if (at >= _shown) _shown = at + 1;
      _replyTo = null;
      _editing = null;
      _hi = id;
    });
    _hiTimer?.cancel();
    _hiTimer = Timer(const Duration(milliseconds: 3500), () {
      if (mounted) setState(() => _hi = null);
    });
    _scrollTo(id, t);
  }

  /// Desplaza la lista hasta el comentario. Se repite un par de veces porque la altura de lo
  /// de arriba (imágenes, textos) puede terminar de cargar y mover el comentario.
  Future<void> _scrollTo(String id, CommentTarget t) async {
    for (var i = 0; i < 3; i++) {
      await WidgetsBinding.instance.endOfFrame;
      if (!mounted) return;
      final ctx = _keys[id]?.currentContext;
      if (ctx != null && ctx.mounted) {
        await Scrollable.ensureVisible(ctx,
            alignment: 0.25,
            duration: Duration(milliseconds: i == 0 ? 450 : 250),
            curve: Curves.easeOutCubic);
      }
      await Future<void>.delayed(const Duration(milliseconds: 400));
    }
    if (mounted && identical(ref.read(commentTargetProvider), t)) {
      ref.read(commentTargetProvider.notifier).clear();
    }
  }

  Future<void> _load() async {
    try {
      final r = await widget.api.comments(widget.scope, widget.itemKey);
      if (!mounted) return;
      setState(() {
        _items = [
          for (final e in r['items'] as List)
            CommentItem.fromJson((e as Map).cast<String, dynamic>())
        ];
        _error = null;
      });
      WidgetsBinding.instance.addPostFrameCallback((_) => _applyTarget());
    } catch (e) {
      if (!mounted) return;
      setState(() {
        if (_items == null) _error = e;
      });
    }
  }

  void _flash(String m) {
    _msgTimer?.cancel();
    setState(() => _msg = m);
    _msgTimer = Timer(const Duration(seconds: 4), () {
      if (mounted) setState(() => _msg = null);
    });
  }

  void _put(CommentItem c) {
    final l = _items;
    if (l == null) return;
    setState(() => _items = [for (final x in l) x.id == c.id ? c : x]);
  }

  CommentItem _fromRes(Map<String, dynamic> r) =>
      CommentItem.fromJson((r['item'] as Map).cast<String, dynamic>());

  Future<bool> _post(String text, {CommentItem? to}) async {
    try {
      final r = await widget.api.postComment(
          widget.scope, widget.itemKey, text,
          parent: to?.id, title: widget.title);
      final it = _fromRes(r);
      if (!mounted) return true;
      setState(() {
        _items = [...?_items?.where((x) => x.id != it.id), it];
        _replyTo = null;
        if (it.parent != null) _open.add(it.parent!);
      });
      return true;
    } catch (e) {
      if (mounted) _flash(_errMsg(e));
      return false;
    }
  }

  Future<bool> _saveEdit(CommentItem c, String text) async {
    if (text == c.text) {
      setState(() => _editing = null);
      return true;
    }
    try {
      final r = await widget.api.editComment(
          widget.scope, widget.itemKey, c.id, text,
          title: widget.title);
      if (!mounted) return true;
      _put(_fromRes(r));
      setState(() => _editing = null);
      return true;
    } catch (e) {
      if (mounted) _flash(_errMsg(e));
      return false;
    }
  }

  Future<void> _delete(CommentItem c) async {
    final ok = await confirmAction(
        context,
        'Eliminar comentario',
        c.parent == null
            ? 'Se borrará el comentario con todas sus respuestas.'
            : 'Se borrará tu respuesta.',
        'Eliminar');
    if (!ok || !mounted) return;
    try {
      await widget.api.deleteComment(widget.scope, widget.itemKey, c.id);
      if (!mounted) return;
      setState(() => _items =
          _items?.where((x) => x.id != c.id && x.parent != c.id).toList());
    } catch (e) {
      if (mounted) _flash(_errMsg(e));
    }
  }

  Future<void> _like(CommentItem c) async {
    _put(c.copyWith(liked: !c.liked, likes: c.likes + (c.liked ? -1 : 1)));
    try {
      final r =
          await widget.api.likeComment(widget.scope, widget.itemKey, c.id);
      if (mounted) _put(_fromRes(r));
    } catch (e) {
      if (!mounted) return;
      _put(c);
      _flash(_errMsg(e));
    }
  }

  Future<void> _react(CommentItem c, String emoji) async {
    setState(() => _reactFor = null);
    _put(c.withReaction(emoji));
    try {
      final r = await widget.api
          .reactComment(widget.scope, widget.itemKey, c.id, emoji);
      if (mounted) _put(_fromRes(r));
    } catch (e) {
      if (!mounted) return;
      _put(c);
      _flash(_errMsg(e));
    }
  }

  UserProfile _author(CommentItem c, ProfilesData? d) {
    if (d != null) {
      for (final p in d.items) {
        if (p.key == c.user) return p;
      }
    }
    return UserProfile(c.name, avatar: c.avatar, avatarV: c.avatarV);
  }

  Widget _tile(CommentItem c, ProfilesData? data, UserProfile? me,
      {bool reply = false}) {
    final mine = me != null && c.user == me.key;
    Widget? body;
    if (_editing == c.id) {
      body = _Composer(
          key: ValueKey('edit-${c.id}'),
          api: widget.api,
          me: me,
          showAvatar: false,
          autofocus: true,
          initial: c.text,
          hint: 'Edita tu comentario…',
          label: 'Guardar',
          onCancel: () => setState(() => _editing = null),
          onSubmit: (t) => _saveEdit(c, t));
    }
    final tile = _CommentView(
      api: widget.api,
      comment: c,
      author: _author(c, data),
      mine: mine,
      canInteract: me != null,
      small: reply,
      known: _known,
      meKey: me?.key,
      highlight: _hi == c.id,
      body: body,
      reactOpen: _reactFor == c.id,
      onLike: () => _like(c),
      onToggleReact: () =>
          setState(() => _reactFor = _reactFor == c.id ? null : c.id),
      onReact: (e) => _react(c, e),
      onReply: () => setState(() {
        _replyTo = _replyTo == c.id ? null : c.id;
        _editing = null;
      }),
      onEdit: () => setState(() {
        _editing = c.id;
        _replyTo = null;
      }),
      onDelete: () => _delete(c),
    );
    final cKey = _keyOf(c.id);
    if (_replyTo != c.id) return KeyedSubtree(key: cKey, child: tile);
    return KeyedSubtree(
        key: cKey,
        child:
            Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      tile,
      Padding(
          padding: EdgeInsets.only(left: reply ? 38 : 46, top: 4, bottom: 2),
          child: _Composer(
              key: ValueKey('reply-${c.id}'),
              api: widget.api,
              me: me,
              autofocus: true,
              compact: true,
              // Responder a una respuesta cuelga del mismo hilo: se cita al autor.
              initial: c.parent != null ? '@${c.name} ' : '',
              hint: 'Responde a ${c.name}…',
              label: 'Responder',
              onCancel: () => setState(() => _replyTo = null),
              onSubmit: (t) => _post(t, to: c))),
    ]));
  }

  Widget _thread(CommentItem root, List<CommentItem> replies,
      ProfilesData? data, UserProfile? me) {
    final open = _open.contains(root.id);
    return Container(
      padding: const EdgeInsets.fromLTRB(12, 12, 12, 8),
      decoration: BoxDecoration(
          color: const Color(0x0FFFFFFF),
          borderRadius: BorderRadius.circular(14)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        _tile(root, data, me),
        if (replies.isNotEmpty)
          Padding(
              padding: const EdgeInsets.only(left: 38),
              child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    TextButton.icon(
                        style: TextButton.styleFrom(
                            foregroundColor: Colors.white70,
                            padding: const EdgeInsets.symmetric(
                                horizontal: 8, vertical: 4),
                            minimumSize: const Size(0, 32),
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap),
                        onPressed: () => setState(() {
                              if (!_open.remove(root.id)) _open.add(root.id);
                            }),
                        icon: Icon(
                            open
                                ? Icons.keyboard_arrow_up_rounded
                                : Icons.keyboard_arrow_down_rounded,
                            size: 20),
                        label: Text(
                            open
                                ? 'Ocultar respuestas'
                                : replies.length == 1
                                    ? 'Ver 1 respuesta'
                                    : 'Ver ${replies.length} respuestas',
                            style: const TextStyle(
                                fontSize: 13, fontWeight: FontWeight.w700))),
                    if (open)
                      for (final r in replies)
                        Padding(
                            padding: const EdgeInsets.only(top: 8),
                            child: _tile(r, data, me, reply: true)),
                  ])),
      ]),
    );
  }

  @override
  Widget build(BuildContext context) {
    super.build(context);
    ref.listen(commentsPulseProvider, (_, p) {
      if (p.key == '${widget.scope}:${widget.itemKey}' || p.key == '*') _load();
    });
    ref.listen(commentTargetProvider, (_, __) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _applyTarget());
    });
    final pv = ref.watch(profilesProvider);
    final data = pv.valueOrNull;
    final me = data?.currentProfile;
    final items = _items;
    _known = {'todos', for (final p in data?.items ?? const <UserProfile>[]) p.key};

    final roots = <CommentItem>[];
    final replies = <String, List<CommentItem>>{};
    if (items != null) {
      for (final c in items) {
        if (c.parent == null) {
          roots.add(c);
        } else {
          (replies[c.parent!] ??= []).add(c);
        }
      }
      roots.sort((a, b) => b.ts.compareTo(a.ts)); // lo más nuevo, arriba
      for (final l in replies.values) {
        l.sort((a, b) => a.ts.compareTo(b.ts)); // las respuestas, en orden
      }
    }
    final visible = roots.length > _shown ? roots.sublist(0, _shown) : roots;

    Widget content;
    if (items == null && _error == null) {
      content = const Padding(
          padding: EdgeInsets.symmetric(vertical: 24),
          child: Center(
              child: SizedBox(
                  width: 22,
                  height: 22,
                  child: CircularProgressIndicator(strokeWidth: 2.4))));
    } else if (items == null) {
      final old = _error is DioException &&
          (_error as DioException).response?.statusCode == 404;
      content = Column(children: [
        _note(Icons.forum_outlined,
            old
                ? 'Este servidor aún no admite comentarios.'
                : 'No se pudieron cargar los comentarios.'),
        if (!old)
          TextButton(onPressed: _load, child: const Text('Reintentar')),
      ]);
    } else if (roots.isEmpty) {
      content = _note(Icons.chat_bubble_outline_rounded,
          'Aún no hay comentarios.\n¡Sé el primero en decir algo!');
    } else {
      content = Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        for (final r in visible) ...[
          _thread(r, replies[r.id] ?? const [], data, me),
          const SizedBox(height: 10),
        ],
        if (roots.length > visible.length)
          Center(
              child: TextButton(
                  onPressed: () => setState(() => _shown += 10),
                  child: Text(
                      'Ver más comentarios (${roots.length - visible.length})'))),
      ]);
    }

    return Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      _heading(items?.length ?? 0),
      const SizedBox(height: 14),
      if (me == null)
        _note(Icons.person_outline_rounded,
            pv.isLoading && data == null
                ? 'Cargando tu perfil…'
                : 'Elige un perfil para comentar.')
      else
        _Composer(
            api: widget.api,
            me: me,
            hint: 'Escribe un comentario…',
            label: 'Comentar',
            onSubmit: (t) => _post(t)),
      AnimatedSize(
          duration: const Duration(milliseconds: 200),
          alignment: Alignment.topCenter,
          child: _msg == null
              ? const SizedBox(width: double.infinity)
              : Container(
                  width: double.infinity,
                  margin: const EdgeInsets.only(top: 10),
                  padding:
                      const EdgeInsets.symmetric(horizontal: 12, vertical: 9),
                  decoration: BoxDecoration(
                      color: const Color(0x33E50914),
                      borderRadius: BorderRadius.circular(10)),
                  child: Row(children: [
                    const Icon(Icons.error_outline_rounded,
                        size: 18, color: Colors.white70),
                    const SizedBox(width: 8),
                    Expanded(
                        child: Text(_msg!,
                            style: const TextStyle(
                                fontSize: 13, color: Colors.white))),
                  ]))),
      const SizedBox(height: 16),
      content,
    ]);
  }
}

// ---------------------------------------------------------------------------
//  Un comentario
// ---------------------------------------------------------------------------

class _CommentView extends StatelessWidget {
  const _CommentView({
    required this.api,
    required this.comment,
    required this.author,
    required this.mine,
    required this.canInteract,
    required this.small,
    required this.known,
    required this.meKey,
    required this.highlight,
    required this.body,
    required this.reactOpen,
    required this.onLike,
    required this.onToggleReact,
    required this.onReact,
    required this.onReply,
    required this.onEdit,
    required this.onDelete,
  });

  final Api api;
  final CommentItem comment;
  final UserProfile author;
  final bool mine, canInteract, small, reactOpen;

  /// Claves de los perfiles que existen (más `todos`): lo que se resalta como mención.
  final Set<String> known;

  /// Clave del perfil actual: si lo mencionan, su mención se destaca más.
  final String? meKey;

  /// Resalta el comentario un momento (se llegó a él desde un aviso).
  final bool highlight;

  /// Si no es null sustituye al texto (el editor en línea).
  final Widget? body;
  final VoidCallback onLike, onToggleReact, onReply, onEdit, onDelete;
  final void Function(String emoji) onReact;

  Widget _text(String t) {
    const base = TextStyle(fontSize: 14.5, height: 1.4, color: Color(0xE6FFFFFF));
    final spans = <InlineSpan>[];
    var last = 0;
    for (final m in _mentionRe.allMatches(t)) {
      final word = m.group(2)!;
      // Igual que en el servidor: la puntuación final ("@Ana.") no es parte del nombre.
      var w = word.toLowerCase();
      while (w.isNotEmpty && !known.contains(w) && _isTail(w[w.length - 1])) {
        w = w.substring(0, w.length - 1);
      }
      if (w.isEmpty || !known.contains(w)) continue;
      final start = m.start + m.group(1)!.length; // posición del "@"
      final end = start + 1 + w.length;
      if (start > last) spans.add(TextSpan(text: t.substring(last, start)));
      final toMe = w == 'todos' || w == meKey;
      spans.add(TextSpan(
          text: t.substring(start, end),
          style: TextStyle(
              color: _mention,
              fontWeight: FontWeight.w700,
              backgroundColor: toMe ? const Color(0x336CB6FF) : null)));
      last = end;
    }
    if (spans.isEmpty) return Text(t, style: base);
    if (last < t.length) spans.add(TextSpan(text: t.substring(last)));
    return Text.rich(TextSpan(style: base, children: spans));
  }

  Widget _action(IconData icon, String label, VoidCallback? onTap,
      {Color color = Colors.white60}) {
    return InkWell(
      borderRadius: BorderRadius.circular(16),
      onTap: onTap,
      child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
          child: Row(mainAxisSize: MainAxisSize.min, children: [
            Icon(icon, size: 17, color: color),
            if (label.isNotEmpty) ...[
              const SizedBox(width: 5),
              Text(label,
                  style: TextStyle(
                      fontSize: 12.5,
                      fontWeight: FontWeight.w600,
                      color: color)),
            ],
          ])),
    );
  }

  Widget _reactionChips() => Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Wrap(spacing: 6, runSpacing: 6, children: [
        for (final e in comment.reactions.entries)
          InkWell(
              borderRadius: BorderRadius.circular(14),
              onTap: canInteract ? () => onReact(e.key) : null,
              child: Container(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                  decoration: BoxDecoration(
                      color: comment.mine == e.key
                          ? const Color(0x33E50914)
                          : const Color(0x14FFFFFF),
                      border: Border.all(
                          color: comment.mine == e.key
                              ? _accent
                              : Colors.transparent),
                      borderRadius: BorderRadius.circular(14)),
                  child: Row(mainAxisSize: MainAxisSize.min, children: [
                    Text(e.key, style: const TextStyle(fontSize: 14)),
                    const SizedBox(width: 4),
                    Text('${e.value}',
                        style: const TextStyle(
                            fontSize: 12, fontWeight: FontWeight.w700)),
                  ]))),
      ]));

  Widget _reactionPicker() => Container(
      margin: const EdgeInsets.only(top: 6),
      padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 4),
      decoration: BoxDecoration(
          color: const Color(0xFF242424),
          borderRadius: BorderRadius.circular(24)),
      child: Row(mainAxisSize: MainAxisSize.min, children: [
        for (final e in _reactions)
          InkWell(
              borderRadius: BorderRadius.circular(20),
              onTap: () => onReact(e),
              child: Container(
                  padding: const EdgeInsets.all(6),
                  decoration: BoxDecoration(
                      color: comment.mine == e
                          ? const Color(0x33E50914)
                          : Colors.transparent,
                      shape: BoxShape.circle),
                  child: Text(e, style: const TextStyle(fontSize: 22)))),
      ]));

  @override
  Widget build(BuildContext context) {
    final c = comment;
    return AnimatedContainer(
        duration: const Duration(milliseconds: 500),
        curve: Curves.easeOut,
        decoration: BoxDecoration(
            color: highlight ? const Color(0x2EFFC857) : Colors.transparent,
            borderRadius: BorderRadius.circular(12)),
        child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Padding(
          padding: const EdgeInsets.only(top: 2),
          child:
              AvatarCircle(api: api, profile: author, radius: small ? 13 : 17)),
      SizedBox(width: small ? 8 : 10),
      Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Row(children: [
          Flexible(
              child: Text(author.username,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                      fontSize: 13.5, fontWeight: FontWeight.w700))),
          const SizedBox(width: 8),
          Text(_ago(c.ts),
              style: const TextStyle(fontSize: 12, color: Colors.white38)),
          if (c.edited > 0)
            const Text('  ·  editado',
                style: TextStyle(fontSize: 12, color: Colors.white38)),
          const Spacer(),
          if (mine)
            SizedBox(
                width: 30,
                height: 24,
                child: PopupMenuButton<String>(
                    padding: EdgeInsets.zero,
                    tooltip: 'Más',
                    color: const Color(0xFF242424),
                    shape: RoundedRectangleBorder(
                        borderRadius: BorderRadius.circular(12)),
                    icon: const Icon(Icons.more_horiz_rounded,
                        size: 20, color: Colors.white54),
                    onSelected: (v) => v == 'edit' ? onEdit() : onDelete(),
                    itemBuilder: (_) => const [
                          PopupMenuItem(
                              value: 'edit',
                              child: Row(children: [
                                Icon(Icons.edit_outlined, size: 18),
                                SizedBox(width: 10),
                                Text('Editar'),
                              ])),
                          PopupMenuItem(
                              value: 'delete',
                              child: Row(children: [
                                Icon(Icons.delete_outline_rounded,
                                    size: 18, color: Color(0xFFFF6B6B)),
                                SizedBox(width: 10),
                                Text('Eliminar',
                                    style: TextStyle(color: Color(0xFFFF6B6B))),
                              ])),
                        ])),
        ]),
        const SizedBox(height: 3),
        if (body != null) body! else _text(c.text),
        if (body == null) ...[
          if (c.reactions.isNotEmpty) _reactionChips(),
          const SizedBox(height: 4),
          Wrap(children: [
            _action(
                c.liked
                    ? Icons.favorite_rounded
                    : Icons.favorite_border_rounded,
                c.likes > 0 ? '${c.likes}' : 'Me gusta',
                canInteract ? onLike : null,
                color: c.liked ? _accent : Colors.white60),
            _action(
                c.mine != null
                    ? Icons.emoji_emotions_rounded
                    : Icons.add_reaction_outlined,
                'Reaccionar',
                canInteract ? onToggleReact : null,
                color: reactOpen || c.mine != null
                    ? const Color(0xFFFFC857)
                    : Colors.white60),
            _action(Icons.reply_rounded, 'Responder',
                canInteract ? onReply : null),
          ]),
          AnimatedSize(
              duration: const Duration(milliseconds: 160),
              alignment: Alignment.topLeft,
              child: reactOpen ? _reactionPicker() : const SizedBox.shrink()),
        ],
      ])),
    ]));
  }
}

// ---------------------------------------------------------------------------
//  Caja de texto con emojis (sirve para comentar, responder y editar)
// ---------------------------------------------------------------------------

const _emojis =
    '😀 😃 😄 😁 😆 😅 😂 🤣 🥲 😊 😇 🙂 😉 😍 🥰 😘 😋 😛 😜 🤪 🤔 🤨 😐 😑 😶 🙄 😏 😴 😮 😯 😲 🥺 😢 😭 😤 😠 😡 🤯 😱 😨 😰 😓 🤗 🤭 🤩 🥳 😎 🤓 🧐 😈 💀 👻 🤡 '
    '👍 👎 👏 🙌 🙏 💪 👀 🤝 ✌️ 🤞 👌 🤌 👋 🔥 ✨ 💥 💯 ❤️ 🧡 💛 💚 💙 💜 🖤 💔 '
    '🎬 🍿 🎥 ⭐ 🌟 🏆 🎉 🎊 🚀 👑 😬 🤐 🤫 🥱 😪 🤤 🤢 🤮 🤧 🥵 🥶';

class _Sugg {
  const _Sugg(this.name, {this.profile});

  /// Nombre que se escribe tras la `@`.
  final String name;

  /// null = `@todos`.
  final UserProfile? profile;
}

class _Composer extends ConsumerStatefulWidget {
  const _Composer({
    super.key,
    required this.api,
    required this.me,
    required this.hint,
    required this.label,
    required this.onSubmit,
    this.onCancel,
    this.initial = '',
    this.autofocus = false,
    this.showAvatar = true,
    this.compact = false,
  });

  final Api api;
  final UserProfile? me;
  final String hint, label, initial;

  /// Devuelve true si se envió bien (entonces la caja se vacía).
  final Future<bool> Function(String text) onSubmit;
  final VoidCallback? onCancel;
  final bool autofocus, showAvatar, compact;

  @override
  ConsumerState<_Composer> createState() => _ComposerState();
}

class _ComposerState extends ConsumerState<_Composer> {
  late final TextEditingController _c =
      TextEditingController(text: widget.initial);
  final FocusNode _focus = FocusNode();
  bool _emoji = false, _busy = false;

  @override
  void initState() {
    super.initState();
    _c.selection = TextSelection.collapsed(offset: _c.text.length);
    _c.addListener(() => setState(() {}));
    _focus.addListener(() => setState(() {}));
  }

  @override
  void dispose() {
    _c.dispose();
    _focus.dispose();
    super.dispose();
  }

  bool get _canSend =>
      _c.text.trim().isNotEmpty && _c.text.runes.length <= _maxLen && !_busy;

  Future<void> _send() async {
    if (!_canSend) return;
    setState(() => _busy = true);
    final ok = await widget.onSubmit(_c.text.trim());
    if (!mounted) return;
    if (ok) _c.clear();
    setState(() {
      _busy = false;
      if (ok) _emoji = false;
    });
    if (ok) _focus.unfocus();
  }

  void _insert(String e) {
    final t = _c.text;
    final s = _c.selection;
    final a = s.isValid ? s.start : t.length;
    final b = s.isValid ? s.end : t.length;
    if (t.runes.length + e.runes.length > _maxLen) return;
    _c.value = TextEditingValue(
        text: t.replaceRange(a, b, e),
        selection: TextSelection.collapsed(offset: a + e.length));
  }

  /// Mención que se está escribiendo: el `@texto` pegado al cursor, si lo hay.
  ({int start, String query})? _activeMention() {
    final sel = _c.selection;
    if (!sel.isValid || !sel.isCollapsed || sel.start > _c.text.length) {
      return null;
    }
    final before = _c.text.substring(0, sel.start);
    final m = RegExp(r'(^|[^\p{L}\p{N}_.-])@([\p{L}\p{N}_.-]*)$', unicode: true)
        .firstMatch(before);
    if (m == null) return null;
    final q = m.group(2)!;
    return (start: sel.start - q.length - 1, query: q);
  }

  /// Perfiles (y `@todos`) que encajan con lo escrito tras la `@`: primero los que empiezan
  /// así y luego los que lo contienen.
  List<_Sugg> _suggest(String query, ProfilesData? data) {
    final q = query.toLowerCase();
    final me = widget.me?.key;
    final out = <_Sugg>[];
    if ('todos'.startsWith(q)) out.add(const _Sugg('todos'));
    final people = [
      for (final p in data?.items ?? const <UserProfile>[])
        if (p.key != me) p
    ];
    for (final p in people) {
      if (p.key.startsWith(q)) out.add(_Sugg(p.username, profile: p));
    }
    if (q.isNotEmpty) {
      for (final p in people) {
        if (!p.key.startsWith(q) && p.key.contains(q)) {
          out.add(_Sugg(p.username, profile: p));
        }
      }
    }
    return out.take(6).toList();
  }

  /// Sustituye el `@texto` en curso por `@Nombre ` y deja el cursor detrás.
  void _pick(_Sugg s, int start) {
    final t = _c.text;
    final sel = _c.selection;
    final end = sel.isValid ? sel.start.clamp(start, t.length).toInt() : t.length;
    final ins = '@${s.name} ';
    if (t.runes.length - (end - start) + ins.runes.length > _maxLen) return;
    _c.value = TextEditingValue(
        text: t.replaceRange(start, end, ins),
        selection: TextSelection.collapsed(offset: start + ins.length));
    // Con el mando, el foco se queda donde está; en el móvil, vuelve al campo.
    if (!ref.read(tvModeProvider)) _focus.requestFocus();
  }

  /// Botón "@": escribe una `@` en el cursor (útil sobre todo con el mando).
  void _startMention() {
    final t = _c.text;
    final s = _c.selection;
    final at = s.isValid ? s.start.clamp(0, t.length).toInt() : t.length;
    final prev = at > 0 ? t[at - 1] : ' ';
    _insert(RegExp(r'\s').hasMatch(prev) ? '@' : ' @');
    if (!ref.read(tvModeProvider)) _focus.requestFocus();
  }

  Widget _suggestPanel(List<_Sugg> list, int start) => Container(
      margin: const EdgeInsets.only(top: 6),
      decoration: BoxDecoration(
          color: const Color(0xFF242424),
          borderRadius: BorderRadius.circular(14)),
      clipBehavior: Clip.antiAlias,
      child: Column(mainAxisSize: MainAxisSize.min, children: [
        for (final s in list)
          InkWell(
              onTap: () => _pick(s, start),
              child: Padding(
                  padding:
                      const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                  child: Row(children: [
                    if (s.profile != null)
                      AvatarCircle(api: widget.api, profile: s.profile!, radius: 13)
                    else
                      const CircleAvatar(
                          radius: 13,
                          backgroundColor: Color(0x336CB6FF),
                          child: Icon(Icons.groups_rounded,
                              size: 16, color: _mention)),
                    const SizedBox(width: 10),
                    Text('@${s.name}',
                        style: const TextStyle(
                            fontSize: 14, fontWeight: FontWeight.w700)),
                    if (s.profile == null) ...[
                      const SizedBox(width: 8),
                      const Flexible(
                          child: Text('Avisar a todos',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                  fontSize: 12.5, color: Colors.white54))),
                    ],
                  ]))),
      ]));

  Widget _emojiPanel() => Container(
      height: 150,
      margin: const EdgeInsets.only(top: 6),
      decoration: BoxDecoration(
          color: const Color(0xFF1E1E1E),
          borderRadius: BorderRadius.circular(14)),
      child: SingleChildScrollView(
          padding: const EdgeInsets.all(6),
          child: Wrap(children: [
            for (final e in _emojis.split(' '))
              InkWell(
                  borderRadius: BorderRadius.circular(8),
                  onTap: () => _insert(e),
                  child: SizedBox(
                      width: 40,
                      height: 38,
                      child: Center(
                          child: Text(e, style: const TextStyle(fontSize: 22))))),
          ])));

  @override
  Widget build(BuildContext context) {
    final me = widget.me;
    final mention = _activeMention();
    final sugg = mention == null
        ? const <_Sugg>[]
        : _suggest(mention.query, ref.watch(profilesProvider).valueOrNull);
    final active = _focus.hasFocus ||
        _c.text.trim().isNotEmpty ||
        widget.onCancel != null ||
        _emoji;
    return Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
      if (widget.showAvatar) ...[
        if (me != null)
          AvatarCircle(
              api: widget.api, profile: me, radius: widget.compact ? 13 : 17)
        else
          CircleAvatar(
              radius: widget.compact ? 13 : 17,
              backgroundColor: Colors.white12,
              child: const Icon(Icons.person, size: 18, color: Colors.white54)),
        const SizedBox(width: 10),
      ],
      Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Container(
            decoration: BoxDecoration(
                color: const Color(0x1AFFFFFF),
                borderRadius: BorderRadius.circular(20)),
            child: Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
              Expanded(
                  child: TvTextEntry(
                      multiline: true,
                      borderRadius: 20,
                      child: TextField(
                          controller: _c,
                          focusNode: _focus,
                          autofocus: widget.autofocus,
                          minLines: 1,
                          maxLines: 6,
                          maxLength: _maxLen,
                          maxLengthEnforcement: MaxLengthEnforcement.enforced,
                          keyboardType: TextInputType.multiline,
                          textCapitalization: TextCapitalization.sentences,
                          cursorColor: _accent,
                          // Con el teclado abierto, que se vea también "Comentar".
                          scrollPadding:
                              const EdgeInsets.fromLTRB(20, 20, 20, 80),
                          style: const TextStyle(fontSize: 14.5, height: 1.35),
                          decoration: InputDecoration(
                              isDense: true,
                              counterText: '',
                              border: InputBorder.none,
                              enabledBorder: InputBorder.none,
                              focusedBorder: InputBorder.none,
                              filled: false,
                              hintText: widget.hint,
                              hintStyle: const TextStyle(color: Colors.white38),
                              contentPadding: const EdgeInsets.fromLTRB(
                                  16, 11, 4, 11))))),
              IconButton(
                  tooltip: 'Mencionar',
                  visualDensity: VisualDensity.compact,
                  icon: const Icon(Icons.alternate_email_rounded,
                      size: 21, color: Colors.white54),
                  onPressed: _startMention),
              IconButton(
                  tooltip: 'Emojis',
                  visualDensity: VisualDensity.compact,
                  icon: Icon(
                      _emoji
                          ? Icons.keyboard_alt_outlined
                          : Icons.emoji_emotions_outlined,
                      size: 22,
                      color: _emoji ? const Color(0xFFFFC857) : Colors.white54),
                  onPressed: () {
                    setState(() => _emoji = !_emoji);
                    // Con el mando, el foco se queda en el botón.
                    final tv = ProviderScope.containerOf(context, listen: false)
                        .read(tvModeProvider);
                    if (tv) return;
                    if (_emoji) {
                      FocusScope.of(context).unfocus(); // baja el teclado del sistema
                    } else {
                      _focus.requestFocus();
                    }
                  }),
            ])),
        if (sugg.isNotEmpty) _suggestPanel(sugg, mention!.start),
        if (_emoji) _emojiPanel(),
        if (active)
          Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Row(mainAxisAlignment: MainAxisAlignment.end, children: [
                if (_c.text.runes.length > _maxLen - 100)
                  Padding(
                      padding: const EdgeInsets.only(right: 10),
                      child: Text('${_c.text.runes.length}/$_maxLen',
                          style: const TextStyle(
                              fontSize: 11.5, color: Colors.white38))),
                if (widget.onCancel != null)
                  TextButton(
                      style: TextButton.styleFrom(
                          foregroundColor: Colors.white70,
                          minimumSize: const Size(0, 36)),
                      onPressed: _busy ? null : widget.onCancel,
                      child: const Text('Cancelar')),
                const SizedBox(width: 6),
                FilledButton(
                    style: FilledButton.styleFrom(
                        backgroundColor: _accent,
                        foregroundColor: Colors.white,
                        disabledBackgroundColor: Colors.white12,
                        disabledForegroundColor: Colors.white38,
                        shape: const StadiumBorder(),
                        minimumSize: const Size(0, 36),
                        padding: const EdgeInsets.symmetric(horizontal: 18),
                        textStyle: const TextStyle(
                            fontWeight: FontWeight.w700, fontSize: 13.5)),
                    onPressed: _canSend ? _send : null,
                    child: _busy
                        ? const SizedBox(
                            width: 16,
                            height: 16,
                            child: CircularProgressIndicator(
                                strokeWidth: 2, color: Colors.white70))
                        : Text(widget.label)),
              ])),
      ])),
    ]);
  }
}