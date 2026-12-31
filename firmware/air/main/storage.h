// MIT. Settings in flash, for a start without USB.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

size_t air_saved(uint8_t *buf, size_t len, uint32_t *peer);
bool air_save(const uint8_t *buf, size_t len, uint32_t peer);
// The first manager, for versions that know only one. See src/managers.rs.
bool air_save_peer(uint32_t peer);
// Each service has areas of its own, so that the settings of two can exist at once.
size_t air_get(const char *area, const char *name, void *buf, size_t len);
bool air_put(const char *area, const char *name, const void *buf, size_t len);
bool air_erase(const char *area);
