String formatBytes(num bytes) {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  var v = bytes.toDouble();
  var i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return i == 0 ? '${v.toInt()} B' : '${v.toStringAsFixed(v >= 100 ? 0 : 1)} ${units[i]}';
}

String formatAgo(DateTime? t, {DateTime? now}) {
  if (t == null) return 'Never';
  final d = (now ?? DateTime.now()).difference(t);
  if (d.inSeconds < 60) return 'Just now';
  if (d.inMinutes < 60) return '${d.inMinutes} min ago';
  if (d.inHours < 24) return '${d.inHours} h ago';
  if (d.inDays < 30) return '${d.inDays} days ago';
  return '${t.year}-${t.month.toString().padLeft(2, '0')}-${t.day.toString().padLeft(2, '0')}';
}

/// Plain-language explanation for an engine error code.
String explainError(String code) {
  switch (code) {
    case 'WRONG_PASSWORD':
      return 'Wrong password.';
    case 'STORAGE_UNAVAILABLE':
      return 'Backup destination is not reachable. Connect the drive or share and try again.';
    case 'STORAGE_FULL':
      return 'Backup destination is full.';
    case 'LOCAL_DISK_FULL':
      return 'Not enough free space on this iPhone.';
    case 'INTEGRITY_FAILED':
    case 'AUTH_FAILED':
      return 'A backup copy failed verification. Nothing wrong was saved.';
    case 'SOURCE_CHANGED':
      return 'The file changed while it was being backed up. It will be retried.';
    case 'EXPORT_FAILED':
      return 'Could not read the original from Photos (iCloud download may have failed).';
    case 'ACCESS_DENIED':
      return 'iOS did not allow access to that folder.';
    default:
      return code;
  }
}

/// Filesystem-safe folder name for a Photos local identifier.
String safeId(String id) => id.replaceAll(RegExp(r'[^A-Za-z0-9_-]'), '_');
