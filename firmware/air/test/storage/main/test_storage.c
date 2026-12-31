#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "esp_err.h"
#include "esp_partition.h"
#include "esp_private/partition_linux.h"
#include "nvs.h"
#include "nvs_flash.h"
#include "storage.h"

static int failed;
#define EXPECT(x) do { if (!(x)) { printf("%d: %s\n", __LINE__, #x); failed++; } } while (0)

static const char OLD[] = "\x07exampleold-passphrase", FIRST[] = "\x07examplefirst-passphrase", SECOND[] = "\x07examplesecond-passphrase",
                  NODE_KEY[] = "node-key";

static bool in_flash(const char *text) {
    const esp_partition_t *p =
        esp_partition_find_first(ESP_PARTITION_TYPE_DATA, ESP_PARTITION_SUBTYPE_DATA_NVS, NULL);
    char *raw = malloc(p->size);
    ESP_ERROR_CHECK(esp_partition_read_raw(p, 0, raw, p->size));
    bool found = false;
    for (size_t i = 0; i + strlen(text) <= p->size && !found; i++) found = !memcmp(raw + i, text, strlen(text));
    free(raw);
    return found;
}

// Without power at each word that is written, a new value is there completely or not at all.
static void lose_power(void) {
    uint8_t old[204], new[204], buf[204];
    memset(old, 0xa5, sizeof old);
    memset(new, 0x5a, sizeof new);
    int kept = 0, replaced = 0;
    for (bool ok = false; !ok;) {
        EXPECT(air_put("air", "power", old, sizeof old));
        esp_partition_fail_after(kept + replaced, ESP_PARTITION_FAIL_AFTER_MODE_BOTH);
        ok = air_put("air", "power", new, sizeof new);
        esp_partition_fail_after(SIZE_MAX, ESP_PARTITION_FAIL_AFTER_MODE_BOTH);
        ESP_ERROR_CHECK(nvs_flash_deinit());
        ESP_ERROR_CHECK(nvs_flash_init());
        EXPECT(air_get("air", "power", buf, sizeof buf) == sizeof buf);
        bool is_new = !memcmp(buf, new, sizeof buf);
        EXPECT(is_new || (!ok && !memcmp(buf, old, sizeof buf)));
        if (is_new) replaced++;
        else kept++;
    }
    printf("power lost at %d words: %d times the old value, %d times the new one\n", kept + replaced - 1, kept,
           replaced - 1);
    EXPECT(kept > 50 && replaced > 1);
}

// The storage has checksums. A value with one changed byte is not there, before and
// after a restart, and can be replaced.
static void damage(void) {
    static uint8_t page[4096];
    uint8_t value[204], buf[204];
    for (size_t i = 0; i < sizeof value; i++) value[i] = i + 1;
    const esp_partition_t *p =
        esp_partition_find_first(ESP_PARTITION_TYPE_DATA, ESP_PARTITION_SUBTYPE_DATA_NVS, NULL);
    for (size_t i = 0; i < sizeof value; i++) {
        EXPECT(air_put("air", "damage", value, sizeof value));
        bool found = false;
        for (size_t at = 0; at < p->size && !found; at += sizeof page) {
            ESP_ERROR_CHECK(esp_partition_read_raw(p, at, page, sizeof page));
            for (size_t j = 0; j + sizeof value <= sizeof page && !found; j += 32) {
                if (memcmp(page + j, value, sizeof value)) continue;
                found = true;
                page[j + i] ^= 1 << i % 8;
                ESP_ERROR_CHECK(esp_partition_erase_range(p, at, sizeof page));
                ESP_ERROR_CHECK(esp_partition_write_raw(p, at, page, sizeof page));
            }
        }
        EXPECT(found);
        if (i % 2) {
            ESP_ERROR_CHECK(nvs_flash_deinit());
            ESP_ERROR_CHECK(nvs_flash_init());
        }
        size_t n = air_get("air", "damage", buf, sizeof buf);
        EXPECT(n == 0 || n == SIZE_MAX);
        EXPECT(air_put("air", "damage", "new", 3));
        EXPECT(air_get("air", "damage", buf, sizeof buf) == 3 && !memcmp(buf, "new", 3));
    }
}

void app_main(void) {
    uint8_t buf[256];
    uint32_t peer = 0;
    nvs_handle_t other;
    ESP_ERROR_CHECK(nvs_flash_erase());
    ESP_ERROR_CHECK(nvs_flash_init());
    ESP_ERROR_CHECK(nvs_open("microlink", NVS_READWRITE, &other));
    ESP_ERROR_CHECK(nvs_set_blob(other, "key", NODE_KEY, sizeof NODE_KEY));
    ESP_ERROR_CHECK(nvs_commit(other));

    EXPECT(air_saved(buf, sizeof buf, &peer) == 0);
    // As the first versions did: a replaced value stays in flash
    nvs_handle_t nvs;
    ESP_ERROR_CHECK(nvs_open("air", NVS_READWRITE, &nvs));
    ESP_ERROR_CHECK(nvs_set_blob(nvs, "wifi", OLD, strlen(OLD)));
    ESP_ERROR_CHECK(nvs_set_blob(nvs, "wifi", "another", 7));
    ESP_ERROR_CHECK(nvs_commit(nvs));
    nvs_close(nvs);
    EXPECT(air_save((const uint8_t *)FIRST, strlen(FIRST), 1));
    EXPECT(air_save((const uint8_t *)SECOND, strlen(SECOND), 2));
    EXPECT(air_saved(buf, sizeof buf, &peer) == strlen(SECOND) && !memcmp(buf, SECOND, strlen(SECOND)) && peer == 2);
    EXPECT(air_saved(buf, 8, &peer) == 0); // too small
    EXPECT(in_flash("old-pass") && in_flash("second-pass")); // the search works
    EXPECT(!in_flash("first-pass"));                         // replaced

    EXPECT(air_save_peer(3));
    EXPECT(air_saved(buf, sizeof buf, &peer) == strlen(SECOND) && peer == 3);

    // Areas of the services
    EXPECT(air_get("wg", "key", buf, sizeof buf) == 0);
    EXPECT(air_put("wg", "key", "tunnel-key", 10) && air_put("wg", "config", "tunnel-config", 13));
    EXPECT(air_get("wg", "key", buf, sizeof buf) == 10 && !memcmp(buf, "tunnel-key", 10));
    EXPECT(air_get("wg", "other", buf, sizeof buf) == 0);
    EXPECT(air_get("wg", "key", buf, 9) == SIZE_MAX); // too small
    EXPECT(in_flash("tunnel-key") && in_flash("tunnel-config"));
    EXPECT(air_erase("wg") && air_erase("wg") && air_erase("never used"));
    EXPECT(air_get("wg", "key", buf, sizeof buf) == 0);
    EXPECT(!in_flash("tunnel-key") && !in_flash("tunnel-config"));
    EXPECT(air_saved(buf, sizeof buf, &peer) == strlen(SECOND));

    EXPECT(air_erase("air"));
    EXPECT(air_saved(buf, sizeof buf, &peer) == 0);
    EXPECT(!in_flash("old-pass"));
    EXPECT(!in_flash("second-pass"));
    size_t len = sizeof buf;
    EXPECT(nvs_get_blob(other, "key", buf, &len) == ESP_OK && !strcmp((char *)buf, NODE_KEY));
    nvs_close(other);
    lose_power();
    damage();
    printf(failed ? "%d checks failed\n" : "passed\n", failed);
    fflush(stdout);
    _Exit(failed != 0);
}
