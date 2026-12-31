// MIT. Credentials in flash, for a start without USB.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

size_t air_saved(uint8_t *buf, size_t len, uint32_t *peer);
bool air_save(const uint8_t *buf, size_t len, uint32_t peer);
void air_erase(void);
