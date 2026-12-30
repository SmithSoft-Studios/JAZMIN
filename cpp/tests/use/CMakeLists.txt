# A consumer of the released archive: finds the installed package and links the C library, nothing built from source.
# CI points CMAKE_PREFIX_PATH at an unpacked archive and builds this, as "Use the jar" does for Java
# (.github/workflows/c-package.yml). Build the static variant with -DJAZMIN_STATIC=ON.
cmake_minimum_required(VERSION 3.19)
project(jazmin_use C CXX)

find_package(jazmin 0.1 CONFIG REQUIRED)

add_executable(use use.c)
target_link_libraries(use PRIVATE jazmin::c)

# The C++ header from the same archive, through jazmin::jazmin.
add_executable(use_cpp use.cpp)
target_link_libraries(use_cpp PRIVATE jazmin::jazmin)
