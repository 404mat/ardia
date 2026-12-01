cmake_minimum_required(VERSION 3.22.1)
project(ardiahermes CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

find_package(hermes-engine REQUIRED CONFIG)
find_package(fbjni REQUIRED CONFIG)
find_package(ReactAndroid REQUIRED CONFIG)

add_library(ardiahermes SHARED ${ARDIA_SCRIPT_SHIM} src/main/cpp/ardia_js_profiler.cpp)
if(NOT ARDIA_SCRIPT_LOGS)
  target_compile_definitions(ardiahermes PRIVATE ARDIA_SCRIPT_QUIET)
endif()
target_compile_options(ardiahermes PRIVATE -fexceptions -frtti -Wall -Werror)
target_link_libraries(ardiahermes hermes-engine::hermesvm ReactAndroid::jsi fbjni::fbjni log)

add_library(ardiatalk SHARED src/main/cpp/ardia_talk.cpp)
target_compile_options(ardiatalk PRIVATE -Wall -Wextra -Werror -fno-exceptions)
target_link_options(ardiatalk PRIVATE "-Wl,-z,max-page-size=16384")
target_link_libraries(ardiatalk dl)
