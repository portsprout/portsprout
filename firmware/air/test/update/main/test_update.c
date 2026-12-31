// MIT. Offers each candidate that run.py wrote to flash to the update code.
#include <stdio.h>
#include "esp_ota_ops.h"
#include "esp_partition.h"
#include "esp_system.h"
#include "update.h"

#define SLOT 0x5c000
typedef struct {
    char name[28]; // empty after the last one
    uint32_t size;
} entry_t;

void app_main(void) {
    const esp_partition_t *running = esp_ota_get_running_partition();
    printf("running %s\n", running->label);
    if (running->subtype != ESP_PARTITION_SUBTYPE_APP_OTA_0) {
        printf("done\n");
        return;
    }
    const esp_partition_t *candidates =
        esp_partition_find_first(ESP_PARTITION_TYPE_DATA, 0x40, NULL);
    static uint8_t buf[1400]; // as in the service
    entry_t e;
    for (int i = 0; i < 8; i++) {
        size_t at = i * SLOT;
        ESP_ERROR_CHECK(esp_partition_read(candidates, at, &e, sizeof e));
        if (!e.name[0]) break;
        at += sizeof e;
        bool ok = air_ota_begin(e.size);
        for (size_t n, done = 0; ok && done < e.size; done += n) {
            n = e.size - done < sizeof buf ? e.size - done : sizeof buf;
            ESP_ERROR_CHECK(esp_partition_read(candidates, at + done, buf, n));
            ok = air_ota_write(buf, n);
        }
        ok = air_ota_finish(ok);
        const esp_partition_t *next = esp_ota_get_boot_partition();
        uint32_t left = 0;
        esp_partition_read(esp_ota_get_next_update_partition(NULL), 0, &left, 4);
        printf("%s: %s, starts %s%s\n", e.name, ok ? "accepted" : "refused", next->label,
               left == UINT32_MAX ? ", erased" : "");
        if (ok) esp_restart();
    }
    printf("done\n");
}
