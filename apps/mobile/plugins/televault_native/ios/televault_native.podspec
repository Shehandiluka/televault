Pod::Spec.new do |s|
  s.name             = 'televault_native'
  s.version          = '0.1.0'
  s.summary          = 'TeleVault native bridge: PhotoKit originals, folder bookmarks, Rust core (C ABI).'
  s.homepage         = 'https://github.com/Shehandiluka/televault'
  s.license          = { :type => 'Proprietary' }
  s.author           = { 'Swift Labs' => 'contact@swiftlabslk.com' }
  s.source           = { :path => '.' }
  s.source_files     = 'Classes/**/*.{swift,h}'
  s.public_header_files = 'Classes/**/*.h'
  s.dependency 'Flutter'
  s.platform         = :ios, '14.0'
  s.swift_version    = '5.0'
  # Built by CI from core/rust (cargo build --target aarch64-apple-ios -p tv-ffi)
  s.vendored_libraries = 'Frameworks/libtv_ffi.a', 'Frameworks/libtdjson_all.a'
  # TDLib (official, built from source by scripts/build-ios-tdlib.sh) needs libc++ and zlib
  s.libraries        = 'c++', 'z'
  s.frameworks       = 'Photos', 'PhotosUI', 'Security', 'UniformTypeIdentifiers'
  s.pod_target_xcconfig = {
    'DEFINES_MODULE' => 'YES',
    'EXCLUDED_ARCHS[sdk=iphonesimulator*]' => 'i386 x86_64 arm64'
  }
end
