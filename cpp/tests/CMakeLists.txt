# Builds and runs the tests of jazmin.hpp (the C++ header) against a C library built from this repository. Not part of
# the released archive (that is cpp/cmake and cpp/pkgconfig): this is how CI shakes the header out. See docs/design/cpp.md.
#
# Inputs (set on the command line):
#   -DJAZMIN_C_LIB=<path>          the built C library to link (libjazmin_c.so / .dylib / jazmin_c.dll.lib)   [required]
#   -DJAZMIN_C_HEADER_DIR=<dir>    the dir holding jazmin.h            (default ../../rust/jazmin-c/include)
#   -DJAZMIN_HPP_INCLUDE_DIR=<dir> the dir holding jazmin.hpp          (default ../include)
#   -DJAZMIN_SPEC_FIXTURES=<dir>   the spec/fixtures dir               (default ../../spec/fixtures)
#   -DCMAKE_CXX_STANDARD=17|20     the C++ standard to test            (default 17)

cmake_minimum_required(VERSION 3.19)
project(jazmin_cpp_tests CXX)

if(NOT DEFINED CMAKE_CXX_STANDARD)
  set(CMAKE_CXX_STANDARD 17)
endif()
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

set(JAZMIN_HPP_INCLUDE_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../include" CACHE PATH "dir holding jazmin.hpp")
set(JAZMIN_C_HEADER_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../rust/jazmin-c/include" CACHE PATH "dir holding jazmin.h")
set(JAZMIN_SPEC_FIXTURES "${CMAKE_CURRENT_SOURCE_DIR}/../../spec/fixtures" CACHE PATH "the spec/fixtures dir")
set(JAZMIN_C_LIB "" CACHE FILEPATH "the built JAZMIN C library to link")
if(NOT JAZMIN_C_LIB)
  message(FATAL_ERROR "Set -DJAZMIN_C_LIB=/path/to/the/built/C/library")
endif()
get_filename_component(JAZMIN_C_LIB_DIR "${JAZMIN_C_LIB}" DIRECTORY)

# Warnings as errors, on every compiler (docs/design/cpp.md).
if(MSVC)
  add_compile_options(/W4 /WX /permissive- /EHsc)
else()
  add_compile_options(-Wall -Wextra -Wpedantic -Werror)
endif()

# The two headers a test includes: jazmin.hpp (this binding) and jazmin.h (the C interface).
add_library(jazmin_headers INTERFACE)
target_include_directories(jazmin_headers INTERFACE "${JAZMIN_HPP_INCLUDE_DIR}" "${JAZMIN_C_HEADER_DIR}")

include(CTest)
enable_testing()

# smoke: the reading surface, exercised with the error_info& overloads only (so the same source compiles with and
# without exceptions). Built twice: with exceptions, and with JAZMIN_NO_EXCEPTIONS and -fno-exceptions.
add_executable(smoke smoke/smoke.cpp)
target_link_libraries(smoke PRIVATE jazmin_headers "${JAZMIN_C_LIB}")
set_target_properties(smoke PROPERTIES BUILD_RPATH "${JAZMIN_C_LIB_DIR}")
add_test(NAME smoke COMMAND smoke "${JAZMIN_SPEC_FIXTURES}")

add_executable(smoke_noexcept smoke/smoke.cpp)
target_compile_definitions(smoke_noexcept PRIVATE JAZMIN_NO_EXCEPTIONS)
if(NOT MSVC)
  target_compile_options(smoke_noexcept PRIVATE -fno-exceptions)
endif()
target_link_libraries(smoke_noexcept PRIVATE jazmin_headers "${JAZMIN_C_LIB}")
set_target_properties(smoke_noexcept PROPERTIES BUILD_RPATH "${JAZMIN_C_LIB_DIR}")
add_test(NAME smoke_noexcept COMMAND smoke_noexcept "${JAZMIN_SPEC_FIXTURES}")
