# Host tests of the C part, on the lwIP of ESP-IDF. No hardware and no
# cross-compiler needed:
#   cmake -S test -B "$BUILD" && cmake --build "$BUILD" && ctest --test-dir "$BUILD"
cmake_minimum_required(VERSION 3.22)
project(portsprout_air_tests C)
set(CMAKE_C_STANDARD 17)
if(NOT DEFINED ENV{IDF_PATH})
    message(FATAL_ERROR "Activate ESP-IDF first")
endif()
set(LWIP $ENV{IDF_PATH}/components/lwip/lwip)
file(GLOB lwip_sources ${LWIP}/src/core/*.c ${LWIP}/src/core/ipv4/*.c ${LWIP}/src/api/*.c)
find_package(Threads REQUIRED)

add_library(lwip STATIC ${lwip_sources} ${LWIP}/contrib/ports/unix/port/sys_arch.c)
target_include_directories(lwip PUBLIC . ${LWIP}/src/include ${LWIP}/contrib/ports/unix/port/include)
target_compile_options(lwip PRIVATE -w)
target_link_libraries(lwip PUBLIC Threads::Threads)

add_executable(test_listen test_listen.c ../main/listen.c)
target_include_directories(test_listen PRIVATE ../main)
target_compile_options(test_listen PRIVATE -Wall -Wextra -Werror -Wno-unused-parameter)
target_link_libraries(test_listen PRIVATE lwip)

enable_testing()
add_test(NAME listen_tailscale COMMAND test_listen tailscale)
add_test(NAME listen_wireguard COMMAND test_listen wireguard)
set_tests_properties(listen_tailscale listen_wireguard PROPERTIES TIMEOUT 120)
