cmake_minimum_required(VERSION 3.10)

project(hilody_telegram_native LANGUAGES CXX)

include("../cargokit/cmake/cargokit.cmake")
apply_cargokit(${PROJECT_NAME} ../../../rust/telegram_bridge hilody_telegram_bridge "")

# Bundled beside the app and opened by Dart. Never linked into the binary: the
# app's own bridge is, and both export the same flutter_rust_bridge symbols.
set(hilody_telegram_native_bundled_libraries
  "${${PROJECT_NAME}_cargokit_lib}"
  PARENT_SCOPE
)
