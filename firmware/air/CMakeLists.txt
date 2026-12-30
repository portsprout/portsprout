cmake_minimum_required(VERSION 3.22)
# The Tailscale client. See README.md for the pinned revision and patches.
if(NOT DEFINED ENV{MICROLINK_DIR})
    message(FATAL_ERROR "Set MICROLINK_DIR to a patched MicroLink checkout")
endif()
set(EXTRA_COMPONENT_DIRS "$ENV{MICROLINK_DIR}/components/microlink")
# The Rust library below already contains the post-quantum handshake.
set(ML_PQ_EXTERNAL ON)
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
idf_build_set_property(MINIMAL_BUILD ON)
project(portsprout_air)
