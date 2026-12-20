import 'dart:convert';
import 'dart:io';

/// Small persisted app state (no secrets): destination, preferences and the
/// set of Photos items already verified at the destination.
class AppStore {
  AppStore(this.path);
  final String path;

  String? targetId;
  String? destinationName;
  bool includePhotos = true;
  bool includeVideos = true;
  final Set<String> done = <String>{};

  Future<void> load() async {
    final f = File(path);
    if (!await f.exists()) return;
    try {
      final m = jsonDecode(await f.readAsString()) as Map<String, dynamic>;
      targetId = m['target_id'] as String?;
      destinationName = m['destination_name'] as String?;
      includePhotos = m['include_photos'] as bool? ?? true;
      includeVideos = m['include_videos'] as bool? ?? true;
      done
        ..clear()
        ..addAll(((m['done'] as List?) ?? const []).cast<String>());
    } on FormatException {
      // A damaged state file only means items get re-checked (dedup prevents re-upload).
    }
  }

  Future<void> save() async {
    final tmp = File('$path.tmp');
    await tmp.writeAsString(jsonEncode({
      'target_id': targetId,
      'destination_name': destinationName,
      'include_photos': includePhotos,
      'include_videos': includeVideos,
      'done': done.toList(),
    }), flush: true);
    await tmp.rename(path);
  }
}
