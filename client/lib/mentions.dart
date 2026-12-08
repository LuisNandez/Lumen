import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:shared/shared.dart' show UserProfile;

import 'api.dart';
import 'audiobooks.dart' show audioBooksProvider, openBook;
import 'comments.dart' show commentTargetProvider;
import 'core.dart';
import 'native.dart';
import 'peticiones.dart' show openRequestSheet;
import 'profiles.dart' show AvatarCircle, profilesProvider;
import 'remote.dart';
import 'sounds.dart';
import 'theater.dart' show DetailScreen, ShowScreen;
import 'upcoming.dart' show showUpcomingSheet;

// ===========================================================================
//  Menciones en los comentarios (@Nombre, @todos) y respuestas a tus comentarios.
//
//  El servidor guarda un aviso por cada perfil mencionado (así llega aunque la app estuviera
//  cerrada) y lo emite por el WebSocket (`mentions`). Aquí se piden esos avisos, se muestran
//  en la campanita (Novedades) y, si son nuevos, suenan y salen en la barra de Android.
//  Al abrir uno se lleva a la persona a la ficha y, dentro de ella, al comentario exacto
//  (ver CommentTarget en comments.dart).
// ===========================================================================

const _blue = Color(0xFF6CB6FF);
const _red = Color(0xFFE50914);

/// Un aviso de mención tal como lo da el servidor.
class MentionItem {
  const MentionItem({
    required this.id,
    required this.scope,
    required this.key,
    required this.by,
    required this.byName,
    this.avatar,
    this.avatarV = 0,
    required this.text,
    required this.title,
    required this.ts,
    this.read = false,
    this.all = false,
    this.reply = false,
  });

  /// Id del comentario donde te mencionaron.
  final String id;

  /// Ámbito y clave de la ficha (`v` película, `s` serie, `u` estreno, `t` petición,
  /// `b` audiolibro), y quién mencionó.
  final String scope, key, by, byName;
  final String? avatar;
  final int avatarV, ts;

  /// Extracto del comentario y título de la ficha.
  final String text, title;
  final bool read;

  /// true si te alcanzó por un `@todos` (no te nombraron a ti).
  final bool all;

  /// true si es una respuesta a un comentario tuyo (no una mención).
  final bool reply;

  /// Título del aviso: quién y qué hizo.
  String get headline => reply
      ? '$byName respondió a tu comentario'
      : all
          ? '$byName mencionó a todos'
          : '$byName te mencionó';

  String get thread => '$scope:$key';

  UserProfile get author =>
      UserProfile(byName, avatar: avatar, avatarV: avatarV);

  MentionItem asRead() => MentionItem(
      id: id,
      scope: scope,
      key: key,
      by: by,
      byName: byName,
      avatar: avatar,
      avatarV: avatarV,
      text: text,
      title: title,
      ts: ts,
      read: true,
      all: all,
      reply: reply);

  factory MentionItem.fromJson(Map<String, dynamic> j) => MentionItem(
      id: '${j['id']}',
      scope: '${j['scope']}',
      key: '${j['key']}',
      by: '${j['by']}',
      byName: '${j['byName'] ?? 'Alguien'}',
      avatar: j['avatar'] as String?,
      avatarV: (j['avatarV'] as num?)?.toInt() ?? 0,
      text: '${j['text'] ?? ''}',
      title: '${j['title'] ?? ''}',
      ts: (j['ts'] as num?)?.toInt() ?? 0,
      read: j['read'] == true,
      all: j['all'] == true,
      reply: j['reply'] == true);
}

/// Pulso con el que el WebSocket avisa de menciones: `users` son las claves de los perfiles
/// afectados (lista vacía = cualquiera).
class MentionsPulse extends Notifier<({List<String> users, int n})> {
  @override
  ({List<String> users, int n}) build() => (users: const <String>[], n: 0);
  void bump(List<String> users) => state = (users: users, n: state.n + 1);
}

final mentionsPulseProvider =
    NotifierProvider<MentionsPulse, ({List<String> users, int n})>(
        MentionsPulse.new);

/// Avisos de menciones del perfil actual, los más recientes primero.
class MentionsNotifier extends Notifier<List<MentionItem>> {
  bool _busy = false, _again = false;
  int _gen = 0;

  String get _me =>
      ref.read(profilesProvider).valueOrNull?.currentProfile?.key ?? '';

  @override
  List<MentionItem> build() {
    final gen = ++_gen;
    ref.onDispose(() => _gen++);
    ref.watch(sessionProvider);
    final me = ref.watch(
        profilesProvider.select((p) => p.valueOrNull?.currentProfile?.key));
    // Cada aviso del servidor (o volver a conectar) pide la lista otra vez.
    ref.listen(mentionsPulseProvider, (_, p) {
      if (p.users.isEmpty || (me != null && p.users.contains(me))) refresh();
    });
    ref.listen(remoteProvider.select((r) => r.connected), (_, now) {
      if (now) refresh();
    });
    if (me != null) {
      Future.microtask(() {
        if (gen == _gen) refresh();
      });
    }
    return const [];
  }

  Future<void> refresh() async {
    if (_busy) {
      _again = true;
      return;
    }
    final gen = _gen;
    final api = ref.read(apiProvider);
    if (api == null || _me.isEmpty) return;
    _busy = true;
    try {
      final raw = await api.mentions();
      if (gen != _gen) return;
      final list = [for (final e in raw) MentionItem.fromJson(e)];
      state = list;
      _announce(list);
    } catch (_) {
      // Servidor apagado o anterior a las menciones: se queda como estaba.
    } finally {
      _busy = false;
      if (_again && gen == _gen) {
        _again = false;
        unawaited(refresh());
      }
    }
  }

  /// Sonido y aviso de Android para las menciones que este dispositivo aún no había visto.
  /// La primera vez que se piden en un dispositivo, lo que ya había no se avisa.
  void _announce(List<MentionItem> list) {
    final prefs = ref.read(prefsProvider);
    final host = ref.read(sessionProvider)?.host ?? '';
    final key = 'mention_seen:$host:$_me';
    final raw = prefs.getString(key);
    final ids = {for (final m in list) m.id};
    var seen = <String>{};
    try {
      if (raw != null) seen = {for (final e in jsonDecode(raw) as List) '$e'};
    } catch (_) {}
    prefs.setString(key, jsonEncode(ids.toList()));
    if (raw == null) return;
    final fresh = [
      for (final m in list)
        if (!m.read && !seen.contains(m.id)) m
    ];
    if (fresh.isEmpty) return;
    Sfx.play(Snd.notificacion, force: true); // una vez, aunque lleguen varias a la vez
    if (fresh.length > 3) {
      NativeBridge.notify(9000, 'Tienes ${fresh.length} avisos nuevos',
          'Ábrelas desde la campanita.');
      return;
    }
    for (final m in fresh) {
      NativeBridge.notify(
          9000 + (m.id.hashCode & 0xFFFF),
          m.headline,
          m.title.isEmpty ? m.text : 'En «${m.title}»: ${m.text}');
    }
  }

  void markRead(String id) {
    if (!state.any((m) => m.id == id && !m.read)) return;
    Sfx.play(Snd.marcarVisto, force: true);
    state = [for (final m in state) m.id == id ? m.asRead() : m];
    final api = ref.read(apiProvider);
    if (api != null) {
      unawaited(api.markMentionsRead(ids: [id]).catchError((_) {}));
    }
  }

  void markAllRead() {
    if (!state.any((m) => !m.read)) return;
    state = [for (final m in state) m.asRead()];
    final api = ref.read(apiProvider);
    if (api != null) unawaited(api.markMentionsRead(all: true).catchError((_) {}));
  }

  void remove(String id) {
    state = [
      for (final m in state)
        if (m.id != id) m
    ];
    final api = ref.read(apiProvider);
    if (api != null) unawaited(api.deleteMention(id).catchError((_) {}));
  }
}

final mentionsProvider =
    NotifierProvider<MentionsNotifier, List<MentionItem>>(MentionsNotifier.new);

/// Cuántas menciones hay sin abrir.
final mentionsUnreadProvider = Provider<int>(
    (ref) => ref.watch(mentionsProvider).where((m) => !m.read).length);

/// Abre la ficha donde te mencionaron y te lleva al comentario (con desplazamiento
/// automático y un breve resaltado). Si la ficha ya no existe, lo dice.
Future<void> openMention(
    BuildContext context, WidgetRef ref, MentionItem m) async {
  final api = ref.read(apiProvider);
  if (api == null) return;
  ref.read(mentionsProvider.notifier).markRead(m.id);
  final nav = Navigator.of(context);
  final messenger = ScaffoldMessenger.of(context);
  final target = ref.read(commentTargetProvider.notifier);
  void gone() {
    target.clear();
    messenger.showSnackBar(SnackBar(
        content: Text(m.title.isEmpty
            ? 'Esa ficha ya no está disponible.'
            : '«${m.title}» ya no está disponible.')));
  }

  // Lo fija antes de abrir: la sección de comentarios de la ficha lo recoge al construirse.
  target.go(m.thread, m.id);
  switch (m.scope) {
    case 'v':
      nav.push(MaterialPageRoute(builder: (_) => DetailScreen(videoId: m.key)));
    case 's':
      nav.push(MaterialPageRoute(builder: (_) => ShowScreen(showId: m.key)));
    case 'u':
      {
        final list = await ref.read(upcomingProvider.future);
        final hit = [
          for (final u in list)
            if (u.key == m.key) u
        ];
        if (hit.isEmpty) {
          gone();
          return;
        }
        if (!context.mounted) return;
        await showUpcomingSheet(context, api, hit.first);
      }
    case 't':
      {
        if (!await openRequestSheet(context, ref, m.key)) gone();
      }
    case 'b':
      {
        List<dynamic> books = const [];
        try {
          books = await ref.read(audioBooksProvider.future);
        } catch (_) {}
        final hit = [
          for (final b in books)
            if (b.id == m.key) b
        ];
        if (hit.isEmpty) {
          gone();
          return;
        }
        if (!context.mounted) return;
        openBook(context, api, hit.first);
      }
    default:
      gone();
  }
}

String _ago(int ms) {
  final d = DateTime.now().difference(DateTime.fromMillisecondsSinceEpoch(ms));
  if (d.inMinutes < 1) return 'ahora';
  if (d.inMinutes < 60) return 'hace ${d.inMinutes} min';
  if (d.inHours < 24) return 'hace ${d.inHours} h';
  if (d.inDays < 30) return 'hace ${d.inDays} ${d.inDays == 1 ? 'día' : 'días'}';
  final n = d.inDays ~/ 30;
  return 'hace $n ${n == 1 ? 'mes' : 'meses'}';
}

/// Fila de la campanita para una mención: quién, en qué ficha y el comentario.
class MentionTile extends StatelessWidget {
  const MentionTile(
      {super.key,
      required this.api,
      required this.item,
      required this.onOpen});
  final Api api;
  final MentionItem item;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final head = item.headline;
    return InkWell(
      focusColor: Colors.white12,
      onTap: onOpen,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(16, 10, 16, 10),
        child: Row(crossAxisAlignment: CrossAxisAlignment.center, children: [
          Stack(clipBehavior: Clip.none, children: [
            AvatarCircle(api: api, profile: item.author, radius: 24),
            Positioned(
                right: -4,
                bottom: -4,
                child: Container(
                    padding: const EdgeInsets.all(3),
                    decoration: const BoxDecoration(
                        color: Color(0xFF141414), shape: BoxShape.circle),
                    child: Icon(
                        item.reply
                            ? Icons.reply_rounded
                            : Icons.alternate_email_rounded,
                        size: 13,
                        color: _blue))),
          ]),
          const SizedBox(width: 16),
          Expanded(
            child:
                Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(head,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                      color: _blue, fontSize: 12, fontWeight: FontWeight.w600)),
              const SizedBox(height: 2),
              if (item.title.isNotEmpty)
                Text(item.title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                        fontSize: 15,
                        fontWeight:
                            item.read ? FontWeight.w500 : FontWeight.w700)),
              const SizedBox(height: 2),
              Text(item.text,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                      color: Colors.white70, fontSize: 13, height: 1.3)),
              const SizedBox(height: 2),
              Text(_ago(item.ts),
                  style: const TextStyle(color: Colors.white38, fontSize: 12)),
            ]),
          ),
          if (!item.read)
            const Padding(
              padding: EdgeInsets.only(left: 8),
              child: Icon(Icons.circle, size: 10, color: _red),
            ),
        ]),
      ),
    );
  }
}
