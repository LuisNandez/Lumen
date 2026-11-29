import 'dart:async';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:launch_at_startup/launch_at_startup.dart';
import 'package:local_notifier/local_notifier.dart';
import 'package:path/path.dart' as p;
import 'package:server_core/server_core.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:tray_manager/tray_manager.dart';
import 'package:window_manager/window_manager.dart';

import 'avatar_editor.dart';
import 'library_page.dart';
import 'theme.dart';
import 'widgets.dart';

/// Últimas líneas de registro (todo lo que el servidor imprime con print).
final appLog = ValueNotifier<List<String>>(const []);

void _log(String line) {
  final t = DateTime.now().toIso8601String().substring(11, 19);
  final next = [...appLog.value, '$t $line'];
  appLog.value = next.length > 300 ? next.sublist(next.length - 300) : next;
}

void main(List<String> args) {
  runZonedGuarded(
    () => _main(args),
    (e, s) => _log('ERROR: $e'),
    zoneSpecification: ZoneSpecification(print: (self, parent, zone, line) {
      parent.print(zone, line);
      _log(line);
    }),
  );
}

Future<void> _main(List<String> args) async {
  WidgetsFlutterBinding.ensureInitialized();
  await windowManager.ensureInitialized();
  // Notificaciones de Windows. "requireCreate" crea un acceso directo en el menú Inicio,
  // que Windows necesita para mostrar avisos de una app que no está empaquetada (MSIX).
  await localNotifier.setup(
      appName: 'Mi Streaming Server',
      shortcutPolicy: ShortcutPolicy.requireCreate);
  // Al iniciar con Windows se pasa --minimized para arrancar directamente en la bandeja.
  launchAtStartup.setup(
      appName: 'Mi Streaming Server',
      appPath: Platform.resolvedExecutable,
      args: ['--minimized']);
  final prefs = await SharedPreferences.getInstance();
  final minimized = args.contains('--minimized');
  await windowManager.waitUntilReadyToShow(
    const WindowOptions(
        size: Size(1280, 780),
        minimumSize: Size(560, 560),
        center: true,
        title: 'Mi Streaming Server'),
    () async {
      if (minimized) {
        await windowManager.hide();
      } else {
        await windowManager.show();
        await windowManager.focus();
      }
    },
  );
  await windowManager.setPreventClose(true); // cerrar = minimizar a la bandeja
  runApp(MaterialApp(
    title: 'Mi Streaming Server',
    debugShowCheckedModeBanner: false,
    theme: buildTheme(),
    home: HomePage(prefs: prefs),
  ));
}

class HomePage extends StatefulWidget {
  const HomePage({super.key, required this.prefs});
  final SharedPreferences prefs;
  @override
  State<HomePage> createState() => _HomePageState();
}

class _HomePageState extends State<HomePage> with TrayListener, WindowListener {
  MediaServer? _server;
  String _root = '';
  int _port = 8080;
  String _tmdbKey = '';
  bool _autostart = false, _busy = false;
  String? _error;
  int _page =
      0; // 0 biblioteca, 1 peticiones, 2 dispositivos, 3 perfiles, 4 ajustes, 5 registro
  String? _selectedId; // película o serie abierta en el editor de carátulas
  List<String> _addresses = [];
  bool _openAccess = true; // conexión automática (sin PIN)
  final _importing =
      <String>{}; // peticiones que se están copiando a la biblioteca
  StreamSubscription<NewRequestEvent>? _arrivalsSub;
  final _toasts =
      <LocalNotification>{}; // se guardan mientras estén en pantalla

  @override
  void initState() {
    super.initState();
    windowManager.addListener(this);
    trayManager.addListener(this);
    _root = widget.prefs.getString('root') ?? '';
    _port = widget.prefs.getInt('port') ?? 8080;
    _tmdbKey = widget.prefs.getString('tmdbKey') ?? '';
    _openAccess = widget.prefs.getBool('openAccess') ?? true;
    _initTray();
    launchAtStartup.isEnabled().then((v) {
      if (mounted) setState(() => _autostart = v);
    });
    if (_root.isNotEmpty) _start();
  }

  @override
  void dispose() {
    windowManager.removeListener(this);
    trayManager.removeListener(this);
    _arrivalsSub?.cancel();
    _server?.stop();
    super.dispose();
  }

  // ---------- bandeja y ventana ----------
  Future<void> _initTray() async {
    await trayManager.setIcon('assets/tray.ico');
    await trayManager.setToolTip('Mi Streaming Server');
    await trayManager.setContextMenu(Menu(items: [
      MenuItem(key: 'show', label: 'Abrir'),
      MenuItem.separator(),
      MenuItem(key: 'exit', label: 'Salir'),
    ]));
  }

  @override
  void onTrayIconMouseDown() => _show();
  @override
  void onTrayIconRightMouseDown() => trayManager.popUpContextMenu();
  @override
  void onTrayMenuItemClick(MenuItem item) {
    if (item.key == 'show') _show();
    if (item.key == 'exit') _exit();
  }

  @override
  void onWindowClose() => windowManager.hide();

  Future<void> _show() async {
    await windowManager.show();
    await windowManager.focus();
  }

  Future<void> _exit() async {
    await _server?.stop();
    await trayManager.destroy();
    await windowManager.setPreventClose(false);
    await windowManager.destroy();
  }

  // ---------- servidor ----------
  Future<void> _start() async {
    setState(() {
      _busy = true;
      _error = null;
    });
    final data = p.join(
        Platform.environment['APPDATA'] ?? Directory.current.path,
        'MiStreaming');
    final server = MediaServer(ServerConfig(
        root: _root,
        port: _port,
        dataDir: data,
        tmdbKey: _tmdbKey,
        openAccess: _openAccess));
    try {
      await server.start();
      _server = server;
      _arrivalsSub?.cancel();
      _arrivalsSub = server.requestArrivals.listen(_notifyRequest);
      _addresses = await MediaServer.localAddresses(_port);
    } catch (e) {
      _error = e is StateError ? e.message : 'No se pudo iniciar: $e';
    }
    if (mounted) setState(() => _busy = false);
  }

  Future<void> _stop() async {
    await _arrivalsSub?.cancel();
    _arrivalsSub = null;
    await _server?.stop();
    if (mounted) setState(() => _addresses = []);
  }

  Future<void> _restartIfRunning() async {
    if (_server?.running ?? false) {
      await _stop();
      await _start();
    }
  }

  Future<void> _pickFolder() async {
    final dir = await FilePicker.platform.getDirectoryPath();
    if (dir == null) return;
    await widget.prefs.setString('root', dir);
    setState(() => _root = dir);
    if (_server?.running ?? false) {
      await _restartIfRunning();
    } else {
      await _start();
    }
  }

  Future<void> _setPort(String v) async {
    final port = int.tryParse(v);
    if (port == null || port < 1024 || port > 65535) return;
    await widget.prefs.setInt('port', port);
    setState(() => _port = port);
    await _restartIfRunning();
  }

  Future<void> _setOpenAccess(bool v) async {
    await widget.prefs.setBool('openAccess', v);
    setState(() => _openAccess = v);
    _server?.setOpenAccess(v); // al instante, sin reiniciar
  }

  Future<void> _setTmdbKey(String v) async {
    await widget.prefs.setString('tmdbKey', v.trim());
    setState(() => _tmdbKey = v.trim());
    await _restartIfRunning();
  }

  Future<void> _toggleAutostart(bool v) async {
    v ? await launchAtStartup.enable() : await launchAtStartup.disable();
    setState(() => _autostart = v);
  }

  /// Crea las reglas de entrada (TCP del API y UDP del descubrimiento); pide permisos de admin.
  Future<void> _openFirewall() async {
    final f = File(p.join(Directory.systemTemp.path, 'mistreaming_fw.cmd'));
    await f.writeAsString('@echo off\r\n'
        'netsh advfirewall firewall delete rule name="Mi Streaming TCP" >nul\r\n'
        'netsh advfirewall firewall delete rule name="Mi Streaming UDP" >nul\r\n'
        'netsh advfirewall firewall add rule name="Mi Streaming TCP" dir=in action=allow protocol=TCP localport=$_port profile=private\r\n'
        'netsh advfirewall firewall add rule name="Mi Streaming UDP" dir=in action=allow protocol=UDP localport=41234 profile=private\r\n');
    await Process.run('powershell', [
      '-NoProfile',
      '-Command',
      "Start-Process -FilePath cmd.exe -ArgumentList '/c \"${f.path}\"' -Verb RunAs",
    ]);
  }

  // ---------- avisos ----------
  /// Notificación de Windows cuando un dispositivo hace una petición nueva.
  /// Funciona con la ventana oculta en la bandeja; al pulsarla se abre la ventana.
  Future<void> _notifyRequest(NewRequestEvent e) async {
    final also = e.alsoBy.isEmpty
        ? ''
        : '\nTambién la habían pedido: ${e.alsoBy.join(', ')}';
    final n = LocalNotification(
        title: 'Nueva petición', body: '${e.device} pidió: ${e.label}$also');
    n.onClick = () {
      _toasts.remove(n);
      if (mounted) setState(() => _page = 1);
      _show();
    };
    n.onClose = (_) => _toasts.remove(n);
    _toasts.add(n);
    try {
      await n.show();
    } catch (err) {
      _toasts.remove(n);
      print('[aviso] no se pudo mostrar la notificación: $err');
    }
  }

  // ---------- dispositivos ----------
  Future<void> _renameDevice(PairedDevice d) async {
    final name = await showDialog<String>(
        context: context, builder: (_) => _RenameDialog(device: d));
    if (name != null) _server?.renameDevice(d.token, name);
  }

  Widget _devicesPage(MediaServer? s) {
    final list = s != null && s.running ? s.pairedList : const <PairedDevice>[];
    final online = list.where((d) => d.connected).length;
    return PageFrame(
      title: 'Dispositivos',
      subtitle: list.isEmpty ? null : '$online de ${list.length} conectados',
      actions: const [
        Pill('Conectado', color: Pal.ok, dot: true),
        Pill('Vinculado, desconectado', color: Pal.warn, dot: true),
      ],
      child: list.isEmpty
          ? const EmptyState(
              icon: Icons.devices_other_rounded,
              title: 'Ningún dispositivo emparejado',
              message:
                  'Abre la app de Lumen en el móvil: se conecta sola (o con el PIN, si desactivaste la conexión automática).')
          : GridView.builder(
              padding: const EdgeInsets.only(bottom: 24),
              gridDelegate: cardGrid(maxExtent: 520, extent: 128),
              itemCount: list.length,
              itemBuilder: (_, i) => _deviceCard(s!, list[i]),
            ),
    );
  }

  Widget _deviceCard(MediaServer s, PairedDevice d) {
    final outdated = d.versionCode != null &&
        s.updateCode != null &&
        d.versionCode! < s.updateCode!;
    final ver = d.version == null
        ? 'Versión sin informar (cliente antiguo)'
        : 'v${d.version}${d.versionCode != null ? ' (${d.versionCode})' : ''}';
    final seen =
        d.connected ? 'Conectado ahora mismo' : 'Visto ${_fmtSeen(d.lastSeen)}';
    final status = d.connected ? Pal.ok : Pal.warn;
    return Card(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(14, 12, 6, 12),
        child: Row(children: [
          Tooltip(
            message: d.connected ? 'Conectado' : 'Vinculado pero desconectado',
            child: Stack(clipBehavior: Clip.none, children: [
              Container(
                width: 46,
                height: 46,
                decoration: BoxDecoration(
                    color: status.withValues(alpha: 0.12),
                    borderRadius: BorderRadius.circular(14)),
                child: Icon(Icons.smartphone_rounded, color: status, size: 24),
              ),
              Positioned(
                right: -3,
                bottom: -3,
                child: Container(
                  padding: const EdgeInsets.all(2.5),
                  decoration: const BoxDecoration(
                      color: Pal.surface, shape: BoxShape.circle),
                  child: StatusDot(color: status, size: 9, glow: d.connected),
                ),
              ),
            ]),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Column(
                mainAxisAlignment: MainAxisAlignment.center,
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Row(children: [
                    Flexible(
                      child: Text(d.label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: Theme.of(context).textTheme.titleMedium),
                    ),
                    const SizedBox(width: 8),
                    Text('…${d.token.substring(d.token.length - 4)}',
                        style: const TextStyle(color: Pal.faint, fontSize: 11)),
                  ]),
                  if (d.alias != null)
                    Text('Original: ${d.deviceName}',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(color: Pal.dim, fontSize: 12)),
                  const SizedBox(height: 6),
                  _InfoLine(
                      icon: Icons.system_update_alt,
                      text: ver,
                      extra: outdated ? 'Nueva: ${s.updateVersion}' : null,
                      color: d.version == null ? Pal.faint : Pal.dim),
                  const SizedBox(height: 2),
                  _InfoLine(
                      icon: Icons.schedule,
                      text: seen,
                      color: d.connected ? Pal.ok : Pal.dim),
                ]),
          ),
          Column(mainAxisSize: MainAxisSize.min, children: [
            IconButton(
                visualDensity: VisualDensity.compact,
                icon: const Icon(Icons.edit_outlined, size: 20),
                tooltip: 'Cambiar nombre',
                onPressed: () => _renameDevice(d)),
            IconButton(
                visualDensity: VisualDensity.compact,
                icon: const Icon(Icons.delete_outline, size: 20),
                tooltip: 'Revocar',
                onPressed: () => s.revoke(d.token)),
          ]),
        ]),
      ),
    );
  }

  // ---------- perfiles de usuario ----------
  /// Abre la carpeta de avatares en el Explorador (la crea si aún no existe).
  Future<void> _openAvatarsFolder(MediaServer s) async {
    try {
      final dir = Directory(s.avatarsPath)..createSync(recursive: true);
      await Process.start('explorer', [dir.path]);
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(content: Text('No se pudo abrir la carpeta: $e')));
      }
    }
  }

  /// Abre la carpeta de actualizaciones (donde se deja el .apk del cliente Android).
  Future<void> _openUpdatesFolder(MediaServer s) async {
    try {
      final dir = Directory(s.updatesPath)..createSync(recursive: true);
      await Process.start('explorer', [dir.path]);
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
            SnackBar(content: Text('No se pudo abrir la carpeta: $e')));
      }
    }
  }

  /// Elige una imagen cualquiera, la encuadras en el editor y se guarda como avatar.
  Future<void> _addAvatar(MediaServer s) async {
    final pick = await FilePicker.platform.pickFiles(
        dialogTitle: 'Imagen para el avatar',
        type: FileType.custom,
        allowedExtensions: AvatarTool.extensions);
    final path = pick?.files.single.path;
    if (path == null || !mounted) return;
    final id = await showAvatarEditor(context, s, path);
    if (id == null || !mounted) return;
    setState(() {});
    final i = id.indexOf(avatarPackSep);
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(
        content: Text(i < 0
            ? 'Avatar "$id" guardado en la carpeta.'
            : 'Avatar "${id.substring(i + 1)}" guardado en el paquete "${id.substring(0, i)}".')));
  }

  /// Convierte de golpe las imágenes de la carpeta que no cumplen el formato.
  Future<void> _fixAvatars(MediaServer s) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Arreglar la carpeta de avatares'),
        content: const Text(
            'Convierte a JPG de $avatarPixels × $avatarPixels px, con recorte centrado, las imágenes '
            'de la carpeta que no cumplan el formato: PNG, WebP, GIF, BMP, JPG de otro tamaño '
            'o con un nombre no válido, tanto en la carpeta principal como en los paquetes '
            '(subcarpetas).\n\n'
            'Los originales se guardan en una subcarpeta "originales" dentro de cada carpeta.'),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Cancelar')),
          FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Arreglar')),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    final res = await s.fixAvatarFolder();
    if (!mounted) return;
    setState(() {});
    if (res.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('No había nada que arreglar.')));
      return;
    }
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(
            '${res.where((r) => r.ok).length} de ${res.length} convertidas'),
        content: SizedBox(
          width: 420,
          child: SingleChildScrollView(
            child:
                Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              for (final r in res)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 2),
                  child: Text('${r.ok ? '✓' : '✗'} ${r.file}: ${r.message}',
                      style: TextStyle(
                          color: r.ok ? null : Colors.redAccent, fontSize: 13)),
                ),
            ]),
          ),
        ),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(ctx), child: const Text('Cerrar'))
        ],
      ),
    );
  }

  Future<void> _resetPin(MediaServer s, UserProfile u) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Quitar el PIN de "${u.username}"'),
        content: const Text(
            'El perfil quedará sin PIN y cualquiera podrá entrar en él hasta que '
            'su dueño ponga uno nuevo desde la app.'),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('Cancelar')),
          FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Quitar PIN')),
        ],
      ),
    );
    if (ok == true) s.resetProfilePin(u.username);
  }

  Future<void> _deleteProfile(MediaServer s, UserProfile u) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Eliminar el perfil "${u.username}"'),
        content: const Text(
            'Se borran también su progreso, su "Continuar viendo" y sus peticiones '
            '(las que nadie más haya pedido). No se puede deshacer.'),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('Cancelar')),
          FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Eliminar')),
        ],
      ),
    );
    if (ok == true) s.deleteProfile(u.username);
  }

  Widget _avatarHelp() => Card(
        clipBehavior: Clip.antiAlias,
        child: Theme(
          data: Theme.of(context).copyWith(dividerColor: Colors.transparent),
          child: ExpansionTile(
            tilePadding: const EdgeInsets.symmetric(horizontal: 16),
            childrenPadding: const EdgeInsets.fromLTRB(16, 0, 16, 14),
            expandedCrossAxisAlignment: CrossAxisAlignment.start,
            shape: const Border(),
            collapsedShape: const Border(),
            leading: const Icon(Icons.info_outline, size: 20, color: Pal.accent),
            title: const Text('Cómo funcionan los avatares',
                style: TextStyle(fontSize: 14, fontWeight: FontWeight.w600)),
            children: [
              Text(
                  'Archivos .jpg cuadrados de $avatarPixels × $avatarPixels px (máx. '
                  '${avatarMaxBytes ~/ 1024} KB). El nombre del archivo (sin .jpg) es el id del avatar: '
                  'solo letras, números, - y _. Con "Añadir imagen" cualquier foto se recorta y se '
                  'adapta sola; al añadirla eliges el paquete (o creas uno nuevo). Los paquetes son '
                  'subcarpetas de la carpeta de avatares y su nombre es el que verá el cliente. '
                  'Los perfiles se crean desde la app del móvil.',
                  style: const TextStyle(
                      color: Pal.dim, fontSize: 12.5, height: 1.45)),
            ],
          ),
        ),
      );

  Widget _profilesPage(MediaServer? s) {
    final running = s != null && s.running;
    final list = running ? s.profileList : const <UserProfile>[];
    final devices = running ? s.profileDevices : const <String, int>{};
    final problems = running ? s.avatarProblems : const <String, String>{};
    final avatarCount = running ? s.avatarCount : 0;
    return PageFrame(
      title: 'Perfiles',
      subtitle:
          '${list.length} de $maxProfiles perfiles · $avatarCount ${avatarCount == 1 ? 'avatar' : 'avatares'} en la carpeta',
      actions: [
        FilledButton.icon(
            icon: const Icon(Icons.add_photo_alternate_outlined, size: 18),
            label: const Text('Añadir imagen'),
            onPressed: s == null ? null : () => _addAvatar(s)),
        OutlinedButton.icon(
            icon: const Icon(Icons.auto_fix_high, size: 18),
            label: const Text('Arreglar carpeta'),
            onPressed: s == null ? null : () => _fixAvatars(s)),
        OutlinedButton.icon(
            icon: const Icon(Icons.folder_open, size: 18),
            label: const Text('Abrir carpeta'),
            onPressed: s == null ? null : () => _openAvatarsFolder(s)),
      ],
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        _avatarHelp(),
        if (problems.isNotEmpty) ...[
          const SizedBox(height: 10),
          Container(
            width: double.infinity,
            padding: const EdgeInsets.all(12),
            decoration: BoxDecoration(
                color: Pal.warn.withValues(alpha: 0.10),
                borderRadius: BorderRadius.circular(12),
                border: Border.all(color: Pal.warn.withValues(alpha: 0.30))),
            child: Text(
                'Ignorados: ${problems.entries.map((e) => '${e.key} (${e.value})').join(', ')}',
                style: const TextStyle(color: Pal.warn, fontSize: 12.5)),
          ),
        ],
        const SizedBox(height: 14),
        Expanded(
          child: list.isEmpty
              ? const EmptyState(
                  icon: Icons.account_circle_outlined,
                  title: 'Aún no hay perfiles',
                  message:
                      'Se crean desde la app del móvil al emparejarla.')
              : GridView.builder(
                  padding: const EdgeInsets.only(bottom: 24),
                  gridDelegate: cardGrid(maxExtent: 460, extent: 84),
                  itemCount: list.length,
                  itemBuilder: (_, i) {
                    final u = list[i];
                    final file = s!.avatarFileOf(u.avatar);
                    final n = devices[u.key] ?? 0;
                    return Card(
                      clipBehavior: Clip.antiAlias,
                      child: Center(
                        child: ListTile(
                          contentPadding: const EdgeInsets.fromLTRB(14, 0, 8, 0),
                          leading: CircleAvatar(
                            radius: 24,
                            backgroundColor:
                                Pal.accentDeep.withValues(alpha: 0.55),
                            foregroundImage: file == null
                                ? null
                                : ResizeImage(FileImage(file), width: 96),
                            child: Text(u.initial),
                          ),
                          title: Row(children: [
                            Flexible(
                                child: Text(u.username,
                                    maxLines: 1,
                                    overflow: TextOverflow.ellipsis,
                                    style: const TextStyle(
                                        fontWeight: FontWeight.w600))),
                            if (u.hasPin)
                              const Padding(
                                  padding: EdgeInsets.only(left: 6),
                                  child: Icon(Icons.lock_outline,
                                      size: 14, color: Pal.dim)),
                          ]),
                          subtitle: Text(
                              [
                                n == 0
                                    ? 'Sin dispositivos'
                                    : '$n ${n == 1 ? 'dispositivo' : 'dispositivos'}',
                                u.lastSeenMs == 0
                                    ? 'nunca usado'
                                    : 'visto ${_ago(u.lastSeenMs)}',
                              ].join(' · '),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: const TextStyle(
                                  color: Pal.dim, fontSize: 12.5)),
                          trailing:
                              Row(mainAxisSize: MainAxisSize.min, children: [
                            if (u.hasPin)
                              IconButton(
                                  icon: const Icon(Icons.lock_open, size: 20),
                                  tooltip: 'Quitar PIN',
                                  onPressed: () => _resetPin(s, u)),
                            IconButton(
                                icon:
                                    const Icon(Icons.delete_outline, size: 20),
                                tooltip: 'Eliminar perfil',
                                onPressed: () => _deleteProfile(s, u)),
                          ]),
                        ),
                      ),
                    );
                  },
                ),
        ),
      ]),
    );
  }

  // ---------- peticiones ----------
  static const _videoExts = [
    'mkv',
    'mp4',
    'm4v',
    'avi',
    'mov',
    'webm',
    'wmv',
    'flv',
    'ts'
  ];

  String _ago(int ms) {
    final d =
        DateTime.now().difference(DateTime.fromMillisecondsSinceEpoch(ms));
    if (d.inMinutes < 1) return 'ahora';
    if (d.inHours < 1) return 'hace ${d.inMinutes} min';
    if (d.inDays < 1) return 'hace ${d.inHours} h';
    return 'hace ${d.inDays} d';
  }

  String _impKey(MovieRequestInfo r) => '${r.type}:${r.tmdbId}';

  /// Elige el archivo de la película, lo copia (o mueve) a la biblioteca y lo enlaza con TMDB.
  /// Con una serie, en cambio, se eligen varios capítulos (ver [_addEpisodes]).
  Future<void> _addToLibrary(MovieRequestInfo r) async {
    if (r.type == 'tv') return _addEpisodes(r);
    final s = _server;
    if (s == null) return;
    final pick = await FilePicker.platform.pickFiles(
        dialogTitle: 'Archivo de "${r.label}"',
        type: FileType.custom,
        allowedExtensions: _videoExts);
    final path = pick?.files.single.path;
    if (path == null || !mounted) return;
    final move = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Añadir "${r.label}"'),
        content: Text(
            '${p.basename(path)}\n\n¿Copiar el archivo a la biblioteca o moverlo?'),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('Cancelar')),
          TextButton(
              onPressed: () => Navigator.pop(ctx, false),
              child: const Text('Copiar')),
          FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Mover')),
        ],
      ),
    );
    if (move == null || !mounted) return;
    setState(() => _importing.add(_impKey(r)));
    String msg;
    try {
      msg = await s.fulfillRequest(r.tmdbId, path, move: move);
    } catch (e) {
      msg = e is StateError ? e.message : 'No se pudo añadir: $e';
    }
    if (!mounted) return;
    setState(() => _importing.remove(_impKey(r)));
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
  }

  /// Serie pedida: se eligen uno o varios capítulos (los de una temporada, o los que falten),
  /// se confirma a qué temporada y número corresponde cada uno y se guardan en
  /// "<serie>/Temporada NN". Sirve también para añadir temporadas a una serie ya existente.
  Future<void> _addEpisodes(MovieRequestInfo r) async {
    final s = _server;
    if (s == null) return;
    final pick = await FilePicker.platform.pickFiles(
        dialogTitle: 'Capítulos de "${r.label}" (puedes elegir varios)',
        type: FileType.custom,
        allowedExtensions: _videoExts,
        allowMultiple: true);
    final paths = [
      for (final f in pick?.files ?? const <PlatformFile>[])
        if (f.path != null) f.path!
    ];
    if (paths.isEmpty || !mounted) return;
    final plan = await showDialog<_EpisodesChoice>(
      context: context,
      builder: (_) => _EpisodesDialog(label: r.label, paths: paths),
    );
    if (plan == null || !mounted) return;
    setState(() => _importing.add(_impKey(r)));
    String msg;
    try {
      msg = await s.fulfillSeriesRequest(r.tmdbId, plan.episodes,
          move: plan.move);
    } catch (e) {
      msg = e is StateError ? e.message : 'No se pudo añadir: $e';
    }
    if (!mounted) return;
    setState(() => _importing.remove(_impKey(r)));
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg)));
  }

  Future<void> _deleteRequest(MovieRequestInfo r) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Quitar "${r.label}"'),
        content:
            const Text('Se borra la petición para todos los dispositivos.'),
        actions: [
          TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('Cancelar')),
          FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: const Text('Quitar')),
        ],
      ),
    );
    if (ok == true) _server?.deleteRequest(r.tmdbId, r.type);
  }

  Widget _requestsPage(MediaServer? s) {
    final list =
        s != null && s.running ? s.requestList : const <MovieRequestInfo>[];
    final pending = list.where((r) => !r.inLibrary).length;
    const noPoster = ColoredBox(
        color: Pal.raised,
        child: Icon(Icons.movie_outlined, color: Pal.faint));
    return PageFrame(
      title: 'Peticiones',
      subtitle: list.isEmpty
          ? null
          : pending > 0
              ? '$pending ${pending == 1 ? 'pendiente' : 'pendientes'} de ${list.length}'
              : 'Todo está en la biblioteca',
      child: list.isEmpty
          ? const EmptyState(
              icon: Icons.inbox_outlined,
              title: 'Ninguna petición por ahora',
              message:
                  'Cuando alguien pida una película o serie desde la app, aparecerá aquí y te llegará un aviso de Windows.')
          : GridView.builder(
              padding: const EdgeInsets.only(bottom: 24),
              gridDelegate: cardGrid(maxExtent: 540, extent: 136),
              itemCount: list.length,
              itemBuilder: (_, i) {
                final r = list[i];
                final busy = _importing.contains(_impKey(r));
                return Card(
                  child: Padding(
                    padding: const EdgeInsets.all(10),
                    child: Row(children: [
                      ClipRRect(
                        borderRadius: BorderRadius.circular(8),
                        child: SizedBox(
                          width: 72,
                          height: 108,
                          child: r.posterUrl == null
                              ? noPoster
                              : Image.network(r.posterUrl!,
                                  fit: BoxFit.cover,
                                  errorBuilder: (_, __, ___) => noPoster),
                        ),
                      ),
                      const SizedBox(width: 14),
                      Expanded(
                        child: Column(
                            mainAxisAlignment: MainAxisAlignment.center,
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(r.label,
                                  maxLines: 2,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(
                                      fontWeight: FontWeight.w600,
                                      fontSize: 14.5)),
                              const SizedBox(height: 6),
                              Wrap(spacing: 6, runSpacing: 4, children: [
                                if (r.type == 'tv')
                                  const Pill('Serie',
                                      color: Pal.accent, icon: Icons.tv),
                                if (r.inLibrary)
                                  const Pill('En biblioteca',
                                      color: Pal.ok,
                                      icon: Icons.check_circle_outline),
                              ]),
                              const SizedBox(height: 6),
                              Text(
                                  r.inLibrary
                                      ? (r.type == 'tv'
                                          ? 'Puedes añadir más capítulos o temporadas.'
                                          : 'Ya se puede ver en la app.')
                                      : 'Pedida por ${r.by.join(', ')} · ${_ago(r.createdMs)}',
                                  maxLines: 2,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(
                                      fontSize: 12, color: Pal.dim)),
                              if (busy)
                                const Padding(
                                    padding: EdgeInsets.only(top: 6),
                                    child: LinearProgressIndicator(
                                        minHeight: 3)),
                            ]),
                      ),
                      Column(
                          mainAxisAlignment: MainAxisAlignment.center,
                          children: [
                            if (r.type == 'tv')
                              // Una serie se puede ampliar siempre: más capítulos o temporadas.
                              IconButton(
                                  icon: Icon(Icons.playlist_add,
                                      color: r.inLibrary ? Pal.ok : null),
                                  tooltip: r.inLibrary
                                      ? 'Añadir más capítulos o temporadas'
                                      : 'Añadir capítulos a la biblioteca',
                                  onPressed:
                                      busy ? null : () => _addToLibrary(r))
                            else if (r.inLibrary)
                              const Padding(
                                  padding: EdgeInsets.all(8),
                                  child: Icon(Icons.check_circle,
                                      color: Pal.ok))
                            else
                              IconButton(
                                  icon: const Icon(Icons.library_add),
                                  tooltip: 'Añadir a la biblioteca',
                                  onPressed:
                                      busy ? null : () => _addToLibrary(r)),
                            PopupMenuButton<String>(
                              onSelected: (v) {
                                if (v == 'copy') {
                                  Clipboard.setData(
                                      ClipboardData(text: r.label));
                                }
                                if (v == 'tmdb') {
                                  Process.run('cmd', [
                                    '/c',
                                    'start',
                                    '',
                                    'https://www.themoviedb.org/${r.type == 'tv' ? 'tv' : 'movie'}/${r.tmdbId}'
                                  ]);
                                }
                                if (v == 'delete') _deleteRequest(r);
                              },
                              itemBuilder: (_) => const [
                                PopupMenuItem(
                                    value: 'copy',
                                    child: Text('Copiar título')),
                                PopupMenuItem(
                                    value: 'tmdb',
                                    child: Text('Abrir en TMDB')),
                                PopupMenuItem(
                                    value: 'delete',
                                    child: Text('Quitar petición')),
                              ],
                            ),
                          ]),
                    ]),
                  ),
                );
              },
            ),
    );
  }

  // ---------- ajustes ----------
  Widget _settingsPage(MediaServer? s) {
    final running = s != null && s.running;
    final folder = Panel(title: 'Carpeta y puerto', icon: Icons.folder_outlined, children: [
      Container(
        padding: const EdgeInsets.fromLTRB(14, 6, 6, 6),
        decoration: BoxDecoration(
            color: Pal.raised,
            borderRadius: BorderRadius.circular(12),
            border: Border.all(color: Pal.line)),
        child: Row(children: [
          const Icon(Icons.folder, color: Pal.dim, size: 20),
          const SizedBox(width: 10),
          Expanded(
            child: Text(_root.isEmpty ? 'Elige la carpeta de videos' : _root,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(color: _root.isEmpty ? Pal.dim : Pal.text)),
          ),
          TextButton(onPressed: _pickFolder, child: const Text('Cambiar')),
        ]),
      ),
      const SizedBox(height: 14),
      TextFormField(
        initialValue: '$_port',
        keyboardType: TextInputType.number,
        decoration: fieldDeco('Puerto', helper: 'Pulsa Enter para aplicar'),
        onFieldSubmitted: _setPort,
      ),
    ]);
    final tmdb = Panel(title: 'Carátulas y sinopsis (TMDB)', icon: Icons.image_search_outlined, children: [
      TextFormField(
        initialValue: _tmdbKey,
        obscureText: true,
        decoration: fieldDeco('Clave de API de TMDB',
            helper:
                'Gratis en themoviedb.org → Ajustes → API. Pulsa Enter para aplicar. Sin clave puedes poner carátulas desde tu PC o una URL.'),
        onFieldSubmitted: _setTmdbKey,
      ),
      const SizedBox(height: 12),
      Align(
        alignment: Alignment.centerLeft,
        child: running && s.tmdbEnabled
            ? const Pill('TMDB activo', color: Pal.ok, dot: true)
            : const Pill('TMDB desactivado', color: Pal.faint, dot: true),
      ),
    ]);
    final connection = Panel(title: 'Conexión de dispositivos', icon: Icons.wifi_tethering, children: [
      SwitchListTile(
        contentPadding: EdgeInsets.zero,
        title: const Text('Conexión automática (sin PIN)'),
        subtitle: Text(
            _openAccess
                ? 'Los dispositivos con Lumen se conectan solos con un PIN fijo que la app ya trae: no piden PIN, IP ni puerto.'
                : 'Cada dispositivo nuevo debe escribir el PIN para conectarse.',
            style: const TextStyle(color: Pal.dim)),
        value: _openAccess,
        onChanged: _setOpenAccess,
      ),
      if (_openAccess)
        Container(
          margin: const EdgeInsets.only(top: 8),
          padding: const EdgeInsets.all(12),
          decoration: BoxDecoration(
              color: Pal.warn.withValues(alpha: 0.10),
              borderRadius: BorderRadius.circular(12),
              border: Border.all(color: Pal.warn.withValues(alpha: 0.28))),
          child: const Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Icon(Icons.warning_amber_rounded, size: 18, color: Pal.warn),
            SizedBox(width: 10),
            Expanded(
              child: Text(
                  'El PIN fijo va dentro de la app, así que no es un candado real: '
                  'cualquiera que lo saque de ella podría entrar. Úsalo solo en una red de '
                  'confianza (la de tu casa) y no abras el puerto a internet con esto activado.',
                  style: TextStyle(color: Pal.warn, fontSize: 12.5, height: 1.4)),
            ),
          ]),
        )
      else ...[
        const SizedBox(height: 12),
        Container(
          width: double.infinity,
          padding: const EdgeInsets.symmetric(vertical: 18),
          decoration: BoxDecoration(
              color: Pal.raised,
              borderRadius: BorderRadius.circular(14),
              border: Border.all(color: Pal.line)),
          child: Center(
              child: Text(running ? s.pin : '------',
                  style: const TextStyle(
                      fontSize: 38, fontWeight: FontWeight.w800, letterSpacing: 10))),
        ),
        const SizedBox(height: 8),
        const Text('Introdúcelo en la app del móvil. Cambia tras cada emparejamiento.',
            style: TextStyle(color: Pal.dim, fontSize: 12.5)),
      ],
    ]);
    final update = Panel(title: 'Actualización del cliente Android', icon: Icons.system_update_alt, children: [
      Align(
        alignment: Alignment.centerLeft,
        child: running && s.updateVersion != null
            ? Pill('Se ofrece la versión ${s.updateVersion}', color: Pal.ok, icon: Icons.check_circle_outline)
            : const Pill('Sin APK en la carpeta', color: Pal.faint, icon: Icons.inventory_2_outlined),
      ),
      for (final e in (running ? s.updateSkipped : const <String, String>{}).entries)
        Padding(
          padding: const EdgeInsets.only(top: 6),
          child: Text('Ignorado ${e.key}: ${e.value}',
              style: const TextStyle(color: Pal.warn, fontSize: 12.5)),
        ),
      const SizedBox(height: 10),
      const Text(
          'Deja aquí el .apk nuevo (mismo paquete y misma firma, versionCode mayor). '
          'Los móviles lo detectan y se actualizan solos.',
          style: TextStyle(color: Pal.dim, fontSize: 12.5, height: 1.4)),
      const SizedBox(height: 12),
      Align(
        alignment: Alignment.centerLeft,
        child: OutlinedButton.icon(
            onPressed: s == null ? null : () => _openUpdatesFolder(s),
            icon: const Icon(Icons.folder_open, size: 18),
            label: const Text('Abrir carpeta de actualizaciones')),
      ),
    ]);
    final system = Panel(title: 'Sistema', icon: Icons.tune_rounded, children: [
      SwitchListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Iniciar con Windows (en la bandeja)'),
          value: _autostart,
          onChanged: _toggleAutostart),
      const SizedBox(height: 6),
      Align(
        alignment: Alignment.centerLeft,
        child: OutlinedButton.icon(
            onPressed: _openFirewall,
            icon: const Icon(Icons.shield_outlined, size: 18),
            label: const Text('Abrir puertos en el firewall')),
      ),
    ]);

    return PageFrame(
      title: 'Ajustes',
      subtitle: 'Carpeta, conexión y mantenimiento del servidor',
      child: LayoutBuilder(builder: (context, c) {
        final two = c.maxWidth >= 860;
        return SingleChildScrollView(
          padding: const EdgeInsets.only(bottom: 24),
          child: two
              ? Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Expanded(child: Column(children: [folder, tmdb])),
                  const SizedBox(width: 16),
                  Expanded(child: Column(children: [connection, update, system])),
                ])
              : Column(children: [folder, connection, tmdb, update, system]),
        );
      }),
    );
  }

  // ---------- registro ----------
  Widget _logPage() => PageFrame(
        title: 'Registro',
        subtitle: 'Todo lo que imprime el servidor (últimas 300 líneas)',
        actions: [
          OutlinedButton.icon(
              onPressed: () => Clipboard.setData(
                  ClipboardData(text: appLog.value.join('\n'))),
              icon: const Icon(Icons.copy, size: 17),
              label: const Text('Copiar')),
          OutlinedButton.icon(
              onPressed: () => appLog.value = const [],
              icon: const Icon(Icons.delete_sweep_outlined, size: 18),
              label: const Text('Limpiar')),
        ],
        child: Container(
          width: double.infinity,
          margin: const EdgeInsets.only(bottom: 20),
          padding: const EdgeInsets.all(14),
          decoration: BoxDecoration(
              color: const Color(0xFF07090D),
              borderRadius: BorderRadius.circular(14),
              border: Border.all(color: Pal.line)),
          child: ValueListenableBuilder<List<String>>(
            valueListenable: appLog,
            builder: (_, lines, __) => SingleChildScrollView(
              reverse: true,
              child: SelectableText.rich(
                lines.isEmpty
                    ? const TextSpan(
                        text: '(vacío)', style: TextStyle(color: Pal.faint))
                    : TextSpan(children: [
                        for (final l in lines)
                          TextSpan(
                              text: '$l\n',
                              style: TextStyle(
                                  color: l.contains('ERROR')
                                      ? Pal.bad
                                      : Pal.dim)),
                      ]),
                style: const TextStyle(
                    fontFamily: 'Consolas', fontSize: 12.5, height: 1.5),
              ),
            ),
          ),
        ),
      );

  // ---------- interfaz ----------
  /// Barra superior: estado, direcciones (se copian al pulsarlas), acceso y botón de iniciar/detener.
  Widget _topBar(MediaServer? s, Bp bp) {
    final running = s != null && s.running;
    final compact = bp == Bp.compact;
    final status = Pill(
        running ? 'En marcha · ${s.videoCount} videos' : 'Detenido',
        color: running ? Pal.ok : Pal.faint,
        dot: true);
    final Widget button = running
        ? FilledButton.tonalIcon(
            onPressed: _busy ? null : _stop,
            icon: const Icon(Icons.stop_rounded, size: 20),
            label: const Text('Detener'))
        : FilledButton.icon(
            onPressed: _busy || _root.isEmpty ? null : _start,
            icon: _busy
                ? const SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2))
                : const Icon(Icons.play_arrow_rounded, size: 20),
            label: Text(_busy ? 'Iniciando…' : 'Iniciar'));
    final Widget? access = !running
        ? null
        : _openAccess
            ? const Pill('Conexión automática',
                color: Pal.ok, icon: Icons.wifi_tethering)
            : _PinChip(pin: s.pin);
    final Widget addresses = running
        ? SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(children: [
              for (final a in _addresses)
                Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: _AddrChip(a)),
            ]),
          )
        : Text(
            _root.isEmpty
                ? 'Elige la carpeta de videos en Ajustes para empezar.'
                : 'El servidor está detenido.',
            style: const TextStyle(color: Pal.dim, fontSize: 13));

    return Container(
      padding: EdgeInsets.symmetric(horizontal: compact ? 14 : 22, vertical: 11),
      decoration: const BoxDecoration(
          color: Pal.surface,
          border: Border(bottom: BorderSide(color: Pal.line))),
      child: compact
          ? Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Row(children: [
                Flexible(child: status),
                const Spacer(),
                button,
              ]),
              const SizedBox(height: 10),
              Row(children: [
                Expanded(child: addresses),
                if (access != null) ...[const SizedBox(width: 8), access],
              ]),
            ])
          : Row(children: [
              status,
              const SizedBox(width: 18),
              Expanded(child: addresses),
              if (access != null) ...[const SizedBox(width: 14), access],
              const SizedBox(width: 14),
              button,
            ]),
    );
  }

  Widget _banner(String text, Color color, {IconData icon = Icons.info_outline}) =>
      Container(
        width: double.infinity,
        margin: const EdgeInsets.fromLTRB(16, 12, 16, 0),
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
        decoration: BoxDecoration(
            color: color.withValues(alpha: 0.10),
            borderRadius: BorderRadius.circular(12),
            border: Border.all(color: color.withValues(alpha: 0.30))),
        child: Row(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Icon(icon, size: 18, color: color),
          const SizedBox(width: 10),
          Expanded(
              child: Text(text,
                  style: TextStyle(color: color, fontSize: 12.5, height: 1.4))),
        ]),
      );

  Widget _body(MediaServer? s) {
    switch (_page) {
      case 0:
        return LibraryPage(
            server: s,
            selectedId: _selectedId,
            onSelect: (id) => setState(() => _selectedId = id));
      case 1:
        return _requestsPage(s);
      case 2:
        return _devicesPage(s);
      case 3:
        return _profilesPage(s);
      case 4:
        return _settingsPage(s);
      default:
        return _logPage();
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = _server;
    final running = s != null && s.running;
    return Scaffold(
      body: LayoutBuilder(builder: (context, c) {
        final bp = bpFor(c.maxWidth);
        return StreamBuilder<void>(
          stream: s?.changes,
          builder: (context, _) {
            final pending =
                running ? s.requestList.where((r) => !r.inLibrary).length : 0;
            final online =
                running ? s.pairedList.where((d) => d.connected).length : 0;
            final badges = [0, pending, online, 0, 0, 0];

            final content = Column(children: [
              _topBar(s, bp),
              if (_error != null)
                _banner(_error!, Pal.bad, icon: Icons.error_outline),
              if (running && !s.hasFfmpeg)
                _banner(
                    'No se encontró ffmpeg/ffprobe: sin miniaturas, metadatos ni transcodificación. '
                    'Copia ffmpeg.exe y ffprobe.exe junto a este programa.',
                    Pal.warn,
                    icon: Icons.warning_amber_rounded),
              Expanded(
                child: AnimatedSwitcher(
                  duration: const Duration(milliseconds: 220),
                  switchInCurve: Curves.easeOutCubic,
                  layoutBuilder: (current, previous) => Stack(
                      fit: StackFit.expand,
                      children: [...previous, if (current != null) current]),
                  transitionBuilder: (child, anim) => FadeTransition(
                    opacity: anim,
                    child: SlideTransition(
                      position: Tween(
                              begin: const Offset(0, 0.012), end: Offset.zero)
                          .animate(anim),
                      child: child,
                    ),
                  ),
                  child: KeyedSubtree(key: ValueKey(_page), child: _body(s)),
                ),
              ),
            ]);

            if (bp == Bp.compact) {
              return Column(children: [
                Expanded(child: content),
                NavigationBar(
                  selectedIndex: _page,
                  onDestinationSelected: (i) => setState(() => _page = i),
                  destinations: [
                    for (var i = 0; i < _dests.length; i++)
                      NavigationDestination(
                        label: _dests[i].label,
                        icon: Badge(
                            isLabelVisible: badges[i] > 0,
                            label: Text('${badges[i]}'),
                            child: Icon(_dests[i].icon)),
                        selectedIcon: Badge(
                            isLabelVisible: badges[i] > 0,
                            label: Text('${badges[i]}'),
                            child: Icon(_dests[i].selectedIcon)),
                      ),
                  ],
                ),
              ]);
            }
            return Row(children: [
              _SideNav(
                  selected: _page,
                  onSelect: (i) => setState(() => _page = i),
                  badges: badges,
                  extended: bp == Bp.wide),
              Expanded(child: content),
            ]);
          },
        );
      }),
    );
  }
}

// ---------- navegación ----------
class _Dest {
  const _Dest(this.label, this.icon, this.selectedIcon);
  final String label;
  final IconData icon, selectedIcon;
}

const _dests = [
  _Dest('Biblioteca', Icons.video_library_outlined, Icons.video_library),
  _Dest('Peticiones', Icons.playlist_add_outlined, Icons.playlist_add_check),
  _Dest('Dispositivos', Icons.devices_outlined, Icons.devices),
  _Dest('Perfiles', Icons.account_circle_outlined, Icons.account_circle),
  _Dest('Ajustes', Icons.settings_outlined, Icons.settings),
  _Dest('Registro', Icons.terminal_outlined, Icons.terminal),
];

/// Barra lateral propia: con textos en ventanas anchas y solo iconos en las medianas.
class _SideNav extends StatelessWidget {
  const _SideNav({
    required this.selected,
    required this.onSelect,
    required this.badges,
    required this.extended,
  });
  final int selected;
  final ValueChanged<int> onSelect;
  final List<int> badges;
  final bool extended;

  @override
  Widget build(BuildContext context) => Container(
        width: extended ? 236 : 76,
        decoration: const BoxDecoration(
            color: Pal.surface,
            border: Border(right: BorderSide(color: Pal.line))),
        child: Column(children: [
          Padding(
            padding: EdgeInsets.fromLTRB(extended ? 18 : 0, 20, extended ? 18 : 0, 16),
            child: Row(
                mainAxisAlignment:
                    extended ? MainAxisAlignment.start : MainAxisAlignment.center,
                children: [
                  const _Logo(),
                  if (extended) ...[
                    const SizedBox(width: 12),
                    const Expanded(
                      child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Text('Mi Streaming',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                    fontSize: 16,
                                    fontWeight: FontWeight.w700,
                                    letterSpacing: -0.2)),
                            Text('Servidor',
                                style:
                                    TextStyle(fontSize: 12, color: Pal.dim)),
                          ]),
                    ),
                  ],
                ]),
          ),
          Expanded(
            child: ListView(
              padding: const EdgeInsets.symmetric(horizontal: 10),
              children: [
                for (var i = 0; i < _dests.length; i++)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 4),
                    child: _NavTile(
                      dest: _dests[i],
                      selected: i == selected,
                      badge: badges[i],
                      extended: extended,
                      onTap: () => onSelect(i),
                    ),
                  ),
              ],
            ),
          ),
        ]),
      );
}

class _Logo extends StatelessWidget {
  const _Logo();
  @override
  Widget build(BuildContext context) => Container(
        width: 38,
        height: 38,
        decoration: BoxDecoration(
          borderRadius: BorderRadius.circular(12),
          gradient: const LinearGradient(
              begin: Alignment.topLeft,
              end: Alignment.bottomRight,
              colors: [Pal.accent, Pal.accentDeep]),
          boxShadow: [
            BoxShadow(
                color: Pal.accentDeep.withValues(alpha: 0.45), blurRadius: 14)
          ],
        ),
        child: const Icon(Icons.play_arrow_rounded, color: Colors.white, size: 24),
      );
}

class _NavTile extends StatelessWidget {
  const _NavTile({
    required this.dest,
    required this.selected,
    required this.badge,
    required this.extended,
    required this.onTap,
  });
  final _Dest dest;
  final bool selected, extended;
  final int badge;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final color = selected ? Pal.accent : Pal.dim;
    final tile = AnimatedContainer(
      duration: const Duration(milliseconds: 160),
      height: 46,
      decoration: BoxDecoration(
        color:
            selected ? Pal.accent.withValues(alpha: 0.14) : Colors.transparent,
        borderRadius: BorderRadius.circular(12),
      ),
      child: Material(
        color: Colors.transparent,
        child: InkWell(
          borderRadius: BorderRadius.circular(12),
          hoverColor: Pal.hover.withValues(alpha: 0.7),
          onTap: onTap,
          child: Padding(
            padding: EdgeInsets.symmetric(horizontal: extended ? 14 : 0),
            child: Row(
                mainAxisAlignment: extended
                    ? MainAxisAlignment.start
                    : MainAxisAlignment.center,
                children: [
                  Badge(
                    isLabelVisible: badge > 0 && !extended,
                    label: Text('$badge'),
                    child: Icon(selected ? dest.selectedIcon : dest.icon,
                        size: 22, color: color),
                  ),
                  if (extended) ...[
                    const SizedBox(width: 14),
                    Expanded(
                      child: Text(dest.label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                              fontSize: 14,
                              fontWeight:
                                  selected ? FontWeight.w700 : FontWeight.w500,
                              color: selected ? Pal.text : Pal.dim)),
                    ),
                    if (badge > 0)
                      Container(
                        padding: const EdgeInsets.symmetric(
                            horizontal: 8, vertical: 2),
                        decoration: BoxDecoration(
                            color: Pal.accent.withValues(alpha: 0.2),
                            borderRadius: BorderRadius.circular(10)),
                        child: Text('$badge',
                            style: const TextStyle(
                                fontSize: 12,
                                fontWeight: FontWeight.w700,
                                color: Pal.accent)),
                      ),
                  ],
                ]),
          ),
        ),
      ),
    );
    return extended ? tile : Tooltip(message: dest.label, child: tile);
  }
}

/// Dirección del servidor; al pulsarla se copia.
class _AddrChip extends StatelessWidget {
  const _AddrChip(this.text);
  final String text;

  @override
  Widget build(BuildContext context) => Tooltip(
        message: 'Copiar dirección',
        child: Material(
          color: Pal.raised,
          shape: const StadiumBorder(side: BorderSide(color: Pal.line)),
          child: InkWell(
            customBorder: const StadiumBorder(),
            onTap: () {
              Clipboard.setData(ClipboardData(text: text));
              ScaffoldMessenger.of(context).showSnackBar(const SnackBar(
                  duration: Duration(milliseconds: 1400),
                  content: Text('Dirección copiada')));
            },
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7),
              child: Row(mainAxisSize: MainAxisSize.min, children: [
                const Icon(Icons.link_rounded, size: 15, color: Pal.dim),
                const SizedBox(width: 6),
                Text(text,
                    style: const TextStyle(fontSize: 12.5, color: Pal.text)),
                const SizedBox(width: 8),
                const Icon(Icons.copy_rounded, size: 13, color: Pal.faint),
              ]),
            ),
          ),
        ),
      );
}

class _PinChip extends StatelessWidget {
  const _PinChip({required this.pin});
  final String pin;

  @override
  Widget build(BuildContext context) => Container(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 5),
        decoration: BoxDecoration(
            color: Pal.raised,
            borderRadius: BorderRadius.circular(20),
            border: Border.all(color: Pal.line)),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          const Text('PIN', style: TextStyle(color: Pal.dim, fontSize: 12)),
          const SizedBox(width: 8),
          Text(pin,
              style: const TextStyle(
                  fontSize: 18, fontWeight: FontWeight.w800, letterSpacing: 4)),
        ]),
      );
}

/// Línea de información con icono (versión, última conexión...). Si hay [extra] se
/// muestra al lado en naranja (p. ej. "Nueva: 0.2.0 (8)").
class _InfoLine extends StatelessWidget {
  const _InfoLine(
      {required this.icon, required this.text, this.extra, this.color});
  final IconData icon;
  final String text;
  final String? extra;
  final Color? color;

  @override
  Widget build(BuildContext context) => Row(children: [
        Icon(icon, size: 15, color: color),
        const SizedBox(width: 8),
        Flexible(
          child: Text(text,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: TextStyle(color: color, fontSize: 13)),
        ),
        if (extra != null) ...[
          const SizedBox(width: 10),
          Flexible(
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 1),
              decoration: BoxDecoration(
                  color: Pal.warn.withValues(alpha: 0.15),
                  borderRadius: BorderRadius.circular(10)),
              child: Text(extra!,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(
                      color: Pal.warn, fontSize: 12)),
            ),
          ),
        ],
      ]);
}

/// "hace 5 min", "hoy 14:32", "ayer 09:10" o "12/11/2026 18:05".
String _fmtSeen(DateTime? t) {
  if (t == null) return 'sin registro';
  final now = DateTime.now();
  final diff = now.difference(t);
  String two(int n) => n.toString().padLeft(2, '0');
  final hm = '${two(t.hour)}:${two(t.minute)}';
  if (diff.inMinutes < 1) return 'hace un momento';
  if (diff.inMinutes < 60) return 'hace ${diff.inMinutes} min';
  final today = DateTime(now.year, now.month, now.day);
  final day = DateTime(t.year, t.month, t.day);
  final days = today.difference(day).inDays;
  if (days == 0) return 'hoy $hm';
  if (days == 1) return 'ayer $hm';
  return '${two(t.day)}/${two(t.month)}/${t.year} $hm';
}

/// Diálogo para ponerle nombre a un dispositivo. Devuelve el texto escrito
/// (vacío = volver al nombre original) o null si se cancela.
class _RenameDialog extends StatefulWidget {
  const _RenameDialog({required this.device});
  final PairedDevice device;
  @override
  State<_RenameDialog> createState() => _RenameDialogState();
}

class _RenameDialogState extends State<_RenameDialog> {
  late final _c = TextEditingController(text: widget.device.label);

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final d = widget.device;
    return AlertDialog(
      title: const Text('Nombre del dispositivo'),
      content: TextField(
        controller: _c,
        autofocus: true,
        maxLength: 40,
        decoration: InputDecoration(
            labelText: 'Nombre', helperText: 'Original: ${d.deviceName}'),
        onSubmitted: (v) => Navigator.pop(context, v),
      ),
      actions: [
        TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Cancelar')),
        if (d.alias != null)
          TextButton(
              onPressed: () => Navigator.pop(context, ''),
              child: const Text('Restablecer')),
        FilledButton(
            onPressed: () => Navigator.pop(context, _c.text),
            child: const Text('Guardar')),
      ],
    );
  }
}

// ---------- peticiones de series: elegir capítulos ----------

/// Lo que decide el dueño en el diálogo de capítulos.
class _EpisodesChoice {
  const _EpisodesChoice(this.episodes, this.move);
  final List<EpisodeImport> episodes;
  final bool move;
}

/// Orden "natural" por nombre ("cap 2" antes que "cap 10").
int _natural(String a, String b) {
  final re = RegExp(r'(\d+)|(\D+)');
  final x = [for (final m in re.allMatches(a.toLowerCase())) m[0]!];
  final y = [for (final m in re.allMatches(b.toLowerCase())) m[0]!];
  for (var i = 0; i < x.length && i < y.length; i++) {
    final nx = int.tryParse(x[i]), ny = int.tryParse(y[i]);
    final c =
        nx != null && ny != null ? nx.compareTo(ny) : x[i].compareTo(y[i]);
    if (c != 0) return c;
  }
  return x.length.compareTo(y.length);
}

class _EpRow {
  _EpRow(this.path, int season, int episode)
      : season = TextEditingController(text: '$season'),
        episode = TextEditingController(text: '$episode');
  final String path;
  final TextEditingController season, episode;
}

/// Lista los archivos elegidos con su temporada y su capítulo (sugeridos por el nombre del
/// archivo, editables) y pregunta si copiar o mover.
class _EpisodesDialog extends StatefulWidget {
  const _EpisodesDialog({required this.label, required this.paths});
  final String label;
  final List<String> paths;

  @override
  State<_EpisodesDialog> createState() => _EpisodesDialogState();
}

class _EpisodesDialogState extends State<_EpisodesDialog> {
  final _rows = <_EpRow>[];
  final _removed = <_EpRow>[];
  final _all = TextEditingController();
  String? _error;

  @override
  void initState() {
    super.initState();
    final sorted = [...widget.paths]
      ..sort((a, b) => _natural(p.basename(a), p.basename(b)));
    final guesses = [for (final f in sorted) guessEpisode(f)];

    // Temporada por defecto: la que más repiten los nombres que la dicen con claridad.
    final counts = <int, int>{};
    for (final g in guesses) {
      if (g != null && g.explicitSeason) {
        counts[g.season] = (counts[g.season] ?? 0) + 1;
      }
    }
    var def = 1, best = 0;
    counts.forEach((s, n) {
      if (n > best) {
        best = n;
        def = s;
      }
    });

    final seasons = <int>[];
    final eps = <int?>[];
    final used = <String>{};
    for (final g in guesses) {
      final s = g != null && g.explicitSeason ? g.season : def;
      seasons.add(s);
      eps.add(g?.episode);
      if (g != null) used.add('$s/${g.episode}');
    }
    // Los que no traen número de capítulo reciben el primer número libre de su temporada.
    for (var i = 0; i < eps.length; i++) {
      if (eps[i] != null) continue;
      var n = 1;
      while (used.contains('${seasons[i]}/$n')) {
        n++;
      }
      used.add('${seasons[i]}/$n');
      eps[i] = n;
    }
    for (var i = 0; i < sorted.length; i++) {
      _rows.add(_EpRow(sorted[i], seasons[i], eps[i]!));
    }
    _all.text = seasons.toSet().length == 1 ? '${seasons.first}' : '';
  }

  @override
  void dispose() {
    for (final r in [..._rows, ..._removed]) {
      r.season.dispose();
      r.episode.dispose();
    }
    _all.dispose();
    super.dispose();
  }

  void _setAllSeasons(String v) {
    final n = int.tryParse(v.trim());
    if (n == null) return;
    setState(() {
      _error = null;
      for (final r in _rows) {
        r.season.text = '$n';
      }
    });
  }

  void _submit(bool move) {
    final out = <EpisodeImport>[];
    final seen = <String>{};
    for (final r in _rows) {
      final s = int.tryParse(r.season.text.trim());
      final e = int.tryParse(r.episode.text.trim());
      final name = p.basename(r.path);
      if (s == null || s < 0 || s > 99) {
        return _fail(
            'Temporada inválida en "$name" (de 0 a 99; 0 = especiales).');
      }
      if (e == null || e < 1 || e > 999) {
        return _fail('Capítulo inválido en "$name" (de 1 a 999).');
      }
      if (!seen.add('$s/$e')) {
        return _fail('Dos archivos tienen la temporada $s, capítulo $e.');
      }
      out.add(EpisodeImport(r.path, s, e));
    }
    if (out.isEmpty) return _fail('No queda ningún capítulo.');
    Navigator.pop(context, _EpisodesChoice(out, move));
  }

  void _fail(String m) => setState(() => _error = m);

  Widget _num(TextEditingController c, String label) => SizedBox(
        width: 64,
        child: TextField(
          controller: c,
          keyboardType: TextInputType.number,
          textAlign: TextAlign.center,
          onChanged: (_) => setState(() => _error = null),
          decoration: InputDecoration(
              isDense: true,
              labelText: label,
              border: const OutlineInputBorder()),
        ),
      );

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: Text('Añadir a "${widget.label}"'),
      content: SizedBox(
        width: dialogWidth(context, 640),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            const Text(
                'Cada temporada se guarda en su subcarpeta dentro de la carpeta de la serie '
                '(Temporada 01, Temporada 02...). Revisa la temporada y el capítulo de cada archivo.',
                style: TextStyle(fontSize: 12, color: Pal.dim)),
            const SizedBox(height: 12),
            Row(children: [
              const Text('Temporada para todos:'),
              const SizedBox(width: 8),
              SizedBox(
                width: 64,
                child: TextField(
                  controller: _all,
                  keyboardType: TextInputType.number,
                  textAlign: TextAlign.center,
                  onChanged: _setAllSeasons,
                  decoration: const InputDecoration(
                      isDense: true, border: OutlineInputBorder()),
                ),
              ),
            ]),
            const SizedBox(height: 10),
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 340),
              child: SingleChildScrollView(
                child: Column(children: [
                  for (final r in _rows)
                    Padding(
                      padding: const EdgeInsets.symmetric(vertical: 4),
                      child: Row(children: [
                        Expanded(
                          child: Tooltip(
                            message: r.path,
                            child: Text(p.basename(r.path),
                                maxLines: 1, overflow: TextOverflow.ellipsis),
                          ),
                        ),
                        const SizedBox(width: 8),
                        _num(r.season, 'Temp.'),
                        const SizedBox(width: 6),
                        _num(r.episode, 'Cap.'),
                        IconButton(
                          icon: const Icon(Icons.close, size: 18),
                          tooltip: 'Quitar de la lista',
                          onPressed: () => setState(() {
                            _rows.remove(r);
                            _removed.add(r);
                            _error = null;
                          }),
                        ),
                      ]),
                    ),
                ]),
              ),
            ),
            if (_error != null)
              Padding(
                padding: const EdgeInsets.only(top: 8),
                child: Text(_error!,
                    style: const TextStyle(color: Colors.redAccent)),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
            onPressed: () => Navigator.pop(context),
            child: const Text('Cancelar')),
        TextButton(
            onPressed: () => _submit(false), child: const Text('Copiar')),
        FilledButton(
            onPressed: () => _submit(true), child: const Text('Mover')),
      ],
    );
  }
}