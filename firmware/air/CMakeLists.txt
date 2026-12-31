cmake_minimum_required(VERSION 3.22)
# One VPN service per image. The name of the project identifies it: a board only
# accepts updates with its own name.
set(AIR_SERVICE "tailscale" CACHE STRING "tailscale or wireguard")
# For the emulator only. See main/emulated.c.
option(AIR_EMULATED "Replace Wi-Fi and USB by the devices of QEMU" OFF)
if(NOT DEFINED SDKCONFIG_DEFAULTS)
    set(SDKCONFIG_DEFAULTS sdkconfig.defaults)
endif()
if(AIR_SERVICE STREQUAL "tailscale")
    set(name portsprout_air) # without a suffix since the first boards
    # The Tailscale client. See README.md for the pinned revision and patches.
    if(NOT DEFINED ENV{MICROLINK_DIR})
        message(FATAL_ERROR "Set MICROLINK_DIR to a patched MicroLink checkout")
    endif()
    set(EXTRA_COMPONENT_DIRS "$ENV{MICROLINK_DIR}/components/microlink")
    # The Rust library below already contains the post-quantum handshake.
    set(ML_PQ_EXTERNAL ON)
elseif(AIR_SERVICE STREQUAL "wireguard")
    set(name portsprout_air_wireguard)
    list(APPEND SDKCONFIG_DEFAULTS sdkconfig.wireguard)
    if(NOT DEFINED SDKCONFIG)
        set(SDKCONFIG "${CMAKE_BINARY_DIR}/sdkconfig") # not that of the other service
    endif()
else()
    message(FATAL_ERROR "Unknown AIR_SERVICE: ${AIR_SERVICE}")
endif()
if(AIR_EMULATED)
    message(WARNING "This image is for QEMU and does not run on a board")
    string(APPEND name _qemu)
    list(APPEND SDKCONFIG_DEFAULTS sdkconfig.emulated)
endif()
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
idf_build_set_property(MINIMAL_BUILD ON)
if(AIR_SERVICE STREQUAL "tailscale")
    # ESP-IDF leaves its own folders and those of the project out of the image, but not this.
    idf_build_set_property(COMPILE_OPTIONS "-fmacro-prefix-map=$ENV{MICROLINK_DIR}=/MICROLINK" APPEND)
endif()
idf_build_set_property(AIR_SERVICE ${AIR_SERVICE})
idf_build_set_property(AIR_EMULATED ${AIR_EMULATED})
project(${name})
