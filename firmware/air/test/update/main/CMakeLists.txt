set(sources test_update.c ../../../main/update.c)
if(CONFIG_SECURE_BOOT)
    list(APPEND sources hardened.c)
endif()
idf_component_register(SRCS ${sources} INCLUDE_DIRS ../../../main
    PRIV_REQUIRES app_update bootloader_support efuse esp_app_format esp_partition nvs_flash)
target_compile_definitions(${COMPONENT_LIB} PRIVATE AIR_SECURITY_VERSION=2)
