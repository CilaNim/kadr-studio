import 'dart:collection';
import 'dart:math' as math;

import 'package:flutter/material.dart';

/// Cached filmstrip tile entry carrying arrival time for ~120ms crossfade.
class CachedThumbnailTile {
  const CachedThumbnailTile({
    required this.clipId,
    required this.timeUs,
    required this.accentColor,
    required this.arrivedAtMs,
  });

  final String clipId;
  final int timeUs;
  final Color accentColor;
  final int arrivedAtMs;

  double crossfadeAlpha(int nowMs, {int fadeDurationMs = 120}) {
    final elapsed = math.max(0, nowMs - arrivedAtMs);
    return (elapsed / fadeDurationMs).clamp(0.0, 1.0);
  }
}

/// LRU thumbnail tile cache for flicker-free filmstrip zooming.
/// Falls back to the nearest cached neighbor tile while new zoom buckets resolve,
/// avoiding black flashes, then fades in sharp tiles over ~120ms.
class ThumbnailTileCache {
  ThumbnailTileCache({this.maxEntries = 240});

  final int maxEntries;
  final LinkedHashMap<String, CachedThumbnailTile> _entries = LinkedHashMap();

  static String _key(String clipId, int bucketUs) => '$clipId:$bucketUs';

  CachedThumbnailTile? getExact(String clipId, int bucketUs) {
    final key = _key(clipId, bucketUs);
    final hit = _entries.remove(key);
    if (hit != null) {
      _entries[key] = hit;
    }
    return hit;
  }

  /// Returns the exact tile if cached, otherwise the closest timestamp tile for the clip.
  ({CachedThumbnailTile? tile, bool isFallback}) getOrNearest(String clipId, int timeUs) {
    final exact = getExact(clipId, timeUs);
    if (exact != null) return (tile: exact, isFallback: false);

    CachedThumbnailTile? best;
    int bestDist = 1 << 60;
    for (final entry in _entries.values) {
      if (entry.clipId != clipId) continue;
      final dist = (entry.timeUs - timeUs).abs();
      if (dist < bestDist) {
        bestDist = dist;
        best = entry;
      }
    }
    return (tile: best, isFallback: best != null);
  }

  void put(CachedThumbnailTile tile) {
    final key = _key(tile.clipId, tile.timeUs);
    _entries.remove(key);
    _entries[key] = tile;
    while (_entries.length > maxEntries) {
      _entries.remove(_entries.keys.first);
    }
  }

  /// Seed deterministic tone tiles for a clip so filmstrip renders without blank flicker.
  void ensureFilmstripTile(String clipId, int timeUs, int nowMs) {
    if (getExact(clipId, timeUs) != null) return;
    final phase = ((timeUs / 1000000.0) * 0.7 + clipId.hashCode * 0.13).abs();
    final shade = 0.22 + 0.14 * math.sin(phase).abs();
    final color = Color.fromARGB(
      255,
      (shade * 165).round().clamp(36, 96).toInt(),
      (shade * 205).round().clamp(44, 118).toInt(),
      (shade * 245).round().clamp(54, 138).toInt(),
    );
    put(CachedThumbnailTile(
      clipId: clipId,
      timeUs: timeUs,
      accentColor: color,
      arrivedAtMs: nowMs,
    ));
  }

  void clear() => _entries.clear();
  int get length => _entries.length;
}
