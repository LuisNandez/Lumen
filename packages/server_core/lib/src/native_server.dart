import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:path/path.dart' as p;
import 'package:shared/shared.dart';

import 'audiobooks.dart';
import 'auth.dart' show PairedDevice;
import 'avatar_tool.dart';
import 'requests.dart';
import 'server_models.dart' show ServerConfig, LibraryEntry, EpisodeRow;
import 'users.dart' show AvatarStore;

typedef _Map = Map<String, dynamic>;
List<_Map> _rows(Object? v) =>
    (v as List? ?? const []).whereType<_Map>().toList();
_Map _map(Object? v) => v is _Map ? v : <String, dynamic>{};

/// The desktop window is a local administrator of the Rust process. Closing its
/// input pipe also stops the process if Windows terminates the window.
class MediaServer {
  MediaServer(this.config);
  final ServerConfig config;
  Process? _process;
  bool _ready = false;
  final _pending = <int, Completer<dynamic>>{};
  final _changes = StreamController<void>.broadcast();
  final _arrivals = StreamController<NewRequestEvent>.broadcast();
  _Map _state = {};
  int _next = 0;
  Timer? _debounce;
  late AudioBookStore audioBooks;
  late AvatarStore _avatars;
  bool get running => _ready;
  Stream<void> get changes => _changes.stream;
  Stream<NewRequestEvent> get requestArrivals => _arrivals.stream;

  Future<void> start() async {
    if (_process != null) return;
    final name = Platform.isWindows ? 'lumen-server.exe' : 'lumen-server';
    final candidates = [
      if (Platform.environment['LUMEN_SERVER_BIN'] case final String path) path,
      p.join(p.dirname(Platform.resolvedExecutable), name),
      for (final root in [
        Directory.current.path,
        p.join(Directory.current.path, 'server'),
        p.join(Directory.current.path, '..', 'server')
      ])
        for (final mode in ['release', 'debug'])
          p.join(root, 'target', mode, name),
    ];
    final binary =
        candidates.map(File.new).where((f) => f.existsSync()).firstOrNull;
    if (binary == null) {
      throw StateError(
          'Falta $name. Compila el servidor con cargo build --release desde server/.');
    }
    final child = await Process.start(binary.absolute.path, [
      config.root,
      '${config.port}'
    ], environment: {
      'LUMEN_MANAGED': '1',
      'LUMEN_OPEN': config.openAccess ? '1' : '0',
      'LUMEN_DATA': p.absolute(config.dataDir),
      'LUMEN_LANGUAGE': config.language,
      'TMDB_KEY': config.tmdbKey ?? '',
      if (config.name != null) 'LUMEN_NAME': config.name!,
      if (config.avatarsDir != null) 'LUMEN_AVATARS': config.avatarsDir!,
      if (config.updatesDir != null) 'LUMEN_UPDATES': config.updatesDir!,
    });
    _process = child;
    final ready = Completer<void>();
    var lastError = '';
    child.stderr
        .transform(utf8.decoder)
        .transform(const LineSplitter())
        .listen((line) {
      lastError = line;
      print(line);
    });
    child.stdout.transform(utf8.decoder).transform(const LineSplitter()).listen(
        (line) {
      if (!line.startsWith('{')) {
        print(line);
        return;
      }
      final message = jsonDecode(line) as _Map;
      if (message['reply'] case final int id) {
        final c = _pending.remove(id);
        if (message.containsKey('error')) {
          c?.completeError(StateError(message['error'] as String));
        } else {
          c?.complete(message['value']);
        }
      } else if (message['event'] == 'ready') {
        if (!ready.isCompleted) ready.complete();
      } else if (message['event'] == 'changed' && running) {
        _debounce ??= Timer(const Duration(milliseconds: 200), () {
          _debounce = null;
          if (running)
            _refresh().catchError((Object e) {
              print(e);
            });
        });
      } else if (message['event'] == 'request') {
        final m = _map(message['value']);
        _arrivals.add(NewRequestEvent(m['tmdbId'], m['title'],
            year: m['year'],
            posterUrl: m['posterUrl'],
            device: m['device'],
            alsoBy: List<String>.from(m['alsoBy'])));
      }
    }, onDone: () {
      final error = StateError(
          lastError.isEmpty ? 'El proceso del servidor se cerró.' : lastError);
      if (!ready.isCompleted) ready.completeError(error);
      for (final c in _pending.values) {
        c.completeError(error);
      }
      _pending.clear();
      _debounce?.cancel();
      _debounce = null;
      _process = null;
      _ready = false;
      _state = {};
      _changes.add(null);
    });
    try {
      await ready.future;
      _avatars = AvatarStore(avatarsPath);
      audioBooks = AudioBookStore(
          Directory(p.join(config.dataDir, 'audiobooks')),
          onChanged: () => _action('libraryChanged'));
      await _refresh();
      _ready = true;
      _changes.add(null);
    } catch (_) {
      await stop();
      rethrow;
    }
  }

  Future<void> stop() async {
    final child = _process;
    if (child == null) return;
    _ready = false;
    _debounce?.cancel();
    _debounce = null;
    try {
      child.stdin.writeln(jsonEncode({'op': 'stop'}));
      await child.stdin.close();
    } on IOException {/* The process may already have exited. */}
    await child.exitCode.timeout(const Duration(seconds: 5), onTimeout: () {
      child.kill();
      return child.exitCode;
    });
  }

  Future<dynamic> _rpc(String op, [_Map args = const {}]) async {
    final child = _process;
    if (child == null) throw StateError('El servidor está detenido.');
    final id = ++_next;
    final c = _pending[id] = Completer<dynamic>();
    child.stdin.writeln(jsonEncode({'op': op, 'id': id, 'args': args}));
    return c.future;
  }

  Future<void> _refresh() async {
    _state = _map(await _rpc('snapshot'));
    _changes.add(null);
  }

  Future<dynamic> _change(String op, [_Map args = const {}]) async {
    final result = await _rpc(op, args);
    await _refresh();
    return result;
  }

  void _action(String op, [_Map args = const {}]) {
    unawaited(_change(op, args).then<void>((_) {}, onError: (Object e) {
      print(e);
    }));
  }

  static Future<List<String>> localAddresses(int port) async => [
        for (final i
            in await NetworkInterface.list(type: InternetAddressType.IPv4))
          for (final a in i.addresses) '${a.address}:$port'
      ];
  String get pin => _state['pin'] ?? '';
  bool get openAccess => _state['open'] ?? config.openAccess;
  void setOpenAccess(bool v) => _action('open', {'open': v});
  List<PairedDevice> get pairedList => [
        for (final d in _rows(_state['devices']))
          PairedDevice(d['token'], d['name'],
              alias: d['alias'],
              connected: d['connected'],
              version: d['info']?['version'],
              versionCode: d['info']?['code'],
              lastSeen: d['info']?['seen'] is int
                  ? DateTime.fromMillisecondsSinceEpoch(d['info']['seen'])
                  : null)
      ];
  Map<String, String> get pairedDevices =>
      {for (final d in pairedList) d.token: d.deviceName};
  List<String> get connectedDevices => [
        for (final d in pairedList)
          if (d.connected) d.label
      ];
  void renameDevice(String token, String name) =>
      _action('alias', {'token': token, 'name': name});
  void revoke(String token) => _action('revoke', {'token': token});
  List<UserProfile> get profileList =>
      _rows(_state['users']).map(UserProfile.fromJson).toList();
  Map<String, int> get profileDevices =>
      _map(_state['profileDevices']).cast<String, int>();
  void resetProfilePin(String username) =>
      _action('resetPin', {'username': username});
  void deleteProfile(String username) =>
      _action('deleteUser', {'username': username});
  String get updatesPath =>
      config.updatesDir ?? p.join(config.dataDir, 'updates');
  int? get updateCode => _state['update']?['versionCode'];
  String? get updateVersion => updateCode == null
      ? null
      : '${_state['update']['versionName']} ($updateCode)';
  Map<String, String> get updateSkipped =>
      _map(_state['updateSkipped']).cast<String, String>();
  String get avatarsPath =>
      config.avatarsDir ?? p.join(config.dataDir, 'avatars');
  int get avatarCount => running ? _avatars.scan().length : 0;
  Map<String, String> get avatarProblems {
    if (!running) return {};
    _avatars.scan();
    return _avatars.skipped;
  }

  File? avatarFileOf(String? id) =>
      running && id != null ? _avatars.file(id) : null;
  bool get hasFfmpeg => _state['ffmpeg'] == true;
  bool get tmdbEnabled => running && (config.tmdbKey ?? '').trim().isNotEmpty;
  int get videoCount => _state['count'] ?? 0;
  List<LibraryEntry> get libraryEntries => [
        for (final v in _rows(_state['items']))
          LibraryEntry(
              id: v['id'],
              title: v['title'],
              fileName: v['fileName'],
              isShow: v['isShow'],
              matched: v['matched'],
              hasPoster: v['hasPoster'],
              hasBackdrop: v['hasBackdrop'],
              year: v['year'],
              rating: (v['rating'] as num?)?.toDouble(),
              overview: v['overview'],
              episodes: v['episodes'] ?? 0,
              sizeBytes: v['size'],
              addedMs: v['addedMs'],
              posterV: v['posterV'],
              backdropV: v['backdropV'],
              guessTitle: v['guessTitle'],
              guessYear: v['guessYear'])
      ];
  File? _art(String id, String kind) {
    final f = File(p.join(config.dataDir, 'art', '${id}_$kind.jpg'));
    return f.existsSync() ? f : null;
  }

  File? posterFile(String id) => _art(id, 'poster');
  File? backdropFile(String id) => _art(id, 'backdrop');
  Future<File?> thumbnailFile(String id) async {
    try {
      final path = await _rpc('thumb', {'id': id});
      return path is String ? File(path) : null;
    } on StateError {
      return null;
    }
  }

  Future<List<_Map>> searchTmdb(String query,
          {int? year, String? type}) async =>
      _rows(await _rpc('search', {'q': query, 'year': year, 'type': type}));
  Future<void> applyTmdb(String id, int tmdbId, String type) async {
    await _change('match', {'id': id, 'tmdbId': tmdbId, 'type': type});
  }

  Future<bool> autoMatchEntry(String id) async =>
      await _change('auto', {'id': id}) == true;
  Future<void> setPosterFromFile(String id, String path) async {
    await _change('art', {'id': id, 'path': path, 'kind': 'poster'});
  }

  Future<void> setBackdropFromFile(String id, String path) async {
    await _change('art', {'id': id, 'path': path, 'kind': 'backdrop'});
  }

  Future<void> _fromUrl(String id, String url, String kind) async {
    final before = entryProfile(id)['${kind}V'];
    await updateEntryInfo(id, {'${kind}Url': url});
    if (entryProfile(id)['${kind}V'] == before)
      throw StateError('No se pudo descargar la imagen de esa dirección.');
  }

  Future<void> setPosterFromUrl(String id, String url) =>
      _fromUrl(id, url, 'poster');
  Future<void> setBackdropFromUrl(String id, String url) =>
      _fromUrl(id, url, 'backdrop');
  _Map entryProfile(String id) => _map(_state['profiles']?[id]);
  Future<void> updateEntryInfo(String id, _Map fields) async {
    await _change('edit', {'id': id, 'fields': fields});
  }

  List<EpisodeRow> episodeRows(String id) => [
        for (final e in _rows(_state['episodes']?[id]))
          EpisodeRow(
              id: e['id'],
              season: e['season'],
              episode: e['episode'],
              title: e['title'],
              fileName: e['fileName'],
              manual: e['manual'])
      ];
  Future<int> renameEpisodes(Map<String, String> names) async =>
      (await _change('renameEpisodes', names)) as int;
  void resetEntry(String id) => _action('reset', {'id': id});
  void autoScrapeAll() => _action('scrape');
  List<MovieRequestInfo> get requestList => [
        for (final r in _rows(_state['requests']))
          MovieRequestInfo(r['id'], r['title'],
              type: r['type'] ?? 'movie',
              year: r['year'],
              posterUrl: r['posterUrl'],
              by: List<String>.from(r['byNames']),
              createdMs: r['createdMs'] ?? 0,
              inLibrary: r['inLibrary'])
      ];
  Future<String> fulfillRequest(int tmdbId, String sourcePath,
          {bool move = false}) async =>
      (await _change(
              'fulfill', {'tmdbId': tmdbId, 'path': sourcePath, 'move': move}))
          as String;
  Future<String> fulfillSeriesRequest(int tmdbId, List<EpisodeImport> episodes,
          {bool move = false}) async =>
      (await _change('fulfill', {
        'tmdbId': tmdbId,
        'move': move,
        'episodes': [
          for (final e in episodes)
            {'path': e.path, 'season': e.season, 'episode': e.episode}
        ]
      })) as String;
  void deleteRequest(int tmdbId, [String type = 'movie']) =>
      _action('deleteRequest', {'tmdbId': tmdbId, 'type': type});
  AvatarWorkshop get _workshop => AvatarWorkshop(avatarsPath);

  /// Lee una imagen (JPG, PNG, WebP, GIF, BMP...) para el editor de recorte.
  /// Lanza [FormatException] si no se puede leer.
  Future<AvatarSource> openAvatarImage(String path) => _workshop.open(path);

  /// Paquetes que ya existen: las subcarpetas de la carpeta de avatares, por nombre.
  List<String> avatarPacks() {
    try {
      final d = Directory(avatarsPath);
      if (!d.existsSync()) return const [];
      return [
        for (final e in d.listSync(followLinks: false))
          if (e is Directory) p.basename(e.path)
      ].where(_isPackName).toList()
        ..sort((a, b) => a.toLowerCase().compareTo(b.toLowerCase()));
    } catch (_) {
      return const [];
    }
  }

  bool _isPackName(String n) =>
      isValidAvatarPack(n) && n.toLowerCase() != AvatarWorkshop.originalsFolder;

  /// Crea un paquete nuevo (una subcarpeta) y devuelve su nombre. Si ya existe uno con
  /// ese nombre (sin distinguir mayúsculas) devuelve el existente.
  /// Lanza [FormatException] si el nombre no es válido.
  String createAvatarPack(String name) {
    final n = name.trim();
    if (!_isPackName(n)) {
      throw const FormatException(
          'Nombre de paquete no válido: máximo 64 caracteres, sin \\ / : * ? " < > | % '
          'y sin empezar por punto.');
    }
    for (final e in avatarPacks()) {
      if (e.toLowerCase() == n.toLowerCase()) return e;
    }
    Directory(p.join(avatarsPath, n)).createSync(recursive: true);
    return n;
  }

  /// Carpeta donde se guarda un avatar: la principal ([pack] null o vacío) o la de un paquete.
  AvatarWorkshop _workshopFor(String? pack) {
    if (pack == null || pack.isEmpty) return _workshop;
    if (!_isPackName(pack)) {
      throw const FormatException('El nombre del paquete no es válido.');
    }
    return AvatarWorkshop(p.join(avatarsPath, pack));
  }

  /// Id libre para un avatar nuevo, a partir del nombre del archivo.
  String suggestAvatarId(String path, {String? pack}) =>
      _workshopFor(pack).uniqueId(AvatarWorkshop.suggestId(path));

  /// ¿Ya existe un avatar con ese id (en la carpeta principal o en [pack])?
  bool avatarIdTaken(String id, {String? pack}) =>
      _workshopFor(pack).isTaken(id);

  /// Recorta/centra la imagen y la guarda como avatar, en la carpeta principal o en el
  /// paquete [pack]. Devuelve el id completo (`Paquete|nombre` si es de un paquete).
  Future<String> importAvatar(String path,
      {String? id,
      String? pack,
      AvatarCrop crop = const AvatarCrop(),
      bool overwrite = false}) async {
    final saved = await _workshopFor(pack)
        .importFile(path, id: id, crop: crop, overwrite: overwrite);
    return (pack == null || pack.isEmpty) ? saved : '$pack$avatarPackSep$saved';
  }

  /// Convierte las imágenes de la carpeta que no cumplan (recorte centrado) y aparta
  /// los originales en la subcarpeta `originales`.
  Future<List<AvatarFixResult>> fixAvatarFolder() async {
    final out = [...await _workshop.fixFolder()];
    // También las subcarpetas (paquetes): cada una con sus propios originales.
    final packs = running ? _avatars.packDirs() : const <Directory>[];
    for (final d in packs) {
      final pack = p.basename(d.path);
      if (!isValidAvatarPack(pack)) continue;
      for (final r in await AvatarWorkshop(d.path).fixFolder()) {
        out.add(AvatarFixResult('$pack/${r.file}', r.ok, r.message,
            id: r.id == null ? null : '$pack$avatarPackSep${r.id}'));
      }
    }
    return out;
  }
}
