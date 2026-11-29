// Run from the repository root with the client's existing package configuration.
// The temporary library is removed after the Rust process has stopped.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:crypto/crypto.dart';
import 'package:dio/dio.dart';
import 'package:path/path.dart' as p;
import '../../client/lib/api.dart';

void check(bool result, String message) {
  if (!result) throw StateError(message);
}

String key(String path) =>
    sha1.convert(utf8.encode(path)).toString().substring(0, 12);

class Instance {
  Instance(this.process, this.host, this.discoveryPort);
  final int discoveryPort;
  final Process process;
  final String host;
  static Future<Instance> start(
      String binary, Directory media, Directory data) async {
    final reserve =
        await RawDatagramSocket.bind(InternetAddress.loopbackIPv4, 0);
    final discoveryPort = reserve.port;
    reserve.close();
    final server = await Process.start(binary, [
      media.path,
      '0'
    ], environment: {
      'LUMEN_DATA': data.path,
      'LUMEN_DISCOVERY_PORT': discoveryPort.toString(),
      'LUMEN_MANAGED': '1',
      'LUMEN_OPEN': '1',
      'TMDB_KEY': ''
    });
    final ready = Completer<int>();
    server.stderr.transform(utf8.decoder).listen(stderr.write);
    server.stdout
        .transform(utf8.decoder)
        .transform(const LineSplitter())
        .listen((line) {
      if (line.startsWith('{')) {
        final event = jsonDecode(line);
        if (event['event'] == 'ready') ready.complete(event['value']);
      }
    }, onDone: () {
      if (!ready.isCompleted)
        ready.completeError(StateError('El servidor no inició'));
    });
    try {
      return Instance(
          server,
          'http://127.0.0.1:${await ready.future.timeout(const Duration(seconds: 30))}',
          discoveryPort);
    } catch (_) {
      server.kill();
      await server.exitCode;
      rethrow;
    }
  }

  Future<void> stop() async {
    process.stdin.writeln('{"op":"stop"}');
    await process.stdin.close();
    check(await process.exitCode == 0, 'Salida del servidor');
  }
}

Future<Map> wsMessage(StreamIterator<dynamic> messages, String type) async {
  while (await messages.moveNext().timeout(const Duration(seconds: 5))) {
    final msg = jsonDecode(messages.current as String) as Map;
    if (msg['type'] == type) return msg;
  }
  throw StateError('Falta evento $type');
}

Future<void> main(List<String> args) async {
  final binary = File(args.first).absolute.path;
  final temp = await Directory.systemTemp.createTemp('lumen-contract-');
  Instance? server;
  try {
    final root = Directory(p.join(temp.path, 'videos'))..createSync();
    final data = Directory(p.join(temp.path, 'data'))..createSync();
    final film = File(p.join(root.path, 'Película.mp4'));
    final gen = await Process.run('ffmpeg', [
      '-y',
      '-v',
      'error',
      '-f',
      'lavfi',
      '-i',
      'color=red:size=160x90:rate=24',
      '-f',
      'lavfi',
      '-i',
      'sine=frequency=440',
      '-t',
      '7',
      '-c:v',
      'libx264',
      '-c:a',
      'aac',
      film.path
    ]);
    check(gen.exitCode == 0, 'FFmpeg: ${gen.stderr}');
    final season = Directory(p.join(root.path, 'Serie (2020)', 'Temporada 1'))
      ..createSync(recursive: true);
    final ep1 = film.copySync(p.join(season.path, 'S01E01 - Primero.mp4'));
    final ep2 = film.copySync(p.join(season.path, 'S01E02 - Segundo.mp4'));
    File(p.join(root.path, 'Película.es.srt')).writeAsBytesSync(
        latin1.encode('1\n00:00:00,000 --> 00:00:01,000\nCanción\n'));
    void doc(String name, Object value) => File(p.join(data.path, '$name.json'))
        .writeAsStringSync(jsonEncode(value));
    const token = 'token-de-una-instalacion-anterior';
    final id = key(film.path);
    doc('tokens', {token: 'Teléfono'});
    doc('progress', {
      key(token): {id: 1250}
    });
    final bookId = 'a' * 32, track = '${'b' * 32}.mp3';
    final books = Directory(p.join(data.path, 'audiobooks', bookId))
      ..createSync(recursive: true);
    File(p.join(books.path, track)).writeAsBytesSync([1, 2, 3, 4]);
    File(p.join(books.path, 'book.json')).writeAsStringSync(jsonEncode({
      'id': bookId,
      'title': 'Libro',
      'tracks': [
        {'id': track, 'title': 'Pista'}
      ]
    }));
    final pack = Directory(p.join(data.path, 'avatars', 'Mi paquete'))
      ..createSync(recursive: true);
    File(p.join(pack.path, 'luna.jpg')).writeAsBytesSync([255, 216, 255, 224]);
    File? apk;
    if (args.length > 1) {
      final folder = Directory(p.join(data.path, 'updates'))..createSync();
      apk = File(args[1]).copySync(p.join(folder.path, 'Lumen.apk'));
      apk.setLastModifiedSync(
          DateTime.now().subtract(const Duration(minutes: 1)));
    }
    server = await Instance.start(binary, root, data);
    final host = server.host;
    final info = await Api.info(host);
    check(info.port == Uri.parse(host).port && info.open,
        'Información del servidor');
    final udp = await RawDatagramSocket.bind(InternetAddress.loopbackIPv4, 0);
    try {
      udp.send(utf8.encode('MISTREAMING_DISCOVER_V1'),
          InternetAddress.loopbackIPv4, server.discoveryPort);
      final reply = await udp
          .where((e) => e == RawSocketEvent.read)
          .map((_) => udp.receive())
          .where((d) => d != null)
          .first
          .timeout(const Duration(seconds: 3));
      check(jsonDecode(utf8.decode(reply!.data))['port'] == info.port,
          'Descubrimiento UDP');
    } finally {
      udp.close();
    }
    final api = Api(host, token);
    check((await api.library()).length == 3, 'Biblioteca');
    check((await api.detail(id)).audio.isNotEmpty, 'Metadatos de audio');
    check((await api.subtitleText(id, 'x0.srt'))!.contains('Canción'),
        'Subtítulo Latin-1');
    check((await api.imageBytes(id, 'thumbnail'))!.isNotEmpty, 'Miniatura');
    final show = (await api.shows()).single;
    check(show.id == key('show:serie_2020'), 'ID de serie');
    check((await api.show(show.id)).episodes.length == 2, 'Episodios');
    check((await api.segments(key(ep1.path))).next?.id == key(ep2.path),
        'Capítulo siguiente');
    final profile = await api.createProfile('Lucía',
        avatar: 'Mi paquete|luna', pin: '1234', importProgress: true);
    check(profile.hasPin && (await api.profiles()).current == 'Lucía',
        'Perfil activo');
    check((await api.progressOf(id))?.positionMs == 1250,
        'Progreso anterior importado');
    check(await api.saveProgress(id, 2200, ts: 9), 'Guardar progreso');
    final stale = await api.putProgressDetailed(id, 900, ts: 8);
    check(stale.save == ProgressSave.stale && stale.staleTs == 9,
        'Progreso fuera de orden');
    final otherToken = await Api.pair(host, '731904', 'Televisión');
    final other = Api(host, otherToken);
    check((await other.progressOf(id))?.positionMs == 0,
        'Aislamiento entre perfiles');
    try {
      await other.selectProfile('Lucía', pin: '1111');
      throw StateError('Se aceptó un PIN incorrecto');
    } on DioException catch (e) {
      check(e.response?.statusCode == 403, 'PIN incorrecto');
    }
    await other.selectProfile('Lucía', pin: '1234');
    check((await other.progressOf(id))?.positionMs == 2200,
        'Progreso en el segundo dispositivo');
    final range = await api.streamVideo(id, from: 125);
    check(range.statusCode == 206, 'HTTP Range');
    final downloaded = await range.data!.stream.expand((v) => v).toList();
    check(
        sha256.convert(downloaded) ==
            sha256.convert(film.readAsBytesSync().sublist(125)),
        'Descarga reanudada byte a byte');
    final book = (await api.audioBooks()).single;
    final audio = await api.bookBytes(
        api.bookTrackUrl(book, book.tracks.single), 2, CancelToken());
    check(
        audio.statusCode == 206 &&
            (await audio.data!.stream.expand((v) => v).toList()).join(',') ==
                '3,4',
        'Audiolibro con Range');
    final dio = Dio(BaseOptions(validateStatus: (_) => true));
    check((await dio.get('$host/api/library?token=$token')).statusCode == 401,
        'Protección de la biblioteca');
    check(
        (await dio.get(api.streamUrl(id),
                    options: Options(headers: {
                      ...api.authHeaders,
                      'Range': 'bytes=999999999999-'
                    })))
                .statusCode ==
            416,
        'Rango inválido');
    final hls = api.hlsUrl(id, 480, 0);
    final playlist = (await dio.get<String>(hls)).data!;
    final segments = const LineSplitter()
        .convert(playlist)
        .where((l) => l.startsWith('seg_'))
        .toList();
    check(segments.length == 2, 'Lista HLS VOD');
    final segment = await dio.get<List<int>>(
        Uri.parse(hls).resolve(segments.last).toString(),
        options: Options(responseType: ResponseType.bytes));
    check(segment.statusCode == 200 && segment.data!.first == 0x47,
        'Segmento HLS de video real');
    await api.saveProfile(id,
        {'title': 'Mi película', 'genres': 'Drama, Acción', 'rating': '8,5'});
    check((await api.detail(id)).item.title == 'Mi película', 'Ficha editable');
    await api.news();
    await api.markNewsRead();
    await api.avatars();
    await api.requestsData();
    await api.updateInfo();
    if (apk != null) {
      final update = await api.updateInfo();
      check(
          update.available &&
              update.size == apk.lengthSync() &&
              update.packageName.isNotEmpty &&
              update.versionCode > 0,
          'Manifiesto del APK');
      final dest = File(p.join(temp.path, 'update.part'));
      final first = await apk.openRead(0, 65536).expand((b) => b).toList();
      await dest.writeAsBytes(first);
      await api.downloadApk(dest.path, update.size,
          onProgress: (_) {}, cancelled: () => false);
      final digest = (await sha256.bind(dest.openRead()).first).toString();
      check(
          digest == update.sha256 &&
              digest == (await sha256.bind(apk.openRead()).first).toString(),
          'Integridad de la actualización APK');
    }
    final ws = await WebSocket.connect(host.replaceFirst('http', 'ws') +
        '/ws?token=' +
        Uri.encodeQueryComponent(token));
    final ws2 = await WebSocket.connect(host.replaceFirst('http', 'ws') +
        '/ws?token=' +
        Uri.encodeQueryComponent(otherToken));
    final a = StreamIterator<dynamic>(ws), b = StreamIterator<dynamic>(ws2);
    try {
      final me = (await wsMessage(a, 'welcome'))['id'];
      final peer = (await wsMessage(b, 'welcome'))['id'];
      ws.add(jsonEncode({'type': 'hello', 'name': 'Teléfono'}));
      ws2.add(jsonEncode({'type': 'hello', 'name': 'Televisión'}));
      ws.add(jsonEncode({'type': 'command', 'to': peer, 'action': 'pause'}));
      check((await wsMessage(b, 'command'))['from'] == me, 'Control remoto');
      ws.add(jsonEncode({
        'type': 'party_create',
        'videoId': id,
        'title': 'Sesión',
        'lobby': true
      }));
      final room = (await wsMessage(a, 'party_state'))['room'];
      ws2.add(jsonEncode({'type': 'party_join', 'room': room}));
      check((await wsMessage(b, 'party_state'))['members'].length == 2,
          'Sala compartida');
      ws.add(jsonEncode({'type': 'voice_join', 'room': room}));
      await wsMessage(a, 'voice_peers');
      ws2.add(jsonEncode({'type': 'voice_join', 'room': room}));
      check((await wsMessage(b, 'voice_peers'))['peers'].contains(me),
          'Chat de voz');
      ws2.add(jsonEncode({
        'type': 'voice_signal',
        'room': room,
        'to': me,
        'data': {'sdp': 'test'}
      }));
      check((await wsMessage(a, 'voice_signal'))['from'] == peer,
          'Señalización WebRTC');
    } finally {
      await ws.close();
      await ws2.close();
      await a.cancel();
      await b.cancel();
    }
    await server.stop();
    server = null;
    server = await Instance.start(binary, root, data);
    final restored = Api(server.host, token);
    check(
        (await restored.profiles()).current == 'Lucía' &&
            (await restored.progressOf(id))?.positionMs == 2200,
        'Persistencia tras reinicio');
    check((await restored.detail(id)).item.title == 'Mi película',
        'Ficha tras reinicio');
    print(
        'OK · API Flutter, persistencia, UDP, HTTP Range, HLS, audiolibros, WebSocket y salas');
  } finally {
    await server?.stop();
    await temp.delete(recursive: true);
  }
}
