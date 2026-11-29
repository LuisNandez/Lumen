import 'package:flutter/material.dart';

import 'theme.dart';

/// Punto de estado (con un halo suave si [glow]).
class StatusDot extends StatelessWidget {
  const StatusDot({super.key, required this.color, this.size = 9, this.glow = false});
  final Color color;
  final double size;
  final bool glow;

  @override
  Widget build(BuildContext context) => Container(
        width: size,
        height: size,
        decoration: BoxDecoration(
          color: color,
          shape: BoxShape.circle,
          boxShadow: glow
              ? [BoxShadow(color: color.withValues(alpha: 0.55), blurRadius: 8)]
              : null,
        ),
      );
}

/// Etiqueta redondeada de estado: "En marcha", "Serie", "Conectado"...
class Pill extends StatelessWidget {
  const Pill(this.text, {super.key, required this.color, this.icon, this.dot = false});
  final String text;
  final Color color;
  final IconData? icon;
  final bool dot;

  @override
  Widget build(BuildContext context) => Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
        decoration: BoxDecoration(
          color: color.withValues(alpha: 0.12),
          borderRadius: BorderRadius.circular(20),
          border: Border.all(color: color.withValues(alpha: 0.32)),
        ),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          if (dot) ...[
            StatusDot(color: color, size: 7, glow: true),
            const SizedBox(width: 7),
          ] else if (icon != null) ...[
            Icon(icon, size: 14, color: color),
            const SizedBox(width: 6),
          ],
          Flexible(
            child: Text(text,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                    color: color, fontSize: 12.5, fontWeight: FontWeight.w600)),
          ),
        ]),
      );
}

/// Estado vacío: icono grande en un círculo suave, título y explicación.
class EmptyState extends StatelessWidget {
  const EmptyState({
    super.key,
    required this.icon,
    required this.title,
    this.message,
    this.action,
  });
  final IconData icon;
  final String title;
  final String? message;
  final Widget? action;

  @override
  Widget build(BuildContext context) => Center(
        child: Padding(
          padding: const EdgeInsets.all(24),
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 420),
            child: Column(mainAxisSize: MainAxisSize.min, children: [
              Container(
                width: 76,
                height: 76,
                decoration: BoxDecoration(
                    shape: BoxShape.circle,
                    color: Pal.accent.withValues(alpha: 0.08),
                    border:
                        Border.all(color: Pal.accent.withValues(alpha: 0.18))),
                child: Icon(icon, size: 34, color: Pal.accent),
              ),
              const SizedBox(height: 18),
              Text(title,
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.titleMedium),
              if (message != null) ...[
                const SizedBox(height: 6),
                Text(message!,
                    textAlign: TextAlign.center,
                    style: const TextStyle(color: Pal.dim, height: 1.4)),
              ],
              if (action != null) ...[const SizedBox(height: 18), action!],
            ]),
          ),
        ),
      );
}

/// Marco común de cada sección: título, subtítulo y acciones arriba; contenido
/// debajo. Centra el contenido con un ancho máximo y se adapta al ancho disponible.
class PageFrame extends StatelessWidget {
  const PageFrame({
    super.key,
    required this.title,
    this.subtitle,
    this.actions = const [],
    required this.child,
  });
  final String title;
  final String? subtitle;
  final List<Widget> actions;
  final Widget child;

  @override
  Widget build(BuildContext context) => LayoutBuilder(builder: (context, c) {
        final compact = c.maxWidth < 620;
        final pad = compact ? 14.0 : 24.0;
        final heading = Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(title, style: Theme.of(context).textTheme.titleLarge),
              if (subtitle != null)
                Padding(
                  padding: const EdgeInsets.only(top: 2),
                  child: Text(subtitle!,
                      style: const TextStyle(color: Pal.dim, fontSize: 13)),
                ),
            ]);
        final acts = Wrap(
            alignment: compact ? WrapAlignment.start : WrapAlignment.end,
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: actions);
        return Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 1500),
            child: Padding(
              padding: EdgeInsets.fromLTRB(pad, compact ? 14 : 22, pad, 0),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                if (compact) ...[
                  heading,
                  if (actions.isNotEmpty) ...[const SizedBox(height: 10), acts],
                ] else
                  Row(crossAxisAlignment: CrossAxisAlignment.center, children: [
                    Expanded(child: heading),
                    if (actions.isNotEmpty) ...[
                      const SizedBox(width: 16),
                      Flexible(flex: 2, child: acts),
                    ],
                  ]),
                SizedBox(height: compact ? 12 : 18),
                Expanded(child: child),
              ]),
            ),
          ),
        );
      });
}

/// Tarjeta de sección con icono y título, para agrupar ajustes.
class Panel extends StatelessWidget {
  const Panel({
    super.key,
    required this.title,
    this.icon,
    this.trailing,
    required this.children,
    this.margin = const EdgeInsets.only(bottom: 16),
  });
  final String title;
  final IconData? icon;
  final Widget? trailing;
  final List<Widget> children;
  final EdgeInsetsGeometry margin;

  @override
  Widget build(BuildContext context) => Padding(
        padding: margin,
        child: Card(
          child: Padding(
            padding: const EdgeInsets.all(18),
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Row(children: [
                if (icon != null) ...[
                  Container(
                    width: 30,
                    height: 30,
                    decoration: BoxDecoration(
                        color: Pal.accent.withValues(alpha: 0.12),
                        borderRadius: BorderRadius.circular(9)),
                    child: Icon(icon, size: 17, color: Pal.accent),
                  ),
                  const SizedBox(width: 10),
                ],
                Expanded(
                    child: Text(title,
                        style: Theme.of(context).textTheme.titleSmall)),
                if (trailing != null) trailing!,
              ]),
              const SizedBox(height: 12),
              ...children,
            ]),
          ),
        ),
      );
}

/// Cuadrícula que reparte el ancho en columnas de como mucho [maxExtent] px.
/// [extent] es el alto fijo de cada celda.
SliverGridDelegate cardGrid({double maxExtent = 520, double extent = 128, double gap = 12}) =>
    SliverGridDelegateWithMaxCrossAxisExtent(
        maxCrossAxisExtent: maxExtent,
        mainAxisExtent: extent,
        crossAxisSpacing: gap,
        mainAxisSpacing: gap);
