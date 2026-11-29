import 'dart:math' as math;

import 'package:flutter/material.dart';

/// Paleta del servidor: fondos oscuros en capas, un único color de acento y tres
/// colores de estado. Todo el programa usa estas constantes.
abstract final class Pal {
  static const bg = Color(0xFF0A0C11);
  static const surface = Color(0xFF11141B);
  static const raised = Color(0xFF181C25);
  static const hover = Color(0xFF1F2430);
  static const line = Color(0xFF262B39);
  static const accent = Color(0xFF8E8BFF);
  static const accentDeep = Color(0xFF5B57F0);
  static const ok = Color(0xFF5FD6A0);
  static const warn = Color(0xFFF4BD5A);
  static const bad = Color(0xFFFF7A7A);
  static const text = Color(0xFFEDEFF6);
  static const dim = Color(0xFF9AA1B5);
  static const faint = Color(0xFF666D82);
}

/// Tamaños de ventana: compact (barra inferior), medium (barra lateral de iconos)
/// y wide (barra lateral con textos).
enum Bp { compact, medium, wide }

Bp bpFor(double width) => width < 720
    ? Bp.compact
    : width < 1100
        ? Bp.medium
        : Bp.wide;

/// Ancho de un diálogo: el ideal, pero sin pasarse de la ventana.
double dialogWidth(BuildContext context, double ideal) =>
    math.max(240.0, math.min(ideal, MediaQuery.sizeOf(context).width - 112));

/// Campo de texto con bordes redondeados y fondo suave.
InputDecoration fieldDeco(
  String label, {
  String? helper,
  String? hint,
  Widget? prefix,
  Widget? suffix,
}) {
  OutlineInputBorder border(Color c, [double w = 1]) => OutlineInputBorder(
        borderRadius: BorderRadius.circular(12),
        borderSide: BorderSide(color: c, width: w),
      );
  return InputDecoration(
    labelText: label.isEmpty ? null : label,
    hintText: hint,
    helperText: helper,
    helperMaxLines: 3,
    prefixIcon: prefix,
    suffixIcon: suffix,
    isDense: true,
    filled: true,
    fillColor: Pal.raised,
    contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
    enabledBorder: border(Pal.line),
    disabledBorder: border(Pal.line),
    focusedBorder: border(Pal.accent, 1.4),
    border: border(Pal.line),
  );
}

ThemeData buildTheme() {
  final scheme = ColorScheme.fromSeed(
    seedColor: Pal.accentDeep,
    brightness: Brightness.dark,
  ).copyWith(
    primary: Pal.accent,
    onPrimary: const Color(0xFF14123A),
    secondaryContainer: const Color(0xFF262A4A),
    onSecondaryContainer: Pal.text,
    surface: Pal.surface,
    onSurface: Pal.text,
    outline: Pal.line,
    outlineVariant: Pal.line,
    error: Pal.bad,
  );

  final base = ThemeData(
    useMaterial3: true,
    colorScheme: scheme,
    brightness: Brightness.dark,
    visualDensity: VisualDensity.compact,
    scaffoldBackgroundColor: Pal.bg,
    canvasColor: Pal.surface,
    dividerColor: Pal.line,
  );
  final t = base.textTheme;
  RoundedRectangleBorder round(double r, {bool border = false}) =>
      RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(r),
        side: border ? const BorderSide(color: Pal.line) : BorderSide.none,
      );

  return base.copyWith(
    textTheme: t.copyWith(
      titleLarge: t.titleLarge
          ?.copyWith(fontWeight: FontWeight.w700, letterSpacing: -0.3),
      titleMedium: t.titleMedium?.copyWith(fontWeight: FontWeight.w600),
      titleSmall: t.titleSmall?.copyWith(fontWeight: FontWeight.w600),
    ),
    cardTheme: CardThemeData(
      color: Pal.surface,
      elevation: 0,
      margin: EdgeInsets.zero,
      surfaceTintColor: Colors.transparent,
      shape: round(16, border: true),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: Pal.raised,
      surfaceTintColor: Colors.transparent,
      shape: round(20, border: true),
    ),
    dividerTheme: const DividerThemeData(color: Pal.line, thickness: 1, space: 1),
    snackBarTheme: SnackBarThemeData(
      behavior: SnackBarBehavior.floating,
      backgroundColor: Pal.hover,
      contentTextStyle: const TextStyle(color: Pal.text, fontSize: 13.5),
      shape: round(12, border: true),
    ),
    tooltipTheme: TooltipThemeData(
      waitDuration: const Duration(milliseconds: 500),
      textStyle: const TextStyle(color: Pal.text, fontSize: 12),
      decoration: BoxDecoration(
        color: Pal.hover,
        borderRadius: BorderRadius.circular(8),
        border: Border.all(color: Pal.line),
      ),
    ),
    scrollbarTheme: ScrollbarThemeData(
      thickness: const WidgetStatePropertyAll(6.0),
      radius: const Radius.circular(8),
      thumbColor: const WidgetStatePropertyAll(Color(0x33FFFFFF)),
    ),
    popupMenuTheme: PopupMenuThemeData(
      color: Pal.raised,
      surfaceTintColor: Colors.transparent,
      shape: round(12, border: true),
    ),
    chipTheme: ChipThemeData(
      backgroundColor: Pal.raised,
      selectedColor: Pal.accent.withValues(alpha: 0.18),
      side: const BorderSide(color: Pal.line),
      shape: const StadiumBorder(),
      showCheckmark: false,
      labelStyle: const TextStyle(fontSize: 12.5, color: Pal.text),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        shape: round(12),
        padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 12),
        textStyle: const TextStyle(fontWeight: FontWeight.w600),
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        shape: round(12),
        side: const BorderSide(color: Pal.line),
        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
        foregroundColor: Pal.text,
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(
        shape: round(12),
        foregroundColor: Pal.accent,
      ),
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: Pal.surface,
      surfaceTintColor: Colors.transparent,
      indicatorColor: Pal.accent.withValues(alpha: 0.16),
      height: 66,
      labelBehavior: NavigationDestinationLabelBehavior.onlyShowSelected,
      labelTextStyle: WidgetStateProperty.resolveWith((states) => TextStyle(
            fontSize: 12,
            fontWeight: FontWeight.w600,
            color: states.contains(WidgetState.selected) ? Pal.text : Pal.dim,
          )),
      iconTheme: WidgetStateProperty.resolveWith((states) => IconThemeData(
            size: 24,
            color: states.contains(WidgetState.selected)
                ? Pal.accent
                : Pal.dim,
          )),
    ),
  );
}
