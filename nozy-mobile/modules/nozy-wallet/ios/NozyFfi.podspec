require 'json'

package = JSON.parse(File.read(File.join(__dir__, '..', 'package.json')))
lib = File.join(__dir__, 'libnozy_ffi.a')

Pod::Spec.new do |s|
  s.name           = 'NozyFfi'
  s.version        = package['version']
  s.summary        = package['description']
  s.description    = package['description']
  s.license        = package['license']
  s.author         = 'LEONINE DAO'
  s.homepage       = 'https://github.com/LEONINE-DAO/Nozy-wallet'
  s.platforms      = { :ios => '15.1' }
  s.swift_version  = '5.9'
  s.source         = { git: 'https://github.com/LEONINE-DAO/Nozy-wallet.git' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'

  if File.exist?(lib)
    s.source_files = ['NozyFfiModule.swift', 'generated/**/*.{swift,h}']
    s.vendored_libraries = 'libnozy_ffi.a'
    s.preserve_paths = ['generated/**/*.modulemap', 'libnozy_ffi.a']
    s.pod_target_xcconfig = {
      'DEFINES_MODULE' => 'YES',
      'SWIFT_INCLUDE_PATHS' => '"$(PODS_TARGET_SRCROOT)/generated"',
      'OTHER_SWIFT_FLAGS' => '$(inherited) -D NOZY_FFI_LINKED',
      'OTHER_LDFLAGS' => '"-force_load $(PODS_TARGET_SRCROOT)/libnozy_ffi.a"'
    }
  else
    s.source_files = 'NozyFfiModule.swift'
    s.pod_target_xcconfig = {
      'DEFINES_MODULE' => 'YES'
    }
  end
end
