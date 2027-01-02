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
# No board may get this profile yet. See docs/architecture/hardened-profile.md.
option(AIR_HARDENED "Secure boot, flash and NVS encryption, for the emulator only" OFF)
if(AIR_HARDENED)
    if(NOT AIR_EMULATED)
        message(FATAL_ERROR "The hardened profile is only for the emulator: set AIR_EMULATED too")
    endif()
    string(REGEX REPLACE "_qemu$" "_hard" name "${name}") # a name has 31 characters at most
    list(APPEND SDKCONFIG_DEFAULTS hardened/sdkconfig.defaults)
endif()
# version.txt is the only place of the number. Only an unchanged tree at the tag of this
# version may build the release, and every other build says that it is none.
option(AIR_RELEASE "Build the release from its tag" OFF)
file(STRINGS version.txt PROJECT_VER LIMIT_COUNT 1)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS version.txt)
if(AIR_RELEASE)
    execute_process(COMMAND git describe --tags --exact-match --dirty --match "v${PROJECT_VER}"
        WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}"
        OUTPUT_VARIABLE tag OUTPUT_STRIP_TRAILING_WHITESPACE)
    if(NOT tag STREQUAL "v${PROJECT_VER}")
        message(FATAL_ERROR "AIR_RELEASE needs an unchanged tree at the tag v${PROJECT_VER}")
    endif()
else()
    string(APPEND PROJECT_VER "-dev")
endif()
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
idf_build_set_property(MINIMAL_BUILD ON)
if(AIR_SERVICE STREQUAL "tailscale")
    # ESP-IDF leaves its own folders and those of the project out of the image, but not this.
    idf_build_set_property(COMPILE_OPTIONS "-fmacro-prefix-map=$ENV{MICROLINK_DIR}=/MICROLINK" APPEND)
endif()
idf_build_set_property(AIR_SERVICE ${AIR_SERVICE})
idf_build_set_property(AIR_EMULATED ${AIR_EMULATED})
idf_build_set_property(AIR_HARDENED ${AIR_HARDENED})
if(AIR_HARDENED)
    idf_build_set_property(BOOTLOADER_EXTRA_COMPONENT_DIRS "${CMAKE_CURRENT_LIST_DIR}/hardened/guard" APPEND)
endif()
project(${name})
