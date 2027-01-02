# Refused and accepted updates in Espressif's QEMU: python3 test/update/run.py
cmake_minimum_required(VERSION 3.22)
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
idf_build_set_property(MINIMAL_BUILD ON)
if(HARDENED)
    idf_build_set_property(BOOTLOADER_EXTRA_COMPONENT_DIRS "${CMAKE_CURRENT_LIST_DIR}/../../hardened/guard" APPEND)
endif()
project(update_test)
