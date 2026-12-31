idf_component_register(SRCS test_update.c ../../../main/update.c INCLUDE_DIRS ../../../main
    PRIV_REQUIRES app_update esp_app_format esp_partition)
target_compile_definitions(${COMPONENT_LIB} PRIVATE AIR_SECURITY_VERSION=2)
