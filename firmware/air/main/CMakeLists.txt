idf_component_register(SRCS "bridge.c" "listen.c" "storage.c" "update.c"
    PRIV_REQUIRES microlink esp_driver_usb_serial_jtag esp_wifi esp_netif esp_event esp_timer lwip nvs_flash app_update esp_app_format
        esp_eth) # only because CONFIG_ESP_NETIF_BRIDGE_EN compiles against it
if(NOT IDF_TARGET STREQUAL "esp32c3")
    message(FATAL_ERROR "C3 only")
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
            --target-dir "${rust_out}" --manifest-path "${PROJECT_DIR}/Cargo.toml"
    WORKING_DIRECTORY "${PROJECT_DIR}"
    BYPRODUCTS "${archive}" VERBATIM)
add_dependencies(${COMPONENT_LIB} air_rust)
target_link_libraries(${COMPONENT_LIB} PRIVATE "${archive}")
# Only the Rust library, which is linked after this component, uses update.c.
target_link_libraries(${COMPONENT_LIB} INTERFACE "-u air_ota_begin")
