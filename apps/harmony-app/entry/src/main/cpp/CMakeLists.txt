cmake_minimum_required(VERSION 3.16)
project(omnibox_napi LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)

set(OMNIBOX_FFI_INCLUDE "${CMAKE_CURRENT_SOURCE_DIR}/include")
set(OMNIBOX_FALLBACK_INCLUDE "${CMAKE_CURRENT_SOURCE_DIR}/../../../../../crates/core-ffi/include")
set(OMNIBOX_LIBS_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../../../libs/${OHOS_ARCH}")

add_library(omnibox_napi SHARED napi_init.cpp)

target_include_directories(omnibox_napi PRIVATE
    "${OMNIBOX_FFI_INCLUDE}"
    "${OMNIBOX_FALLBACK_INCLUDE}"
)

target_link_directories(omnibox_napi PRIVATE "${OMNIBOX_LIBS_DIR}")

target_link_libraries(omnibox_napi PUBLIC
    libace_napi.z.so
    core_ffi
)
