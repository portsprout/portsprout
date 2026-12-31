// MIT. Updates. Only the reserved peer may write.
#include <string.h>
#include "esp_app_format.h"
#include "esp_app_desc.h"
#include "esp_ota_ops.h"
#include "update.h"

// Raise it when an older version must not return. Images with a lower number are
// refused from then on, and only USB can install them.
#ifndef AIR_SECURITY_VERSION
#define AIR_SECURITY_VERSION 1
#endif
#define RELEASE_MAGIC 0x52505350 // "PSPR"

// ESP-IDF places it directly after the application descriptor. The image hash and
// the signature cover it.
typedef struct {
    uint32_t magic;
    uint32_t security_version;
} release_t;
const __attribute__((used, retain, section(".rodata_custom_desc"))) release_t air_release = {
    RELEASE_MAGIC, AIR_SECURITY_VERSION};

static esp_ota_handle_t ota;
static const esp_partition_t *slot;

// The image of another service, once its settings are stored. Empty until then.
static char expected[sizeof((esp_app_desc_t *)0)->project_name];
void air_ota_expect(const char name[32]) { memcpy(expected, name, sizeof expected); }

// The same firmware, or the expected one, and not older than a version that closed a known defect.
static bool may_follow(const esp_partition_t *partition) {
    const size_t at = sizeof(esp_image_header_t) + sizeof(esp_image_segment_header_t);
    char name[sizeof ((esp_app_desc_t *)0)->project_name];
    release_t next;
    return esp_partition_read(partition, at + offsetof(esp_app_desc_t, project_name), name, sizeof name) == ESP_OK &&
           esp_partition_read(partition, at + sizeof(esp_app_desc_t), &next, sizeof next) == ESP_OK &&
           next.magic == RELEASE_MAGIC && next.security_version >= AIR_SECURITY_VERSION &&
           (!strncmp(name, esp_app_get_description()->project_name, sizeof name) ||
            (expected[0] && !strncmp(name, expected, sizeof name)));
}

bool air_ota_begin(uint32_t size) {
    slot = esp_ota_get_next_update_partition(NULL);
    return slot && size && size <= slot->size &&
           esp_ota_begin(slot, OTA_WITH_SEQUENTIAL_WRITES, &ota) == ESP_OK;
}
bool air_ota_write(const uint8_t *buf, size_t len) { return esp_ota_write(ota, buf, len) == ESP_OK; }
// Checks the image, its chip type, its hash and, if the build requires one, its
// signature before it becomes the next to start.
bool air_ota_finish(bool complete) {
    if (!complete) {
        esp_ota_abort(ota);
        return false;
    }
    if (esp_ota_end(ota) != ESP_OK) return false;
    if (may_follow(slot)) return esp_ota_set_boot_partition(slot) == ESP_OK;
    // Nothing may start a refused image later.
    esp_partition_erase_range(slot, 0, slot->erase_size);
    return false;
}
