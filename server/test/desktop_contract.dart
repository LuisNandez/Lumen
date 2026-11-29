// Uses the same controller as the Windows window. LUMEN_SERVER_BIN selects the
// binary and LUMEN_DISCOVERY_PORT=0 isolates this test from a running server.
import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:path/path.dart' as p;
import 'package:server_core/server_core.dart';

void check(bool ok, String message) {
  if (!ok) throw StateError(message);
}

Future<void> main() async {
  final fixture = await Directory.systemTemp.createTemp('lumen-admin-');
  final videos = Directory(p.join(fixture.path, 'videos'))..createSync();
  final data = Directory(p.join(fixture.path, 'data'))..createSync();
  final clip = File(p.join(videos.path, 'Prueba.mp4'));
  final gen = await Process.run('ffmpeg', [
    '-v',
    'error',
    '-f',
    'lavfi',
    '-i',
    'color=blue:size=160x90:rate=24',
    '-t',
    '1',
    '-c:v',
    'libx264',
    clip.path
  ]);
  check(gen.exitCode == 0, 'FFmpeg');
  final portReservation =
      await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
  final port = portReservation.port;
  await portReservation.close();
  final server = MediaServer(ServerConfig(
      root: videos.path, dataDir: data.path, port: port, openAccess: false));
  final http = HttpClient();
  Future<dynamic> pair(String pin) async {
    final req = await http.post('127.0.0.1', port, '/api/pair');
    req.headers.contentType = ContentType.json;
    req.write(jsonEncode({'pin': pin, 'device': 'Televisor'}));
    final res = await req.close();
    final text = await utf8.decoder.bind(res).join();
    return res.statusCode == 200 ? jsonDecode(text)['token'] : res.statusCode;
  }

  try {
    await server.start();
    check(server.running && server.libraryEntries.single.title == 'Prueba',
        'Inicio y catálogo de escritorio');
    check(await pair('731904') == 403, 'Acceso por PIN');
    final token = await pair(server.pin) as String;
    await server.changes
        .firstWhere((_) => server.pairedDevices.containsKey(token))
        .timeout(const Duration(seconds: 8));
    server.renameDevice(token, 'Sala');
    await server.changes
        .firstWhere((_) => server.pairedList.single.alias == 'Sala')
        .timeout(const Duration(seconds: 8));
    final id = server.libraryEntries.single.id;
    await server
        .updateEntryInfo(id, {'title': 'Ficha modificada', 'year': 2026});
    check(server.entryProfile(id)['title'] == 'Ficha modificada',
        'Edición de ficha');
    final thumb = await server.thumbnailFile(id);
    check(thumb != null && thumb.existsSync(), 'Miniatura de la ventana');
    await server.setBackdropFromFile(id, thumb!.path);
    check(server.backdropFile(id)!.existsSync(), 'Fondo de la ficha');
    final track = File(p.join(fixture.path, 'pista.mp3'))
      ..writeAsBytesSync([1, 2, 3]);
    await server.audioBooks.save(
        title: 'Libro',
        author: 'Autora',
        narrator: 'Voz',
        description: '',
        tracks: [(title: 'Capítulo', path: track.path)]);
    final list = await http.get('127.0.0.1', port, '/api/audiobooks');
    list.headers.set('authorization', 'Bearer $token');
    final books =
        jsonDecode(await utf8.decoder.bind(await list.close()).join());
    check(books['items'][0]['title'] == 'Libro',
        'Audiolibro publicado desde la ventana');
    server.revoke(token);
    await server.changes
        .firstWhere((_) => server.pairedDevices.isEmpty)
        .timeout(const Duration(seconds: 8));
    await server.stop();
    await server.start();
    check(server.libraryEntries.single.title == 'Ficha modificada',
        'Reinicio del administrador');
    print(
        'OK · administrador de Windows, PIN, dispositivos, edición, carátulas y audiolibros');
  } finally {
    http.close(force: true);
    await server.stop();
    await fixture.delete(recursive: true);
  }
}
