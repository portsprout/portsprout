#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

bool air_ota_begin(uint32_t size);
bool air_ota_write(const uint8_t *buf, size_t len);
bool air_ota_finish(bool complete);
