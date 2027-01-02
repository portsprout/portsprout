// MIT. Offers each candidate that run.py wrote to flash to the update code.
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include "esp_app_desc.h"
#include "esp_ota_ops.h"
#include "esp_partition.h"
#include "esp_system.h"
#include "update.h"

void hardened(bool is_update); // hardened.c

#define SLOT 0x5c000
typedef struct {
    char name[28]; // empty after the last one
    uint32_t size;
} entry_t;

static bool offer(const esp_partition_t *candidates, size_t at, const entry_t *e) {
    static uint8_t buf[1400]; // as in the service
    bool ok = air_ota_begin(e->size);
    for (size_t n, done = 0; ok && done < e->size; done += n) {
        n = e->size - done < sizeof buf ? e->size - done : sizeof buf;
        ESP_ERROR_CHECK(esp_partition_read(candidates, at + done, buf, n));
        ok = air_ota_write(buf, n);
    }
    ok = air_ota_finish(ok);
    uint32_t left = 0;
    esp_partition_read(esp_ota_get_next_update_partition(NULL), 0, &left, 4);
    printf("%s: %s, starts %s%s\n", e->name, ok ? "accepted" : "refused",
           esp_ota_get_boot_partition()->label, left == UINT32_MAX ? ", erased" : "");
    return ok;
}

void app_main(void) {
    const esp_partition_t *running = esp_ota_get_running_partition();
    printf("running %s\n", running->label);
    bool is_update = running->subtype != ESP_PARTITION_SUBTYPE_APP_OTA_0;
#ifdef CONFIG_SECURE_BOOT
    hardened(is_update);
#endif
    if (is_update) {
        printf("done\n");
        return;
    }
    uint8_t version[41];
    air_version(version);
    assert(version[0] == 40 && !memcmp(version + 1, esp_app_get_description()->version, 32) &&
           !memcmp(version + 33, "\0\0\0\x02\0\0\0\x04", 8)); // as main/CMakeLists.txt and sdkconfig.signed
    const esp_partition_t *candidates =
        esp_partition_find_first(ESP_PARTITION_TYPE_DATA, 0x40, NULL);
    entry_t e;
    for (int i = 0; i < 8; i++) {
        size_t at = i * SLOT;
        ESP_ERROR_CHECK(esp_partition_read(candidates, at, &e, sizeof e));
        if (!e.name[0]) break;
        at += sizeof e;
        if (offer(candidates, at, &e)) esp_restart();
        if (!strcmp(e.name, "other project")) {
            // Accepted only while the board expects this name
            static const char other[32] = "other", nothing[32];
            air_ota_expect(other);
            strcpy(e.name, "expected project");
            offer(candidates, at, &e);
            ESP_ERROR_CHECK(esp_ota_set_boot_partition(running));
            // It would count as an update, and refuse all others after the next start
            ESP_ERROR_CHECK(esp_ota_mark_app_valid_cancel_rollback());
            air_ota_expect(nothing);
        }
    }
    printf("done\n");
}
