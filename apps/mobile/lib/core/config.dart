/// Telegram API credentials for this app build (from my.telegram.org).
/// Injected at build time: --dart-define=TG_API_ID=… --dart-define=TG_API_HASH=…
/// (GitHub repository secrets). They identify the APP, not your account.
class TgConfig {
  static const int buildApiId = int.fromEnvironment('TG_API_ID');
  static const String buildApiHash = String.fromEnvironment('TG_API_HASH');
}
