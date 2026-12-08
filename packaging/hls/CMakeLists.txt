cmake_minimum_required(VERSION 3.20)
project(seedpipe_hls_worker LANGUAGES C)
set(SEEDPIPE_GSTREAMER_ROOT "" CACHE PATH "Native MSVC GStreamer SDK")
add_executable(seedpipe-hls-worker worker.c)
if(MSVC AND SEEDPIPE_GSTREAMER_ROOT)
    target_include_directories(seedpipe-hls-worker PRIVATE
        "${SEEDPIPE_GSTREAMER_ROOT}/include/gstreamer-1.0"
        "${SEEDPIPE_GSTREAMER_ROOT}/include/glib-2.0"
        "${SEEDPIPE_GSTREAMER_ROOT}/lib/glib-2.0/include")
    foreach(library gstreamer-1.0 gobject-2.0 glib-2.0)
        target_link_libraries(seedpipe-hls-worker PRIVATE "${SEEDPIPE_GSTREAMER_ROOT}/lib/${library}.lib")
    endforeach()
else()
    find_package(PkgConfig REQUIRED)
    pkg_check_modules(GST REQUIRED IMPORTED_TARGET gstreamer-1.0>=1.22)
    target_link_libraries(seedpipe-hls-worker PRIVATE PkgConfig::GST)
endif()
set_target_properties(seedpipe-hls-worker PROPERTIES C_STANDARD 11 C_STANDARD_REQUIRED ON)
install(TARGETS seedpipe-hls-worker RUNTIME DESTINATION bin)
