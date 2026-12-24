cmake_minimum_required(VERSION 3.23)

project(sylvan_wrapper VERSION 1.12.8 LANGUAGES C)

# Force static libraries and disable optional subproject targets/deps.
set(BUILD_SHARED_LIBS OFF CACHE BOOL "" FORCE)
set(CMAKE_INSTALL_LIBDIR "lib" CACHE STRING "" FORCE)

set(LACE_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(LACE_BUILD_BENCHMARKS OFF CACHE BOOL "" FORCE)

set(SYLVAN_GMP OFF CACHE BOOL "" FORCE)
set(SYLVAN_BUILD_CPP OFF CACHE BOOL "" FORCE)
set(SYLVAN_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(SYLVAN_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(SYLVAN_BUILD_DOCS OFF CACHE BOOL "" FORCE)

include(FetchContent)

FetchContent_Declare(
    lace
    GIT_REPOSITORY https://github.com/trolando/lace.git
    GIT_TAG        v1.11.1
    GIT_SHALLOW    TRUE
)
FetchContent_MakeAvailable(lace)

FetchContent_Declare(
    sylvan
    GIT_REPOSITORY https://github.com/trolando/sylvan.git
    GIT_TAG        v1.12.8
    GIT_SHALLOW    TRUE
)
FetchContent_MakeAvailable(sylvan)

add_library(wrapper STATIC src/sylvan-wrapper.c)
target_include_directories(wrapper PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}/src")
target_link_libraries(wrapper PUBLIC sylvan::sylvan lace::lace)

if(CMAKE_C_COMPILER_ID MATCHES "Clang|GNU")
    target_compile_options(wrapper PRIVATE -Wall -Wextra)
endif()

install(TARGETS wrapper
    ARCHIVE DESTINATION lib
    LIBRARY DESTINATION lib
)
