import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'package:flutter/services.dart';
import 'package:media_kit/media_kit.dart';
import 'package:shared/audiobook.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'api.dart';
import 'book_cache.dart';

/// Stable across item reordering, separate for each server and profile.
String listeningKey(Api api, String profile, AudioBook b) => bookKey(
    jsonEncode([bookServer(api.host), profile.trim().toLowerCase(), b.id]));

class ListeningState {
  const ListeningState(
      {this.track = '',
      this.position = 0,
      this.duration = 0,
      this.active = false,
      this.playing = false,
      this.ended = false,
      this.local = false,
      this.revision = 0,
      this.speed = 1.0,
      this.sleep = 0,
      this.error});
  final String track;
  final int position, duration, revision;

  /// Velocidad de reproducción (1.0 = normal).
  final double speed;

  /// Temporizador de sueño: ms que faltan (>0), -1 = hasta el final del capítulo, 0 = apagado.
  final int sleep;
  final bool active, playing, ended, local;
  final String? error;
  factory ListeningState.from(Map m) => ListeningState(
      track: m['track'] ?? '',
      position: m['position'] ?? 0,
      duration: m['duration'] ?? 0,
      active: m['active'] == true,
      playing: m['playing'] == true,
      ended: m['ended'] == true,
      local: m['local'] == true,
      revision: (m['revision'] as num?)?.toInt() ?? 0,
      speed: (m['speed'] as num?)?.toDouble() ?? 1.0,
      sleep: (m['sleep'] as num?)?.toInt() ?? 0,
      error: m['error']);
}

class BookPlayback {
  static const channel = MethodChannel('lumen/book_audio');
  static Player? _player;
  static Map<String, dynamic>? _queue;
  static Timer? _clock;
  static StreamSubscription<bool>? _completion;
  static bool _ready = false;
  static double _rate = 1.0;
  static DateTime? _sleepAt;
  static int? _sleepChapter;
  static Timer? _sleepTimer;
  static StreamSubscription<Playlist>? _indexSub;

  /// Velocidad elegida por la persona (se recuerda entre libros y sesiones).
  static Future<double> savedSpeed() async =>
      (await SharedPreferences.getInstance()).getDouble('book.speed') ?? 1.0;

  static Future<void> setSpeed(String key, double speed) async {
    await (await SharedPreferences.getInstance())
        .setDouble('book.speed', speed);
    await command(key, 'speed', (speed * 100).round());
  }

  static int _sleepLeft() {
    if (_sleepChapter != null) return -1;
    final at = _sleepAt;
    return at == null
        ? 0
        : at.difference(DateTime.now()).inMilliseconds.clamp(1, 1 << 40);
  }

  static void _clearSleep() {
    _sleepTimer?.cancel();
    _sleepTimer = null;
    _sleepAt = null;
    _sleepChapter = null;
  }

  static Future<Map> _saved(String key) async {
    final prefs = await SharedPreferences.getInstance();
    return jsonDecode(prefs.getString('book.place.$key') ?? '{}') as Map;
  }

  static Map<String, dynamic> _position() {
    final p = _player!, q = _queue!;
    final ids = q['ids'] as List;
    final i = p.state.playlist.index;
    if (i < 0 || i >= ids.length) return {};
    return {
      'track': ids[i],
      'position': p.state.position.inMilliseconds,
      'duration': p.state.duration.inMilliseconds,
      'ended': p.state.completed && i == ids.length - 1
    };
  }

  static Future<void> _save() async {
    if (!_ready || _player == null || _queue == null) return;
    final key = _queue!['key'], value = jsonEncode(_position());
    await (await SharedPreferences.getInstance())
        .setString('book.place.$key', value);
  }

  static Future<ListeningState> status(String key) async {
    if (Platform.isAndroid)
      return ListeningState.from(
          await channel.invokeMapMethod('status', {'key': key}) ?? {});
    if (_ready && _queue?['key'] == key && _player != null) {
      return ListeningState.from({
        ..._position(),
        'active': true,
        'playing': _player!.state.playing,
        'local': _queue!['local'],
        'revision': _queue!['revision'],
        'speed': _rate,
        'sleep': _sleepLeft()
      });
    }
    return ListeningState.from(await _saved(key));
  }

  static Future<void> open(Api api, AudioBook book, String key, BookCopy? copy,
      {int index = -1}) async {
    final local =
        copy != null && book.tracks.every((t) => copy.asset(t.id).existsSync());
    final coverId = book.poster ?? book.backdrop;
    final coverFile = coverId == null ? null : copy?.asset(coverId);
    final args = <String, dynamic>{
      'key': key,
      'title': book.title,
      'author': book.author,
      'local': local,
      'revision': book.revision,
      'speed': await savedSpeed(),
      'index': index,
      'detail': jsonEncode({'key': key, 'book': book.toJson()}),
      'ids': [for (final t in book.tracks) t.id],
      'titles': [for (final t in book.tracks) t.title],
      'urls': [
        for (final t in book.tracks)
          local ? copy.asset(t.id).uri.toString() : api.bookTrackUrl(book, t)
      ],
      'headers': api.authHeaders,
      'cover': coverFile != null && coverFile.existsSync()
          ? coverFile.uri.toString()
          : coverId == null
              ? ''
              : api.bookArtUrl(
                  book, book.poster != null ? 'poster' : 'backdrop')
    };
    if (Platform.isAndroid) {
      await channel.invokeMethod('open', args);
      return;
    }
    await stop();
    final mark = await _saved(key);
    var ms = 0;
    if (index < 0) {
      index = book.tracks.indexWhere((t) => t.id == mark['track']);
      if (index >= 0 && mark['ended'] != true) {
        ms = mark['position'] ?? 0;
      } else {
        index = 0;
      }
    }
    final p = Player();
    _player = p;
    _queue = args;
    _rate = (args['speed'] as double).clamp(0.5, 3.0);
    try {
      await p.setRate(_rate);
      await p.open(
          Playlist([
            for (final u in args['urls'] as List<String>)
              Media(u, httpHeaders: local ? null : api.authHeaders)
          ], index: index),
          play: false);
      if (ms > 0) await p.seek(Duration(milliseconds: ms));
      await p.play();
      _ready = true;
      _clock = Timer.periodic(const Duration(seconds: 4), (_) => _save());
      _completion = p.stream.completed.listen((_) => _save());
      _indexSub = p.stream.playlist.listen((pl) {
        // Cambio de capítulo sin que la persona lo pidiera: "hasta el final del capítulo".
        if (_sleepChapter != null && pl.index != _sleepChapter) {
          _sleepChapter = null;
          p.pause();
        }
      });
    } catch (_) {
      await stop();
      rethrow;
    }
  }

  static Future<void> command(String key, String action,
      [int value = 0]) async {
    if (Platform.isAndroid) {
      await channel.invokeMethod(
          'command', {'key': key, 'action': action, 'value': value});
      return;
    }
    final p = _player;
    if (p == null || _queue?['key'] != key) return;
    switch (action) {
      case 'play':
        await p.play();
      case 'pause':
        await p.pause();
      case 'seek':
        await p.seek(Duration(milliseconds: value));
      case 'jump':
        _sleepChapter = null;
        await p.jump(value);
        await p.play();
      case 'previous':
        _sleepChapter = null;
        if (p.state.playlist.index > 0) {
          await p.previous();
        } else {
          await p.seek(Duration.zero);
        }
      case 'next':
        _sleepChapter = null;
        if (p.state.playlist.index < p.state.playlist.medias.length - 1) {
          await p.next();
        }
      case 'relative':
        {
          final max = p.state.duration.inMilliseconds;
          var to = p.state.position.inMilliseconds + value;
          if (to < 0) to = 0;
          if (max > 0 && to > max) to = max;
          await p.seek(Duration(milliseconds: to));
        }
      case 'speed':
        _rate = (value / 100).clamp(0.5, 3.0);
        await p.setRate(_rate);
      case 'sleep':
        _clearSleep();
        if (value > 0) {
          final d = Duration(minutes: value);
          _sleepAt = DateTime.now().add(d);
          _sleepTimer = Timer(d, () {
            _clearSleep();
            _player?.pause();
          });
        } else if (value < 0) {
          _sleepChapter = p.state.playlist.index;
        }
      case 'stop':
        await stop();
        return;
    }
    await _save();
  }

  static Future<void> stop([String? key]) async {
    if (Platform.isAndroid) {
      await channel.invokeMethod('command', {'key': key, 'action': 'stop'});
      return;
    }
    if (key != null && _queue?['key'] != key) return;
    await _save();
    _ready = false;
    _clearSleep();
    _clock?.cancel();
    await _completion?.cancel();
    await _indexSub?.cancel();
    _indexSub = null;
    final p = _player;
    _player = null;
    _queue = null;
    await p?.dispose();
  }
}
