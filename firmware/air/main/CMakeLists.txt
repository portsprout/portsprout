idf_build_get_property(service AIR_SERVICE)
idf_build_get_property(emulated AIR_EMULATED)
idf_build_get_property(hardened AIR_HARDENED)
set(sources bridge.c listen.c storage.c update.c ${service}.c)
if(service STREQUAL "tailscale")
    set(client microlink)
endif()
if(emulated)
    list(APPEND sources emulated.c)
    set(devices esp_hal_uart)
endif()
if(hardened)
    list(APPEND sources hardened.c)
    list(APPEND devices bootloader_support efuse esp_driver_gpio esp_partition)
    set(profile ,hardened)
endif()
idf_component_register(SRCS ${sources} WHOLE_ARCHIVE # the Rust library, which comes later, calls it
    PRIV_REQUIRES ${client} ${devices} esp_driver_usb_serial_jtag esp_wifi esp_netif esp_event esp_timer lwip nvs_flash app_update esp_app_format
        esp_eth) # only because CONFIG_ESP_NETIF_BRIDGE_EN compiles against it
if(NOT IDF_TARGET STREQUAL "esp32c3")
    message(FATAL_ERROR "C3 only")
endif()
if(service STREQUAL "wireguard")
    idf_component_get_property(lwip lwip COMPONENT_LIB)
    target_include_directories(${lwip} PRIVATE "${CMAKE_CURRENT_SOURCE_DIR}")
    target_compile_definitions(${lwip} PRIVATE "ESP_IDF_LWIP_HOOK_FILENAME=\"tunnel_hook.h\"")
endif()
if(emulated)
    foreach(function air_wifi_start air_wifi_up air_rssi air_network air_network_changes air_usb_read air_usb_write air_button)
        target_link_options(${COMPONENT_LIB} INTERFACE "-Wl,--wrap=${function}")
    endforeach()
    idf_component_get_property(lwip lwip COMPONENT_LIB)
    target_compile_definitions(${lwip} PRIVATE DNS_SERVER_PORT=15353)
    target_compile_definitions(${COMPONENT_LIB} PRIVATE AIR_EMULATED)
endif()
set(rust_target riscv32imc-unknown-none-elf)
set(rust_out "${CMAKE_BINARY_DIR}/cargo")
set(archive "${rust_out}/${rust_target}/release/libportsprout_air.a")
add_custom_target(air_rust ALL
    # One Keccak state at a time instead of four saves 3 KB of handshake stack
    COMMAND ${CMAKE_COMMAND} -E env
            "RUSTFLAGS=--cfg mlkem_native_serial_fips202"
            "CC_riscv32imc_unknown_none_elf=${CMAKE_C_COMPILER}"
            "AR_riscv32imc_unknown_none_elf=${CMAKE_AR}"
            "CFLAGS_riscv32imc_unknown_none_elf=-ffreestanding"
            cargo build --locked --release --lib --target ${rust_target}
            --no-default-features --features ${service}${profile}
            --target-dir "${rust_out}" --manifest-path "${PROJECT_DIR}/Cargo.toml"
    WORKING_DIRECTORY "${PROJECT_DIR}"
    BYPRODUCTS "${archive}" VERBATIM)
add_dependencies(${COMPONENT_LIB} air_rust)
target_link_libraries(${COMPONENT_LIB} PRIVATE "${archive}")
